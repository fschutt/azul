//! Bridge between Azul's CSS style system and the Taffy layout engine.
//!
//! This module translates Azul CSS properties into Taffy's `Style` struct and
//! implements Taffy's `TraversePartialTree`, `LayoutPartialTree`, `CacheTree`,
//! `LayoutFlexboxContainer`, and `LayoutGridContainer` traits via the
//! [`TaffyBridge`] struct. The main entry point is [`layout_taffy_subtree`],
//! which is called from `fc.rs` when a flex or grid formatting context is
//! encountered during layout.

use azul_core::dom::FormattingContext;
use azul_css::{
    css::CssPropertyValue,
    props::{
        basic::{
            pixel::{capped_length_px, DEFAULT_FONT_SIZE, MAX_LENGTH_PX, PT_TO_PX},
            PixelValue, SizeMetric,
        },
        layout::{
            dimensions::CalcAstItemVec,
            flex::LayoutFlexBasis,
            grid::{GridAutoTracks, GridTemplate, GridTrackSizing},
            LayoutAlignContent, LayoutAlignItems, LayoutAlignSelf, LayoutDisplay,
            LayoutFlexDirection, LayoutFlexWrap, LayoutGridAutoFlow, LayoutJustifyContent,
            LayoutPosition, LayoutWritingMode,
        },
        property::{
            LayoutAlignContentValue, LayoutAlignItemsValue, LayoutAlignSelfValue,
            LayoutDisplayValue, LayoutFlexDirectionValue, LayoutFlexWrapValue,
            LayoutGridAutoColumnsValue, LayoutGridAutoFlowValue, LayoutGridAutoRowsValue,
            LayoutGridTemplateColumnsValue, LayoutGridTemplateRowsValue, LayoutJustifyContentValue,
            LayoutPositionValue,
        },
    },
};
use taffy::style::{MaxTrackSizingFunction, MinTrackSizingFunction, TrackSizingFunction};

use crate::solver3::{
    calc::CalcResolveContext,
    getters::{get_effective_zoom, get_overflow_x, get_overflow_y},
    layout_tree::LayoutNodeId,
};

/// CSS reference pixels per inch (96 dpi per CSS Values spec).
const CSS_PX_PER_INCH: f32 = 96.0;

/// The largest percentage that goes to taffy, as a factor (204,800 %).
///
/// taffy multiplies it with the box by itself, so the product cannot be held at the longest length
/// ([`MAX_LENGTH_PX`]) as block layout holds it. Of a box of 16,384 px, larger than
/// any screen, this one is just that length.
const MAX_PERCENT_FACTOR: f32 = MAX_LENGTH_PX / 16_384.0;

/// The factor of a percentage for taffy (`0.5` for `50%`), within [`MAX_PERCENT_FACTOR`]; `None` for every other unit.
fn percent_factor(pv: &PixelValue) -> Option<f32> {
    pv.to_percent().map(|p| p.get().clamp(-MAX_PERCENT_FACTOR, MAX_PERCENT_FACTOR))
}

/// From this factor on (1,600 %) the percentage of a width or a height goes to taffy as a `calc()`.
const LARGE_PERCENT_FACTOR: f32 = 16.0;

/// The width or the height a large percentage asks for: a `calc()`, whose product with the box is held at [`MAX_LENGTH_PX`]
/// ([`crate::solver3::calc::evaluate_calc`]). As a plain percentage the grid multiplies it twice, once for the row and once more for the
/// item in the row it made that tall. `None` for the percentages that pages use, and for every other unit.
#[allow(clippy::vec_box)] // calc_storage Box gives stable addresses for taffy calc() pointers
fn large_percent(
    pv: &PixelValue,
    calc_storage: &std::cell::RefCell<Vec<Box<CalcResolveContext>>>,
    em_size: f32,
    rem_size: f32,
) -> Option<Dimension> {
    let factor = pv.to_percent()?.get();
    if factor.abs() <= LARGE_PERCENT_FACTOR {
        return None;
    }
    let percentage = CalcAstItemVec::from_vec(vec![azul_css::props::layout::dimensions::CalcAstItem::Value(*pv)]);
    Some(store_calc_and_make_dimension(percentage, calc_storage, em_size, rem_size))
}

/// Convert `PixelValue` to pixels, only for absolute units (no %, and em/rem use fallback)
/// Used where proper resolution context is not available (grid tracks, etc.)
#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
fn pixel_value_to_pixels_fallback(pv: &PixelValue) -> Option<f32> {
    match pv.metric {
        SizeMetric::Px => Some(pv.number.get()),
        SizeMetric::Pt => Some(pv.number.get() * PT_TO_PX),
        SizeMetric::In => Some(pv.number.get() * CSS_PX_PER_INCH),
        SizeMetric::Cm => Some(pv.number.get() * CSS_PX_PER_INCH / 2.54),
        SizeMetric::Mm => Some(pv.number.get() * CSS_PX_PER_INCH / 25.4),
        // For em/rem, use DEFAULT_FONT_SIZE as fallback (not ideal but needed without context)
        SizeMetric::Em | SizeMetric::Rem => Some(capped_length_px(
            pv.number.get() * DEFAULT_FONT_SIZE,
            DEFAULT_FONT_SIZE,
        )),
        SizeMetric::Percent => None, // Cannot resolve without containing block
        // Viewport units: Cannot resolve without viewport context
        SizeMetric::Vw | SizeMetric::Vh | SizeMetric::Vmin | SizeMetric::Vmax => None,
    }
}

/// Converts an Azul `grid-template-rows` value into Taffy grid template components.
fn grid_template_rows_to_taffy(
    val: LayoutGridTemplateRowsValue,
) -> Vec<GridTemplateComponent<String>> {
    let auto_tracks = val.get_property_or_default().unwrap_or_default();
    auto_tracks
        .tracks
        .iter()
        .map(|track| GridTemplateComponent::Single(translate_track(track)))
        .collect()
}

/// Converts an Azul `grid-template-columns` value into Taffy grid template components.
fn grid_template_columns_to_taffy(
    val: LayoutGridTemplateColumnsValue,
) -> Vec<GridTemplateComponent<String>> {
    let auto_tracks = val.get_property_or_default().unwrap_or_default();
    auto_tracks
        .tracks
        .iter()
        .map(|track| GridTemplateComponent::Single(translate_track(track)))
        .collect()
}

/// Converts an Azul `grid-auto-rows` value into Taffy min/max track sizing pairs.
fn grid_auto_rows_to_taffy(
    val: LayoutGridAutoRowsValue,
) -> Vec<taffy::MinMax<MinTrackSizingFunction, MaxTrackSizingFunction>> {
    let auto_tracks = val.get_property_or_default().unwrap_or_default();
    let tracks = auto_tracks.tracks;
    tracks
        .iter()
        .map(|track| taffy::MinMax {
            min: translate_track(track).min,
            max: translate_track(track).max,
        })
        .collect()
}

/// Converts an Azul `grid-auto-columns` value into Taffy track sizing functions.
fn grid_auto_columns_to_taffy(val: LayoutGridAutoColumnsValue) -> Vec<taffy::TrackSizingFunction> {
    let auto_tracks = val.get_property_or_default().unwrap_or_default();
    auto_tracks.tracks.iter().map(translate_track).collect()
}

#[allow(clippy::cast_precision_loss)] // bounded layout/render numeric cast
fn translate_track(track: &GridTrackSizing) -> taffy::TrackSizingFunction {
    // Helper to resolve PixelValue to absolute pixels (handles em, rem, but not %)
    // Grid track sizing in Taffy doesn't support % - only absolute values
    let px_to_float =
        |pv: PixelValue| -> f32 { pixel_value_to_pixels_fallback(&pv).unwrap_or(0.0) };

    match track {
        GridTrackSizing::MinContent => minmax(
            MinTrackSizingFunction::min_content(),
            MaxTrackSizingFunction::min_content(),
        ),
        GridTrackSizing::MaxContent => minmax(
            MinTrackSizingFunction::max_content(),
            MaxTrackSizingFunction::max_content(),
        ),
        GridTrackSizing::MinMax(minmax_box) => minmax(
            translate_track(&minmax_box.min).min,
            translate_track(&minmax_box.max).max,
        ),
        GridTrackSizing::Fixed(px) => {
            // Fixed tracks: resolve em/rem to pixels
            // Note: % is not supported in grid track sizing (CSS Grid spec)
            let pixels = px_to_float(*px);
            minmax(
                MinTrackSizingFunction::length(pixels),
                MaxTrackSizingFunction::length(pixels),
            )
        }
        GridTrackSizing::Fr(fr) => {
            // Fr units: minmax(auto, Xfr) per CSS Grid spec
            // The min is auto, max is the fractional value
            // fr is stored as i32 * 100 (e.g., 1fr = 100, 2fr = 200)
            minmax(
                MinTrackSizingFunction::auto(),
                MaxTrackSizingFunction::fr(*fr as f32 / 100.0),
            )
        }
        GridTrackSizing::Auto => minmax(
            MinTrackSizingFunction::min_content(),
            MaxTrackSizingFunction::max_content(),
        ),
        GridTrackSizing::FitContent(px) => {
            // fit-content: resolve em/rem to pixels
            let pixels = px_to_float(*px);
            minmax(
                MinTrackSizingFunction::length(pixels),
                MaxTrackSizingFunction::max_content(),
            )
        }
    }
}

const fn minmax(
    min: MinTrackSizingFunction,
    max: MaxTrackSizingFunction,
) -> taffy::TrackSizingFunction {
    TrackSizingFunction { min, max }
}

fn layout_display_to_taffy(val: LayoutDisplayValue) -> Display {
    match val.get_property_or_default().unwrap_or_default() {
        LayoutDisplay::None => Display::None,
        LayoutDisplay::Flex | LayoutDisplay::InlineFlex => Display::Flex,
        LayoutDisplay::Grid | LayoutDisplay::InlineGrid => Display::Grid,
        _ => Display::Block,
    }
}

// to determine their CB; Taffy's Position::Absolute handles this for both flex and grid
#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
fn layout_position_to_taffy(val: LayoutPositionValue) -> Position {
    match val.get_property_or_default().unwrap_or_default() {
        LayoutPosition::Absolute => Position::Absolute,
        LayoutPosition::Fixed => Position::Absolute, // Taffy has no Fixed variant
        LayoutPosition::Relative => Position::Relative,
        LayoutPosition::Static => Position::Relative,
        LayoutPosition::Sticky => Position::Relative, // Sticky treated as Relative
    }
}

#[allow(clippy::cast_sign_loss)] // bounded layout/render numeric cast
fn decode_compact_grid_line(v: i16) -> GridPlacement<String> {
    if v == azul_css::compact_cache::I16_AUTO || v == azul_css::compact_cache::I16_SENTINEL {
        GridPlacement::Auto
    } else if v < 0 {
        GridPlacement::<String>::from_span((-v) as u16)
    } else {
        GridPlacement::<String>::from_line_index(v)
    }
}

fn grid_auto_flow_to_taffy(val: LayoutGridAutoFlowValue) -> GridAutoFlow {
    match val.get_property_or_default().unwrap_or_default() {
        LayoutGridAutoFlow::Row => GridAutoFlow::Row,
        LayoutGridAutoFlow::Column => GridAutoFlow::Column,
        LayoutGridAutoFlow::RowDense => GridAutoFlow::RowDense,
        LayoutGridAutoFlow::ColumnDense => GridAutoFlow::ColumnDense,
    }
}

/// Convert an azul `GridLine` (single start or end) to a Taffy `GridPlacement`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // bounded layout/render numeric
                                                                   // cast
fn grid_line_to_taffy(line: &azul_css::props::layout::grid::GridLine) -> GridPlacement<String> {
    use azul_css::props::layout::grid::GridLine as AzGridLine;
    use taffy::style_helpers::{TaffyGridLine, TaffyGridSpan};
    match line {
        AzGridLine::Auto => GridPlacement::Auto,
        AzGridLine::Line(n) => GridPlacement::<String>::from_line_index(*n as i16),
        AzGridLine::Span(n) => GridPlacement::<String>::from_span(*n as u16),
        AzGridLine::Named(named) => {
            // Named lines: use the name with optional span
            let name = named.grid_line_name.as_str().to_string();
            if named.span_count > 0 {
                GridPlacement::NamedSpan(name, named.span_count as u16)
            } else {
                GridPlacement::NamedLine(name, 0)
            }
        }
    }
}

/// Convert an azul `GridPlacement` (grid-column / grid-row) to a Taffy `Line<GridPlacement>`.
fn grid_placement_to_taffy(
    placement: &azul_css::props::layout::grid::GridPlacement,
) -> Line<GridPlacement<String>> {
    Line {
        start: grid_line_to_taffy(&placement.grid_start),
        end: grid_line_to_taffy(&placement.grid_end),
    }
}

fn layout_flex_direction_to_taffy(val: LayoutFlexDirectionValue) -> FlexDirection {
    match val.get_property_or_default().unwrap_or_default() {
        LayoutFlexDirection::Row => FlexDirection::Row,
        LayoutFlexDirection::RowReverse => FlexDirection::RowReverse,
        LayoutFlexDirection::Column => FlexDirection::Column,
        LayoutFlexDirection::ColumnReverse => FlexDirection::ColumnReverse,
    }
}

fn layout_flex_wrap_to_taffy(val: LayoutFlexWrapValue) -> FlexWrap {
    match val.get_property_or_default().unwrap_or_default() {
        LayoutFlexWrap::NoWrap => FlexWrap::NoWrap,
        LayoutFlexWrap::Wrap => FlexWrap::Wrap,
        LayoutFlexWrap::WrapReverse => FlexWrap::WrapReverse,
    }
}

fn layout_align_items_to_taffy(val: LayoutAlignItemsValue) -> AlignItems {
    match val.get_property_or_default().unwrap_or_default() {
        LayoutAlignItems::Stretch => AlignItems::Stretch,
        LayoutAlignItems::Center => AlignItems::Center,
        LayoutAlignItems::Start => AlignItems::FlexStart,
        LayoutAlignItems::End => AlignItems::FlexEnd,
        LayoutAlignItems::Baseline => AlignItems::Baseline,
    }
}

fn layout_align_self_to_taffy(val: LayoutAlignSelfValue) -> Option<AlignSelf> {
    match val.get_property_or_default().unwrap_or_default() {
        LayoutAlignSelf::Auto => None, /* Auto means inherit from parent's align-items (for non-abspos; abspos auto computes to itself per spec) */
        LayoutAlignSelf::Start => Some(AlignSelf::FlexStart),
        LayoutAlignSelf::End => Some(AlignSelf::FlexEnd),
        LayoutAlignSelf::Center => Some(AlignSelf::Center),
        LayoutAlignSelf::Baseline => Some(AlignSelf::Baseline),
        LayoutAlignSelf::Stretch => Some(AlignSelf::Stretch),
    }
}

fn layout_align_content_to_taffy(val: LayoutAlignContentValue) -> AlignContent {
    match val.get_property_or_default().unwrap_or_default() {
        LayoutAlignContent::Start => AlignContent::FlexStart,
        LayoutAlignContent::End => AlignContent::FlexEnd,
        LayoutAlignContent::Center => AlignContent::Center,
        LayoutAlignContent::Stretch => AlignContent::Stretch,
        LayoutAlignContent::SpaceBetween => AlignContent::SpaceBetween,
        LayoutAlignContent::SpaceAround => AlignContent::SpaceAround,
    }
}

fn layout_justify_content_to_taffy(val: LayoutJustifyContentValue) -> JustifyContent {
    match val.get_property_or_default().unwrap_or_default() {
        LayoutJustifyContent::FlexStart => JustifyContent::FlexStart,
        LayoutJustifyContent::FlexEnd => JustifyContent::FlexEnd,
        LayoutJustifyContent::Start => JustifyContent::Start,
        LayoutJustifyContent::End => JustifyContent::End,
        LayoutJustifyContent::Center => JustifyContent::Center,
        LayoutJustifyContent::SpaceBetween => JustifyContent::SpaceBetween,
        LayoutJustifyContent::SpaceAround => JustifyContent::SpaceAround,
        LayoutJustifyContent::SpaceEvenly => JustifyContent::SpaceEvenly,
    }
}

fn layout_justify_items_to_taffy(
    val: azul_css::props::property::LayoutJustifyItemsValue,
) -> AlignItems {
    use azul_css::props::layout::grid::LayoutJustifyItems;
    match val.get_property_or_default().unwrap_or_default() {
        LayoutJustifyItems::Start => AlignItems::Start,
        LayoutJustifyItems::End => AlignItems::End,
        LayoutJustifyItems::Center => AlignItems::Center,
        LayoutJustifyItems::Stretch => AlignItems::Stretch,
    }
}

// TODO: visibility, z_index still missing
// --- CSS <-> Taffy conversion functions ---

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use azul_core::{dom::NodeId, geom::LogicalSize, styled_dom::StyledDom};
use azul_css::props::{
    layout::{LayoutHeight, LayoutWidth},
    property::{CssProperty, CssPropertyType},
};
use taffy::{
    compute_cached_layout, compute_flexbox_layout, compute_grid_layout, compute_leaf_layout,
    prelude::*, CacheTree, LayoutFlexboxContainer, LayoutGridContainer, LayoutInput, LayoutOutput,
    RunMode,
};

use crate::{
    font_traits::{FontLoaderTrait, ParsedFontTrait},
    solver3::{
        fc::{
            translate_taffy_point_back, translate_taffy_size_back, FloatingContext,
            LayoutConstraints, TextAlign as FcTextAlign,
        },
        getters::{
            get_align_content, get_align_items, get_css_bottom, get_css_box_sizing, get_css_height, get_css_left,
            get_css_margin_bottom, get_css_margin_left, get_css_margin_right, get_css_margin_top,
            get_css_max_height, get_css_max_width, get_css_min_height, get_css_min_width,
            get_css_padding_bottom, get_css_padding_left, get_css_padding_right,
            get_css_padding_top, get_css_right, get_css_top, get_css_width, get_flex_direction,
            get_position, MultiValue,
        },
        layout_tree::{get_display_type, LayoutTree},
        sizing, LayoutContext,
    },
};

/// Coordinate space the `taffy_content_*` arguments of
/// [`compute_taffy_scrollbar_info`] are measured in.
#[derive(Copy, Clone, PartialEq, Eq)]
enum ContentSizeOrigin {
    /// Taffy's `LayoutOutput::content_size`: child extents measured from the
    /// BORDER-BOX origin, so the leading border + padding ride along as an
    /// offset and the flex path adds the trailing padding on top.
    BorderBox,
    /// Our own BFC/IFC `overflow_size`, already relative to the content box.
    ContentBox,
}

/// Whether a box's own `min-width` / `max-width` can move its width away from
/// the width its content was laid out at: a `max-width`, or a `min-width`
/// above zero. An auto or zero `min-width` clamps nothing.
fn width_can_be_clamped(style: &Style) -> bool {
    !style.max_size.width.is_auto()
        || !(style.min_size.width.is_auto() || style.min_size.width == Dimension::length(0.0))
}

/// Shared scrollbar detection for Taffy-managed flex/grid nodes.
///
/// When Taffy lays out a flex/grid container, it may expand the container
/// beyond the CSS-specified size (Taffy doesn't know about `overflow`).
/// This function resolves the CSS-constrained container size, computes
/// content vs. container overflow, and returns the resulting `ScrollbarRequirements`
/// plus the effective content size (for `overflow_content_size`).
///
/// Returns `(scrollbar_info, effective_content_width, effective_content_height)`.
fn compute_taffy_scrollbar_info<T: ParsedFontTrait>(
    ctx: &LayoutContext<'_, T>,
    tree: &LayoutTree,
    node_idx: usize,
    result_width: f32,
    result_height: f32,
    taffy_content_width: f32,
    taffy_content_height: f32,
    content_origin: ContentSizeOrigin,
) -> (crate::solver3::scrollbar::ScrollbarRequirements, f32, f32) {
    use crate::solver3::scrollbar::ScrollbarRequirements;

    let node = tree.get(LayoutNodeId::new(node_idx));
    let dom_id = node.and_then(|n| n.dom_node_id);

    let Some(dom_id) = dom_id else {
        return (ScrollbarRequirements::default(), 0.0, 0.0);
    };

    let styled_node_state = ctx
        .styled_dom
        .styled_nodes
        .as_container()
        .get(dom_id)
        .map_or_default(|s| s.styled_node_state);

    // Compute padding + border from the node's box_props
    let (padding_width, padding_height, border_width, border_height, border_left, border_top) =
        tree.get(LayoutNodeId::new(node_idx))
            .map_or((0.0, 0.0, 0.0, 0.0, 0.0, 0.0), |node| {
                let bp = node.box_props.unpack();
                (
                    bp.padding.left + bp.padding.right,
                    bp.padding.top + bp.padding.bottom,
                    bp.border.left + bp.border.right,
                    bp.border.top + bp.border.bottom,
                    bp.border.left,
                    bp.border.top,
                )
            });

    // Use CSS-specified dimensions as the container constraint.
    // Taffy may have expanded the box beyond these, but the CSS spec says
    // the container clips at the specified size.
    let css_height = get_css_height(ctx.styled_dom, dom_id, &styled_node_state);
    let css_width = get_css_width(ctx.styled_dom, dom_id, &styled_node_state);

    let result_content_w = result_width - padding_width - border_width;
    let result_content_h = result_height - padding_height - border_height;

    let css_container_w = css_width
        .exact()
        .and_then(|w| css_width_to_px(&w))
        .unwrap_or(result_content_w)
        .max(0.0);

    let css_container_h = css_height
        .exact()
        .and_then(|h| css_height_to_px(&h))
        .unwrap_or(result_content_h)
        .max(0.0);

    // Content size: use the caller's content_size if non-zero,
    // else result size minus padding/border (Taffy expanded to fit).
    //
    // IMPORTANT: Taffy's content_size is measured from (0,0) of the BORDER box.
    // Child positions therefore carry border.left/top AND the leading padding as
    // an offset, and the flex path adds the TRAILING padding on top
    // (`content_size.height += content_box_inset.bottom - border.bottom`).
    // container_size below is a content-box size, so the whole inset has to come
    // off to align the coordinate spaces: subtracting only the border left a
    // `padding-top: 18px` container reporting content = viewport + 18px, i.e. a
    // phantom `overflow: auto` scrollbar whose thumb spans ~98% of the track and
    // whose max_scroll is 18px. Subtracting the padding SUM (leading + trailing)
    // leaves the pure child extent, so a container whose children fit reports
    // content == container (no bar) and a genuinely overflowing one keeps
    // max_scroll = children − content box.
    //
    // Our own BFC/IFC overflow_size is already content-box relative and must not
    // be adjusted at all — hence `content_origin`.
    let (inset_w, inset_h) = match content_origin {
        ContentSizeOrigin::BorderBox => (border_left + padding_width, border_top + padding_height),
        ContentSizeOrigin::ContentBox => (0.0, 0.0),
    };
    let content_w = if taffy_content_width > 0.0 {
        (taffy_content_width - inset_w).max(0.0)
    } else {
        result_content_w.max(0.0)
    };
    let content_h = if taffy_content_height > 0.0 {
        (taffy_content_height - inset_h).max(0.0)
    } else {
        result_content_h.max(0.0)
    };

    let content_size = LogicalSize::new(content_w, content_h);
    let container_size = LogicalSize::new(css_container_w, css_container_h);

    let scrollbar_info = crate::solver3::cache::compute_scrollbar_info_core(
        ctx,
        dom_id,
        &styled_node_state,
        content_size,
        container_size,
    );

    (scrollbar_info, content_w, content_h)
}

/// Convert `LayoutWidth::Px(…)` to `f32`, returning None for non-px units.
fn css_width_to_px(w: &LayoutWidth) -> Option<f32> {
    match w {
        LayoutWidth::Px(px) => pixel_value_to_pixels_fallback(px),
        _ => None,
    }
}

/// Convert `LayoutHeight::Px(…)` to `f32`, returning None for non-px units.
fn css_height_to_px(h: &LayoutHeight) -> Option<f32> {
    match h {
        LayoutHeight::Px(px) => pixel_value_to_pixels_fallback(px),
        _ => None,
    }
}

/// `style` of a box under the `zoom` of its subtree (`zoom` other than 1): every absolute length of
/// it scaled - the sizes and their bounds, the margins, the padding, the borders, the insets, the
/// gaps, the flex basis and the fixed tracks of a grid. CSS Viewport `zoom` scales the box and
/// everything inside it; the block layout reads its lengths through `getters::zoomed_length`, and
/// a flex or grid item is laid out by taffy from THIS style, so this is where its lengths are
/// scaled. Percentages, `auto`, `fr` and `calc()` are not lengths: they follow what they are of.
fn zoom_taffy_style(style: &mut Style, zoom: f32) {
    fn dimension(d: Dimension, zoom: f32) -> Dimension {
        let raw = d.into_raw();
        if raw.tag() == CompactLength::LENGTH_TAG {
            Dimension::length(raw.value() * zoom)
        } else {
            d
        }
    }
    fn length_percentage(d: LengthPercentage, zoom: f32) -> LengthPercentage {
        let raw = d.into_raw();
        if raw.tag() == CompactLength::LENGTH_TAG {
            LengthPercentage::length(raw.value() * zoom)
        } else {
            d
        }
    }
    fn length_percentage_auto(d: LengthPercentageAuto, zoom: f32) -> LengthPercentageAuto {
        let raw = d.into_raw();
        if raw.tag() == CompactLength::LENGTH_TAG {
            LengthPercentageAuto::length(raw.value() * zoom)
        } else {
            d
        }
    }
    fn min_track(t: MinTrackSizingFunction, zoom: f32) -> MinTrackSizingFunction {
        let raw = t.into_raw();
        if raw.tag() == CompactLength::LENGTH_TAG {
            MinTrackSizingFunction::length(raw.value() * zoom)
        } else {
            t
        }
    }
    fn max_track(t: MaxTrackSizingFunction, zoom: f32) -> MaxTrackSizingFunction {
        let raw = t.into_raw();
        if raw.tag() == CompactLength::LENGTH_TAG {
            MaxTrackSizingFunction::length(raw.value() * zoom)
        } else {
            t
        }
    }
    fn track(t: TrackSizingFunction, zoom: f32) -> TrackSizingFunction {
        minmax(min_track(t.min, zoom), max_track(t.max, zoom))
    }
    for size in [&mut style.size, &mut style.min_size, &mut style.max_size] {
        size.width = dimension(size.width, zoom);
        size.height = dimension(size.height, zoom);
    }
    for rect in [&mut style.padding, &mut style.border] {
        rect.left = length_percentage(rect.left, zoom);
        rect.right = length_percentage(rect.right, zoom);
        rect.top = length_percentage(rect.top, zoom);
        rect.bottom = length_percentage(rect.bottom, zoom);
    }
    for rect in [&mut style.margin, &mut style.inset] {
        rect.left = length_percentage_auto(rect.left, zoom);
        rect.right = length_percentage_auto(rect.right, zoom);
        rect.top = length_percentage_auto(rect.top, zoom);
        rect.bottom = length_percentage_auto(rect.bottom, zoom);
    }
    style.gap.width = length_percentage(style.gap.width, zoom);
    style.gap.height = length_percentage(style.gap.height, zoom);
    style.flex_basis = dimension(style.flex_basis, zoom);
    // The tracks of a grid: the lengths of `grid-template-columns` and `-rows` and of the tracks
    // `grid-auto-columns` and `-rows` make for the items that have none. `fr`, `auto`,
    // `min-content`, `max-content` and percentages are not lengths.
    for component in style
        .grid_template_columns
        .iter_mut()
        .chain(style.grid_template_rows.iter_mut())
    {
        match component {
            GridTemplateComponent::Single(single) => *single = track(*single, zoom),
            GridTemplateComponent::Repeat(repetition) => {
                for repeated in &mut repetition.tracks {
                    *repeated = track(*repeated, zoom);
                }
            }
        }
    }
    for implicit in style
        .grid_auto_columns
        .iter_mut()
        .chain(style.grid_auto_rows.iter_mut())
    {
        *implicit = track(*implicit, zoom);
    }
}

// Helper function to convert MultiValue<PixelValue> to LengthPercentageAuto
fn multi_value_to_lpa(mv: MultiValue<PixelValue>) -> LengthPercentageAuto {
    match mv {
        MultiValue::Auto | MultiValue::Initial | MultiValue::Inherit => {
            LengthPercentageAuto::auto()
        }
        MultiValue::Exact(pv) => pixel_value_to_pixels_fallback(&pv)
            .map(LengthPercentageAuto::length)
            .or_else(|| {
                percent_factor(&pv).map(LengthPercentageAuto::percent)
            })
            .unwrap_or_else(LengthPercentageAuto::auto),
    }
}

// Helper function to convert MultiValue<PixelValue> to LengthPercentageAuto for margins
// CSS spec: margin initial value is 0, but `auto` has special centering meaning in flexbox
fn multi_value_to_lpa_margin(mv: MultiValue<PixelValue>) -> LengthPercentageAuto {
    match mv {
        MultiValue::Auto => {
            LengthPercentageAuto::auto() // Preserve auto for flexbox centering
        }
        MultiValue::Initial | MultiValue::Inherit => {
            LengthPercentageAuto::length(0.0) // Margins' initial value is 0
        }
        MultiValue::Exact(pv) => {
            pixel_value_to_pixels_fallback(&pv)
                .map(LengthPercentageAuto::length)
                .or_else(|| {
                    percent_factor(&pv).map(LengthPercentageAuto::percent)
                })
                .unwrap_or_else(|| LengthPercentageAuto::length(0.0)) // Fallback to 0 for
                                                                      // margins
        }
    }
}

/// `em` / `rem` resolved against the NODE's font sizes; every other unit as
/// [`pixel_value_to_pixels_fallback`].
///
/// The fallback's `DEFAULT_FONT_SIZE`
/// (16 px) is only right for a 16 px font: a widget label's `margin: 1em`
/// at 11 px came out as 16 px top and bottom, which is the bug class "a
/// relative unit resolved against a constant" — use this wherever the font
/// size is known.
fn pixel_value_to_pixels_ctx(pv: &PixelValue, em_size: f32, rem_size: f32) -> Option<f32> {
    match pv.metric {
        SizeMetric::Em => Some(capped_length_px(pv.number.get() * em_size, em_size)),
        SizeMetric::Rem => Some(capped_length_px(pv.number.get() * rem_size, rem_size)),
        _ => pixel_value_to_pixels_fallback(pv),
    }
}

/// [`multi_value_to_lpa_margin`] with the node's font sizes for `em` / `rem`.
fn multi_value_to_lpa_margin_ctx(
    mv: MultiValue<PixelValue>,
    em_size: f32,
    rem_size: f32,
) -> LengthPercentageAuto {
    match mv {
        MultiValue::Exact(pv) if matches!(pv.metric, SizeMetric::Em | SizeMetric::Rem) => {
            pixel_value_to_pixels_ctx(&pv, em_size, rem_size).map_or_else(
                || LengthPercentageAuto::length(0.0),
                LengthPercentageAuto::length,
            )
        }
        other => multi_value_to_lpa_margin(other),
    }
}

/// [`multi_value_to_lp`] with the node's font sizes for `em` / `rem`.
fn multi_value_to_lp_ctx(
    mv: MultiValue<PixelValue>,
    em_size: f32,
    rem_size: f32,
) -> LengthPercentage {
    match mv {
        MultiValue::Exact(pv) if matches!(pv.metric, SizeMetric::Em | SizeMetric::Rem) => {
            pixel_value_to_pixels_ctx(&pv, em_size, rem_size)
                .map_or(LengthPercentage::ZERO, LengthPercentage::length)
        }
        other => multi_value_to_lp(other),
    }
}

// Helper function to convert MultiValue<PixelValue> to LengthPercentage
fn multi_value_to_lp(mv: MultiValue<PixelValue>) -> LengthPercentage {
    match mv {
        MultiValue::Auto | MultiValue::Initial | MultiValue::Inherit => LengthPercentage::ZERO,
        MultiValue::Exact(pv) => pixel_value_to_pixels_fallback(&pv)
            .map(LengthPercentage::length)
            .or_else(|| percent_factor(&pv).map(LengthPercentage::percent))
            .unwrap_or(LengthPercentage::ZERO),
    }
}

// Helper function to convert plain PixelValue to LengthPercentage
/// Converts Azul's CSS overflow value to Taffy's Overflow enum.
///
/// Taffy only has Visible, Clip, Hidden, Scroll (no Auto).
/// CSS `auto` behaves like `scroll` from a layout perspective —
/// it constrains the container and enables scrolling.
#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
const fn azul_overflow_to_taffy(
    ov: MultiValue<azul_css::props::layout::LayoutOverflow>,
) -> taffy::Overflow {
    use azul_css::props::layout::LayoutOverflow;
    match ov {
        MultiValue::Exact(LayoutOverflow::Visible) => taffy::Overflow::Visible,
        MultiValue::Exact(LayoutOverflow::Hidden) => taffy::Overflow::Hidden,
        MultiValue::Exact(LayoutOverflow::Scroll) => taffy::Overflow::Scroll,
        MultiValue::Exact(LayoutOverflow::Auto) => taffy::Overflow::Scroll, /* Auto acts like scroll for layout */
        MultiValue::Exact(LayoutOverflow::Clip) => taffy::Overflow::Clip,
        _ => taffy::Overflow::Visible, // default
    }
}

fn pixel_to_lp(pv: PixelValue) -> LengthPercentage {
    pixel_value_to_pixels_fallback(&pv)
        .map(LengthPercentage::length)
        .or_else(|| percent_factor(&pv).map(LengthPercentage::percent))
        .unwrap_or(LengthPercentage::ZERO)
}

/// [`pixel_to_lp`] with the node's font sizes for `em` / `rem`.
fn pixel_to_lp_ctx(pv: PixelValue, em_size: f32, rem_size: f32) -> LengthPercentage {
    pixel_value_to_pixels_ctx(&pv, em_size, rem_size)
        .map(LengthPercentage::length)
        .or_else(|| percent_factor(&pv).map(LengthPercentage::percent))
        .unwrap_or(LengthPercentage::ZERO)
}

/// Whether the main axis of `id`, as a flex item, is its width.
///
/// That is so where its parent is a flex container whose `flex-direction` is `row` (the default) or `row-reverse`.
fn main_axis_is_the_width(styled_dom: &StyledDom, id: NodeId) -> bool {
    let Some(parent) = styled_dom.node_hierarchy.as_ref()[id.index()].parent_id() else {
        return false;
    };
    if !matches!(get_display_type(styled_dom, parent), LayoutDisplay::Flex | LayoutDisplay::InlineFlex) {
        return false;
    }
    let parent_state = &styled_dom.styled_nodes.as_container()[parent].styled_node_state;
    !matches!(
        get_flex_direction(styled_dom, parent, parent_state),
        MultiValue::Exact(LayoutFlexDirection::Column | LayoutFlexDirection::ColumnReverse)
    )
}

/// Clears the `width` of an item that a `flex-basis` other than `auto` stands in for.
///
/// The basis takes the place of the width where the width is the item's main axis, so the width is cleared for taffy there. That is
/// a workaround older than taffy 0.10, which prefers the basis to the size by itself; it is kept for rows as it was. In a column the
/// basis is the item's HEIGHT and its `width` is its cross size, which the basis does not touch: clearing it laid a
/// `width: 36px; flex-basis: 0px` item out as wide as its 18 px column, and the column's `overflow-x: hidden` cut off what stood out
/// of the item (the rail's hit slop). Where the parent is no flex container the basis has no meaning and the width stays.
fn definite_basis_takes_the_width(styled_dom: &StyledDom, id: NodeId, basis: Dimension, taffy_style: &mut Style) {
    if basis != Dimension::auto() && main_axis_is_the_width(styled_dom, id) {
        taffy_style.size.width = Dimension::auto();
    }
}

/// The scrollbars the children of a container are laid out inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bars {
    None,
    /// The vertical one, which makes the room narrower.
    Side,
    /// The horizontal one, which makes it lower.
    Foot,
    Both,
}

impl Bars {
    const fn of(side: bool, foot: bool) -> Self {
        match (side, foot) {
            (false, false) => Self::None,
            (true, false) => Self::Side,
            (false, true) => Self::Foot,
            (true, true) => Self::Both,
        }
    }

    const fn side(self) -> bool {
        match self {
            Self::Side | Self::Both => true,
            Self::None | Self::Foot => false,
        }
    }

    const fn foot(self) -> bool {
        match self {
            Self::Foot | Self::Both => true,
            Self::None | Self::Side => false,
        }
    }

    const fn and(self, other: Self) -> Self {
        Self::of(self.side() || other.side(), self.foot() || other.foot())
    }
}

/// Who finds out that a container needs a vertical scrollbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SideBar {
    /// Its own layout: a flex or grid item is laid out again inside the bar it turns out to need.
    Found,
    /// The pass, which sees the bar a container in block flow ended with and goes round once more.
    AsLastLaidOut,
}

/// The DOM node of the layout node `node_idx`, if its taffy layout takes the room of a scrollbar out of its children.
///
/// That is a flex or grid container that scrolls (`overflow: auto | scroll`) and has a parent: the root of the layout
/// tree is the viewport's, whose bar is an overlay.
fn scrolling_container<T: ParsedFontTrait>(
    ctx: &LayoutContext<'_, T>,
    tree: &LayoutTree,
    node_idx: usize,
) -> Option<NodeId> {
    use azul_css::props::layout::LayoutOverflow;
    let node = tree.get(LayoutNodeId::new(node_idx))?;
    node.parent?;
    let dom_id = node.dom_node_id?;
    let state = ctx
        .styled_dom
        .styled_nodes
        .as_container()
        .get(dom_id)
        .map_or_default(|s| s.styled_node_state);
    let scrolls = |overflow: LayoutOverflow| matches!(overflow, LayoutOverflow::Auto | LayoutOverflow::Scroll);
    (scrolls(get_overflow_y(ctx.styled_dom, dom_id, &state).unwrap_or_default())
        || scrolls(get_overflow_x(ctx.styled_dom, dom_id, &state).unwrap_or_default()))
    .then_some(dom_id)
}

/// The gutter the taffy layout of the container `node_idx` is laid out inside, in px.
///
/// It is what `scrollbar_reservation` says of a scroll container and nothing of any other node. The formatting context reports
/// it (`BfcLayoutResult::reserved_scrollbar_width`), so a container that then needs exactly this much asks for no other pass.
pub(crate) fn container_gutter<T: ParsedFontTrait>(
    ctx: &LayoutContext<'_, T>,
    tree: &LayoutTree,
    node_idx: usize,
) -> f32 {
    scrolling_container(ctx, tree, node_idx).map_or(0.0, |dom_id| {
        crate::solver3::scrollbar::scrollbar_reservation(ctx, tree, node_idx, dom_id)
    })
}

/// Slow path for flex-basis: full property cache lookup + decode.
/// Extracted to avoid duplicating the logic in the compact fast-path fallback.
#[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                             // pixel/coord path or to avoid churning call sites for
                                             // a perf-neutral change)
fn flex_basis_slow_path(
    styled_dom: &StyledDom,
    cache: &azul_core::prop_cache::CssPropertyCache,
    node_data: &azul_core::dom::NodeData,
    id: &NodeId,
    node_state: &azul_core::styled_dom::StyledNodeState,
    taffy_style: &mut Style,
) -> Dimension {
    cache
        .get_property(node_data, id, node_state, &CssPropertyType::FlexBasis)
        .and_then(|p| {
            if let CssProperty::FlexBasis(v) = p {
                let basis = match v.get_property_or_default().unwrap_or_default() {
                    LayoutFlexBasis::Auto => Dimension::auto(),
                    LayoutFlexBasis::Exact(pv) => pixel_value_to_pixels_fallback(&pv)
                        .map(Dimension::length)
                        .or_else(|| percent_factor(&pv).map(Dimension::percent))
                        .unwrap_or_else(Dimension::auto),
                };
                definite_basis_takes_the_width(styled_dom, *id, basis, taffy_style);
                Some(basis)
            } else {
                None
            }
        })
        .unwrap_or_else(Dimension::auto)
}

/// The bridge struct that implements Taffy's traits.
/// It holds mutable references to the solver's data structures, allowing Taffy
/// to read styles and write layout results back into our `LayoutTree`.
struct TaffyBridge<'a, 'b, T: ParsedFontTrait> {
    ctx: &'a mut LayoutContext<'b, T>,
    tree: &'a mut LayoutTree,
    /// Raw pointer to text cache - needed because we can't have multiple &mut references
    /// SAFETY: This pointer is only valid for the lifetime of the `TaffyBridge`
    /// and must only be used within `compute_child_layout` callbacks
    text_cache: *mut crate::font_traits::TextLayoutCache,
    /// The style of a node without a DOM node (anonymous boxes).
    default_style: Style,
    /// Flex ROWS whose width alone is being measured, innermost last (see
    /// `compute_child_layout`): their items' heights are not laid out.
    width_only_rows: Vec<WidthOnlyRow>,
    /// The nodes whose width-only answers (`NodeCache::taffy_width_only`)
    /// THIS bridge started while their taffy cache was empty: everything
    /// kept for such a node was answered by this bridge, after whatever
    /// emptied the cache. See [`Self::width_only_answer_kept`].
    width_only_fresh: std::collections::HashSet<usize>,
}

/// A flex row whose width alone is being measured, and the room it was asked in.
struct WidthOnlyRow {
    node_idx: usize,
    room: AvailableSpace,
}

/// What a layout pass keeps for its taffy bridges (`solver3::PassMemo::taffy`):
/// the taffy styles of the styled DOM's nodes.
///
/// A bridge is made for every flex or grid container a block, an inline or
/// the positioning pass lays out (`layout_taffy_subtree`) - hundreds per
/// layout of a node graph - and each bridge held these memos itself: a cell
/// per node of the WHOLE document (and one per layout box) initialised and
/// dropped with every bridge, and the style of every node a bridge reached
/// converted again (`translate_style_to_taffy`, some 36 cascade getters per
/// node). The styles are a function of the styled DOM alone, and a
/// `LayoutContext` holds one styled DOM for its whole life: the pass keeps
/// them, sized by its first bridge.
///
/// Reached through `&self` of a bridge (`self.ctx.pass_memo.taffy`), so a
/// lent `&Style` ends before any `&mut self` call, as when the bridge owned
/// the memos; a bridge made inside another one (a flex container in a block
/// in a flex item) reads and fills the same cells.
#[derive(Default)]
pub struct TaffyPassMemo {
    /// Heap-pinned `CalcResolveContext`s whose addresses are passed into taffy
    /// `Dimension::calc(ptr)`. Kept alive for the duration of the layout pass,
    /// with the styles that hold those pointers ([`Self::dom_styles`]):
    /// nothing is ever taken out of it.
    /// Uses `RefCell` because `get_core_container_style` takes `&self`.
    // Box gives each CalcResolveContext a stable heap address for the `*const` handed to
    // taffy `Dimension::calc()`; a plain Vec<T> would invalidate those pointers on realloc.
    #[allow(clippy::vec_box)]
    calc_storage: std::cell::RefCell<Vec<Box<CalcResolveContext>>>,
    /// Memoised `translate_style_to_taffy` results, indexed by DOM node id
    /// (`NodeId::index`). Taffy calls `get_core_container_style` many times
    /// per node during a single layout pass; each build is ~13
    /// `cache.get_property` cascade walks.
    /// Built once per node and LENT, never cloned: a hashed memo that handed
    /// out clones (a `Style` holds Vecs) was 8% of a 300-contact list's layout
    /// (`AzContacts`, 2026-10-06).
    ///
    /// Each cell holds its style BOXED: there is one cell per node of the
    /// WHOLE document, and a `Style` is several hundred bytes. A pointer per
    /// node is 8 bytes.
    dom_styles: Vec<std::cell::OnceCell<Box<Style>>>,
    /// The style of a layout box WITHOUT A PARENT (the root of the layout
    /// tree): its DOM node's with the margin zeroed
    /// ([`TaffyBridge::root_style`]), indexed by DOM node id like
    /// [`Self::dom_styles`]. Its cells are made when the first such box is
    /// asked for its style - a pass whose root is no flex or grid container
    /// never makes them.
    root_styles: std::cell::OnceCell<Vec<std::cell::OnceCell<Box<Style>>>>,
    /// The style of a clipped flex item as its row counts it when it is asked how wide its content is
    /// ([`TaffyBridge::counted_style`]), indexed and made like [`Self::root_styles`].
    counted_styles: std::cell::OnceCell<Vec<std::cell::OnceCell<Box<Style>>>>,
    /// The measurement this pass last stored into a slot class of a node's
    /// taffy cache, by (layout node, slot class), for the nodes that keep no
    /// second way yet (`NodeCache::taffy_measure_spill`): what that class of
    /// the cache holds until the next store into it. That store evicts it and
    /// makes the node's second way, which takes the evicted measurement in
    /// from here ([`TaffyBridge::cache_store`]) - the second way keeps every
    /// measurement stored from then on, and this was the one it missed.
    last_measures: HashMap<(usize, usize), SpilledMeasure>,
    /// `Some` while a measure is computed whose writes are taken back when it
    /// is done ([`MeasureJournal`]): the measurements stored for the nodes
    /// below it meanwhile, by any bridge of the pass, to be stored again
    /// once the nodes hold what they held before.
    measure_journal: Option<Vec<KeptMeasure>>,
    /// How many computations of this pass wrote into the tree and left what
    /// they wrote: a final layout, a measure that is not journaled, a
    /// cleared taffy cache. A flex or grid container whose measure moved
    /// this number by nothing holds what its last final layout wrote
    /// ([`TaffyBridge::compute_child_layout`]).
    unrestored_writes: u64,
}

/// A measurement the nodes below a journaled measure answered while it was
/// computed ([`MeasureJournal`]): taken back with everything else those nodes
/// held, and stored again, through the function that stored it, on what they
/// held before.
#[derive(Debug, Clone, Copy)]
enum KeptMeasure {
    /// [`TaffyBridge::cache_store`] of a `RunMode::ComputeSize` answer.
    Stored {
        node_idx: usize,
        input: LayoutInput,
        output: LayoutOutput,
    },
    /// A pure content measure (`LayoutNodeWarm::measured_content_sizes`), at
    /// min-content or at max-content.
    Pure {
        node_idx: usize,
        min_content: bool,
        output: LayoutOutput,
    },
    /// [`TaffyBridge::keep_width_only_answer`].
    WidthOnly {
        node_idx: usize,
        input: LayoutInput,
        width: f32,
    },
}

/// What one node held before a journaled measure.
struct JournaledNode {
    index: usize,
    hot: crate::solver3::layout_tree::LayoutNodeHot,
    warm: crate::solver3::layout_tree::LayoutNodeWarm,
    cold: Option<crate::solver3::layout_tree::LayoutNodeCold>,
    cache: Option<crate::solver3::cache::NodeCache>,
}

/// A3-solver-17c: what the subtree of a block or inline box held before a
/// MEASURE of it was computed, to be put back when the measure is done.
///
/// A measure of such a box lays its content out at the measure's constraints
/// (`compute_non_flex_layout`): the lines of its text, the sizes and offsets
/// of its children, their scrollbars and per-node caches then describe that
/// question, not the box's last final layout. The final layout taffy's cache
/// holds was therefore marked stale by every computed measure
/// (`NodeCache::final_layout_current`) and computed again - a second layout of
/// the subtree for every question a warm pass had to compute.
///
/// With the journal a measure leaves the subtree as it found it: every node
/// of it is copied before (hot, warm and cold data, its `NodeCache`), moved
/// back after, and the final layout stays current. Only the OUTERMOST measure
/// of a pass keeps a journal (`TaffyPassMemo::measure_journal`): what is
/// computed inside it - by this bridge or one made below it - is put back
/// with the rest. The measurements the nodes below answered meanwhile are
/// answers, not layout: they are stored again afterwards ([`KeptMeasure`]),
/// and the lines a measure flowed at the min- or max-content width stay in
/// their node ([`keep_inline_answers`]).
///
/// Opened only for a box whose final layout is current (a first layout pays
/// nothing), and for a subtree of at most [`JOURNALED_NODES_AT_MOST`] boxes.
/// `AZ_NO_TAFFY_MEASURE_JOURNAL` in the environment turns it off: every
/// computed measure then marks the final layout stale, as before.
struct MeasureJournal {
    nodes: Vec<JournaledNode>,
    /// `TaffyPassMemo::unrestored_writes` when the journal was opened.
    writes: u64,
}

/// Keeps on `restored` - a node as it was before a journaled measure
/// ([`MeasureJournal`]) - what the measure answered about the node's text,
/// from `measured`, the node as the measure left it.
///
/// A measure of an inline formatting context at the min- or the max-content
/// width flows its text and keeps the lines in a slot of their own, beside the
/// final layout (`LayoutNodeWarm::inline_measure_layouts`): the next measure
/// at that width flows nothing. Like a stored taffy answer ([`KeptMeasure`])
/// that slot is an answer, not layout - but it sits in the node, and the
/// journal put the node back as it was: the slot was gone, and every later
/// measure of the node flowed its text again (a label measured twice and laid
/// out at a new width flowed three times,
/// `a_hovered_label_flows_its_text_once_however_often_it_is_measured`).
///
/// Kept: a slot the measure filled, when its lines are of the content the
/// node's final layout is of (or the node holds no final layout) and the node
/// holds no measure of that content at that width already - its own stays.
/// The slots of other content go, as where a layout is stored
/// (`InlineMeasureLayouts::retain_content`). And the collection of the inline
/// content, when the node held none: it names what it is valid for itself
/// (`CachedInlineContent`).
///
/// The same for a measure at a DEFINITE width - "how tall at this width?",
/// what a flex container asks of an item before it lays it out. Its lines
/// took the place of the node's final layout (a layout at a definite width
/// is the final one to `layout_ifc`), and the journal put the old final
/// layout back: the measure's lines were gone, the container's next question
/// at that width flowed the text again, and so did the final layout it then
/// gave the item at that width - a hover that narrows a label by 12 px
/// flowed it three times for one. They are kept in the slot of their own
/// (`InlineMeasureLayouts::definite`), where `layout_ifc` finds them for a
/// visit at their width and makes them the final layout. Not kept when the
/// node's final layout answers that width itself (the measure found it).
fn keep_inline_answers(
    restored: &mut crate::solver3::layout_tree::LayoutNodeWarm,
    measured: crate::solver3::layout_tree::LayoutNodeWarm,
) {
    use crate::solver3::layout_tree::InlineMeasureLayouts;

    if restored.inline_content_cache.is_none() {
        restored.inline_content_cache = measured.inline_content_cache;
    }
    // The content the node's layouts are of: its final layout's.
    let content = restored
        .inline_layout_result
        .as_deref()
        .map(|laid_out| laid_out.inline_content_hash);
    // The lines the measure kept at the min- and at the max-content width.
    // (What it holds in the slot of a definite width is the node's own, from
    // before: the node has it.)
    if let Some(measures) = measured.inline_measure_layouts {
        let InlineMeasureLayouts {
            min_content,
            max_content,
            definite: _,
        } = *measures;
        for layout in [min_content, max_content].into_iter().flatten() {
            let hash = layout.inline_content_hash;
            if content.is_some_and(|of_final| of_final != hash) {
                continue;
            }
            let kept = restored
                .inline_measure_layouts
                .get_or_insert_with(Box::default);
            let held = kept
                .get(layout.available_width)
                .is_some_and(|own| own.inline_content_hash == hash);
            if !held {
                kept.retain_content(hash);
                kept.keep(layout);
            }
        }
    }
    // The lines the measure left as the node's layout, at a definite width.
    if let Some(lines) = measured.inline_layout_result {
        let hash = lines.inline_content_hash;
        let at = lines.available_width;
        let floats = lines.has_floats;
        let answers = |held: &crate::solver3::layout_tree::CachedInlineLayout| {
            held.inline_content_hash == hash && held.is_valid_for(at, floats)
        };
        let definite = matches!(at, crate::text3::cache::AvailableSpace::Definite(_));
        let of_this_content = content.is_none_or(|of_final| of_final == hash);
        let final_answers = restored.inline_layout_result.as_deref().is_some_and(answers);
        if definite && of_this_content && !final_answers {
            let kept = restored
                .inline_measure_layouts
                .get_or_insert_with(Box::default);
            if !kept.definite.as_ref().is_some_and(answers) {
                kept.retain_content(hash);
                kept.definite = Some(*lines);
            }
        }
    }
    if restored
        .inline_measure_layouts
        .as_deref()
        .is_some_and(InlineMeasureLayouts::is_empty)
    {
        restored.inline_measure_layouts = None;
    }
}

/// The largest subtree a [`MeasureJournal`] copies. A measure lays the whole
/// subtree out, so the copy is the smaller part of it - unless the layout is
/// served from the per-node caches of a very large subtree, which this bounds.
const JOURNALED_NODES_AT_MOST: usize = 2048;

/// How many measures were journaled on this thread ([`MeasureJournal`]), and
/// how many layouts of a box were computed in `RunMode::PerformLayout` by a
/// bridge (`TaffyBridge::compute_child_layout`: a final layout served from
/// taffy's cache is not one).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static MEASURES_JOURNALED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    pub(crate) static FINAL_LAYOUTS_COMPUTED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

impl core::fmt::Debug for TaffyPassMemo {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Not the styles themselves: a context printed for a log would carry
        // several hundred bytes of text per node.
        f.debug_struct("TaffyPassMemo")
            .field("dom_nodes", &self.dom_styles.len())
            .field(
                "styles",
                &self.dom_styles.iter().filter(|c| c.get().is_some()).count(),
            )
            .finish_non_exhaustive()
    }
}

/// How many bridges were made on this thread, and how many bytes one cell of
/// their style memos takes (`audit_tests::a3_solver`: a bridge costs a pointer
/// per node of the document, not a `Style` per node).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static BRIDGES_MADE: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    pub(crate) static STYLE_CELL_BYTES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// How many width-only runs of a flex row were computed on this thread
/// (`TaffyBridge::compute_child_layout`: the row algorithm run over the row's
/// items to answer how wide the row is; an answer found again is not a run).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static WIDTH_ONLY_ROW_RUNS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// How many DOM node styles were converted for taffy on this thread
/// (`TaffyBridge::translate_style_to_taffy`), and how many cells of the style
/// memos were made (`audit_tests::a3_solver`: once per node and pass, however
/// many bridges the pass makes).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static STYLE_CONVERSIONS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    pub(crate) static STYLE_CELLS_MADE: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

impl<'a, 'b, T: ParsedFontTrait> TaffyBridge<'a, 'b, T> {
    fn new(
        ctx: &'a mut LayoutContext<'b, T>,
        tree: &'a mut LayoutTree,
        text_cache: *mut crate::font_traits::TextLayoutCache,
    ) -> Self {
        #[cfg(test)]
        BRIDGES_MADE.with(|n| n.set(n.get() + 1));
        // The pass's style memo gets its cells from the first bridge: one per
        // node of the styled DOM, which every later bridge of the pass finds
        // again (a context holds one styled DOM for its whole life, so the
        // lengths differ only while the memo is still empty). No `&Style` is
        // lent here: `ctx` is held mutably.
        let dom_nodes = ctx.styled_dom.node_data.len();
        let memo = &mut ctx.pass_memo.taffy;
        if memo.dom_styles.len() != dom_nodes {
            #[cfg(test)]
            STYLE_CELLS_MADE.with(|n| n.set(n.get() + dom_nodes));
            memo.dom_styles = core::iter::repeat_with(std::cell::OnceCell::new)
                .take(dom_nodes)
                .collect();
            memo.root_styles = std::cell::OnceCell::new();
            memo.counted_styles = std::cell::OnceCell::new();
        }
        Self {
            ctx,
            tree,
            text_cache,
            default_style: Style::DEFAULT,
            width_only_rows: Vec::new(),
            width_only_fresh: std::collections::HashSet::new(),
        }
    }

    /// Cache-backed wrapper for `translate_style_to_taffy`: built on the
    /// first ask of the pass (`TaffyPassMemo::dom_styles`), lent after.
    /// Indexed by DOM node (not tree index) because the result depends only
    /// on the styled DOM, not on the transient layout tree.
    fn translate_style_to_taffy_cached(&self, dom_id: Option<NodeId>) -> &Style {
        let Some(id) = dom_id else {
            return &self.default_style;
        };
        match self.ctx.pass_memo.taffy.dom_styles.get(id.index()) {
            Some(cell) => {
                #[cfg(test)]
                STYLE_CELL_BYTES.with(|n| n.set(core::mem::size_of_val(cell)));
                cell.get_or_init(|| Box::new(self.translate_style_to_taffy(dom_id)))
            }
            // A node the styled DOM does not have: nothing to memoise.
            None => &self.default_style,
        }
    }

    /// Translates CSS properties from the `StyledDom` into a `taffy::Style` struct.
    /// This is the core of the integration, mapping one style system to another.
    #[allow(clippy::field_reassign_with_default)] // struct built incrementally / test setup; a struct literal is not clearer here
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse
                                     // routine (one branch per case)
    fn translate_style_to_taffy(&self, dom_id: Option<NodeId>) -> Style {
        let Some(id) = dom_id else {
            return Style::default();
        };
        #[cfg(test)]
        STYLE_CONVERSIONS.with(|n| n.set(n.get() + 1));
        let styled_dom = &self.ctx.styled_dom;
        let node_data = &styled_dom.node_data.as_ref()[id.index()];
        let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
        let cache = &styled_dom.css_property_cache.ptr;
        let mut taffy_style = Style::default();

        // Box Sizing — CSS default is content-box, but Taffy defaults to border-box
        taffy_style.box_sizing =
            match get_css_box_sizing(styled_dom, id, node_state).unwrap_or_default() {
                azul_css::props::layout::LayoutBoxSizing::BorderBox => BoxSizing::BorderBox,
                azul_css::props::layout::LayoutBoxSizing::ContentBox => BoxSizing::ContentBox,
            };

        // Display Mode
        taffy_style.display =
            layout_display_to_taffy(CssPropertyValue::Exact(get_display_type(styled_dom, id)));

        // Position
        taffy_style.position =
            from_layout_position(get_position(styled_dom, id, node_state).unwrap_or_default());

        // Inset (top, left, bottom, right) - for a box taffy POSITIONS (an
        // absolutely positioned child of a flex or grid container). A
        // relatively positioned (or sticky) item is shifted where it is
        // painted by `positioning::adjust_relative_positions`, the one pass
        // that shifts every kind of box: handed to taffy as well, a flex item
        // with `top: 10px` moved 20 px.
        taffy_style.inset = if taffy_style.position == Position::Absolute {
            Rect {
                left: multi_value_to_lpa(get_css_left(styled_dom, id, node_state)),
                right: multi_value_to_lpa(get_css_right(styled_dom, id, node_state)),
                top: multi_value_to_lpa(get_css_top(styled_dom, id, node_state)),
                bottom: multi_value_to_lpa(get_css_bottom(styled_dom, id, node_state)),
            }
        } else {
            Rect {
                left: LengthPercentageAuto::auto(),
                right: LengthPercentageAuto::auto(),
                top: LengthPercentageAuto::auto(),
                bottom: LengthPercentageAuto::auto(),
            }
        };

        // Size
        let width = get_css_width(self.ctx.styled_dom, id, node_state);
        let height = get_css_height(self.ctx.styled_dom, id, node_state);

        // Resolve node-local font sizes for calc() em/rem resolution
        let em_size = crate::solver3::getters::get_element_font_size(styled_dom, id, node_state);
        let rem_size = {
            let root_id = NodeId::new(0);
            let root_state = &styled_dom.styled_nodes.as_container()[root_id].styled_node_state;
            crate::solver3::getters::get_element_font_size(styled_dom, root_id, root_state)
        };

        let taffy_width = from_layout_width(
            width.unwrap_or_default(),
            &self.ctx.pass_memo.taffy.calc_storage,
            em_size,
            rem_size,
        );
        let taffy_height = from_layout_height(
            height.unwrap_or_default(),
            &self.ctx.pass_memo.taffy.calc_storage,
            em_size,
            rem_size,
        );

        taffy_style.size = Size {
            width: taffy_width,
            height: taffy_height,
        };

        // Overflow — CRITICAL for scroll containers.
        // Without this, Taffy's flexbox algorithm uses content size as automatic
        // minimum size, causing flex containers with overflow:auto/scroll to
        // expand to fit all content instead of clipping at the explicit size.
        // With overflow: Hidden/Scroll, Taffy sets automatic min size to 0 and
        // constrains the container.
        let overflow_x = get_overflow_x(styled_dom, id, node_state);
        let overflow_y = get_overflow_y(styled_dom, id, node_state);
        taffy_style.overflow = taffy::Point {
            x: azul_overflow_to_taffy(overflow_x),
            y: azul_overflow_to_taffy(overflow_y),
        };

        // Forward CSS aspect-ratio to taffy so flex/grid items honor it (and taffy's
        // transferred min-size suggestion works). AspectRatioValue stores width and
        // height ×1000, so the preferred ratio is simply width/height.
        #[allow(clippy::cast_precision_loss)]
        // small integer aspect-ratio components (e.g. 2000/1000)
        {
            taffy_style.aspect_ratio = match crate::solver3::getters::get_aspect_ratio_property(
                styled_dom, id, node_state,
            ) {
                MultiValue::Exact(azul_css::props::style::effects::StyleAspectRatio::Ratio(ar))
                    if ar.height != 0 =>
                {
                    Some(ar.width as f32 / ar.height as f32)
                }
                _ => None,
            };
        }

        // Min/Max Size
        // min-size:auto enables Taffy's auto minimum size algorithm which computes the
        // content size suggestion (min-content in main axis) and transferred size suggestion
        // (cross size converted through aspect ratio, if any). NOTE: aspect_ratio is not yet
        // forwarded to Taffy, so the transferred size suggestion path is incomplete.
        // NOTE: In CSS, the default min-width/min-height for flex items is `auto`
        // (which resolves to `min-content`), preventing them from shrinking below
        // their content size. We must map Auto to Dimension::Auto, NOT to 0px.
        let min_width_css = get_css_min_width(styled_dom, id, node_state);
        let min_height_css = get_css_min_height(styled_dom, id, node_state);
        let calc_storage = &self.ctx.pass_memo.taffy.calc_storage;
        let limit = |pv: PixelValue| {
            large_percent(&pv, calc_storage, em_size, rem_size)
                .unwrap_or_else(|| pixel_to_lp_ctx(pv, em_size, rem_size).into())
        };

        taffy_style.min_size = Size {
            width: match min_width_css {
                MultiValue::Auto | MultiValue::Initial | MultiValue::Inherit => Dimension::auto(),
                MultiValue::Exact(v) => limit(v.inner),
            },
            height: match min_height_css {
                MultiValue::Auto | MultiValue::Initial | MultiValue::Inherit => Dimension::auto(),
                MultiValue::Exact(v) => limit(v.inner),
            },
        };

        // For max-size, we need to handle Auto specially - it should translate to Taffy's auto, not
        // a concrete value This is CRITICAL for flexbox stretch to work: items with
        // max-height: auto CAN be stretched
        let max_width_css = get_css_max_width(styled_dom, id, node_state);
        let max_height_css = get_css_max_height(styled_dom, id, node_state);

        taffy_style.max_size = Size {
            width: match max_width_css {
                MultiValue::Auto | MultiValue::Initial | MultiValue::Inherit => Dimension::auto(),
                MultiValue::Exact(v) => limit(v.inner),
            },
            height: match max_height_css {
                MultiValue::Auto | MultiValue::Initial | MultiValue::Inherit => Dimension::auto(),
                MultiValue::Exact(v) => limit(v.inner),
            },
        };

        // Box Model (margin, padding, border)
        let margin_left_css = get_css_margin_left(styled_dom, id, node_state);
        let margin_right_css = get_css_margin_right(styled_dom, id, node_state);
        let margin_top_css = get_css_margin_top(styled_dom, id, node_state);
        let margin_bottom_css = get_css_margin_bottom(styled_dom, id, node_state);

        // `em`/`rem` against THIS node's font size (the UA `<p>` margin is
        // `1em`; resolving it against the 16 px constant gave an 11 px label
        // 16 px margins).
        taffy_style.margin = Rect {
            left: multi_value_to_lpa_margin_ctx(margin_left_css, em_size, rem_size),
            right: multi_value_to_lpa_margin_ctx(margin_right_css, em_size, rem_size),
            top: multi_value_to_lpa_margin_ctx(margin_top_css, em_size, rem_size),
            bottom: multi_value_to_lpa_margin_ctx(margin_bottom_css, em_size, rem_size),
        };

        taffy_style.padding = Rect {
            left: multi_value_to_lp_ctx(
                get_css_padding_left(styled_dom, id, node_state),
                em_size,
                rem_size,
            ),
            right: multi_value_to_lp_ctx(
                get_css_padding_right(styled_dom, id, node_state),
                em_size,
                rem_size,
            ),
            top: multi_value_to_lp_ctx(
                get_css_padding_top(styled_dom, id, node_state),
                em_size,
                rem_size,
            ),
            bottom: multi_value_to_lp_ctx(
                get_css_padding_bottom(styled_dom, id, node_state),
                em_size,
                rem_size,
            ),
        };

        // The USED widths (`getters::used_border_width` via `get_border_info`):
        // 0 for a side whose style is none, `medium` for a style without a
        // width - the same box the block layout and the painter see. The
        // declared widths alone gave a flex item a border its painter did
        // not draw (a width without a style) or none it did (a style alone).
        let used_border = crate::solver3::getters::get_border_info(styled_dom, id, node_state);
        let used = |w: Option<PixelValue>| w.map_or(MultiValue::Auto, MultiValue::Exact);
        taffy_style.border = Rect {
            left: multi_value_to_lp_ctx(
                used(
                    used_border
                        .widths
                        .left
                        .and_then(CssPropertyValue::get_property_owned)
                        .map(|w| w.inner),
                ),
                em_size,
                rem_size,
            ),
            right: multi_value_to_lp_ctx(
                used(
                    used_border
                        .widths
                        .right
                        .and_then(CssPropertyValue::get_property_owned)
                        .map(|w| w.inner),
                ),
                em_size,
                rem_size,
            ),
            top: multi_value_to_lp_ctx(
                used(
                    used_border
                        .widths
                        .top
                        .and_then(CssPropertyValue::get_property_owned)
                        .map(|w| w.inner),
                ),
                em_size,
                rem_size,
            ),
            bottom: multi_value_to_lp_ctx(
                used(
                    used_border
                        .widths
                        .bottom
                        .and_then(CssPropertyValue::get_property_owned)
                        .map(|w| w.inner),
                ),
                em_size,
                rem_size,
            ),
        };

        // Gaps. COMPACT FAST PATH: row_gap / column_gap are px slots (thousandths) in tier2_dims, which
        // spares a cascade walk per node. A gap the compact cache could not keep (em, rem, a
        // percentage: the sentinel) and every gap without a compact cache come from the
        // cascade, the longhand first, then `gap`, resolved with the node's font sizes.
        let gap_from_cascade = |longhand: CssPropertyType| -> LengthPercentage {
            let get = |ty: &CssPropertyType| cache.get_property(node_data, &id, node_state, ty);
            let gap = match get(&longhand) {
                Some(CssProperty::RowGap(v)) => v.get_property().map(|g| g.inner),
                Some(CssProperty::ColumnGap(v)) => v.get_property().map(|g| g.inner),
                _ => None,
            }
            .or_else(|| match get(&CssPropertyType::Gap) {
                Some(CssProperty::Gap(v)) => v.get_property().map(|g| g.inner),
                _ => None,
            });
            gap.map_or(LengthPercentage::ZERO, |pv| {
                pixel_to_lp_ctx(pv, em_size, rem_size)
            })
        };
        taffy_style.gap = cache.compact_cache.as_ref().map_or_else(
            || Size {
                width: gap_from_cascade(CssPropertyType::ColumnGap),
                height: gap_from_cascade(CssPropertyType::RowGap),
            },
            |cc| {
                let row = cc.tier2_dims[id.index()].row_gap;
                let col = cc.tier2_dims[id.index()].column_gap;
                let decode = |raw: azul_css::compact_cache::PxSlot,
                              longhand: CssPropertyType|
                 -> LengthPercentage {
                    azul_css::compact_cache::decode_px_slot(raw)
                        .map_or_else(|| gap_from_cascade(longhand), LengthPercentage::length)
                };
                Size {
                    width: decode(col, CssPropertyType::ColumnGap),
                    height: decode(row, CssPropertyType::RowGap),
                }
            },
        );

        // Skip grid properties when not in a grid context.
        // Grid container props: only if this node has display:grid.
        // Grid item props: only if parent has display:grid.
        let (self_is_grid, parent_is_grid) =
            cache.compact_cache.as_ref().map_or((false, false), |cc| {
                #[allow(clippy::wildcard_imports)]
                // widget/render module pulls in the css property/value types it builds with
                use azul_css::compact_cache::*;
                let self_t1 = cc.tier1_enums[id.index()];
                let self_display = ((self_t1 >> DISPLAY_SHIFT) & DISPLAY_MASK) as u8;
                let grid_val = layout_display_to_u8(LayoutDisplay::Grid);
                let self_grid = self_display == grid_val;

                let parent_idx = styled_dom.node_hierarchy.as_ref()[id.index()]
                    .parent_id()
                    .map_or(0, |p| p.index());
                let parent_t1 = cc.tier1_enums[parent_idx];
                let parent_display = ((parent_t1 >> DISPLAY_SHIFT) & DISPLAY_MASK) as u8;
                let parent_grid = parent_display == grid_val;
                (self_grid, parent_grid)
            });

        if self_is_grid {
            taffy_style.grid_template_rows = cache
                .get_property(
                    node_data,
                    &id,
                    node_state,
                    &CssPropertyType::GridTemplateRows,
                )
                .and_then(|p| {
                    if let CssProperty::GridTemplateRows(v) = p {
                        Some(v.clone())
                    } else {
                        None
                    }
                })
                .map_or_default(grid_template_rows_to_taffy);

            // Grid template columns - convert GridTemplate to Vec<GridTemplateComponent>
            taffy_style.grid_template_columns = cache
                .get_property(
                    node_data,
                    &id,
                    node_state,
                    &CssPropertyType::GridTemplateColumns,
                )
                .and_then(|p| {
                    if let CssProperty::GridTemplateColumns(v) = p {
                        Some(v.clone())
                    } else {
                        None
                    }
                })
                .map_or_default(grid_template_columns_to_taffy);

            // Grid template areas - convert GridTemplateAreas to
            // Vec<taffy::GridTemplateArea<String>>
            taffy_style.grid_template_areas = cache
                .get_property(
                    node_data,
                    &id,
                    node_state,
                    &CssPropertyType::GridTemplateAreas,
                )
                .and_then(|p| {
                    if let CssProperty::GridTemplateAreas(v) = p {
                        v.get_property().cloned()
                    } else {
                        None
                    }
                })
                .map_or_default(|areas| {
                    areas
                        .areas
                        .as_ref()
                        .iter()
                        .map(|a| taffy::GridTemplateArea {
                            name: a.name.as_str().to_string(),
                            row_start: a.row_start,
                            row_end: a.row_end,
                            column_start: a.column_start,
                            column_end: a.column_end,
                        })
                        .collect::<Vec<_>>()
                });

            taffy_style.grid_auto_rows = cache
                .get_property(node_data, &id, node_state, &CssPropertyType::GridAutoRows)
                .and_then(|p| {
                    if let CssProperty::GridAutoRows(v) = p {
                        Some(v.clone())
                    } else {
                        None
                    }
                })
                .map_or_default(grid_auto_rows_to_taffy);

            taffy_style.grid_auto_columns = cache
                .get_property(
                    node_data,
                    &id,
                    node_state,
                    &CssPropertyType::GridAutoColumns,
                )
                .and_then(|p| {
                    if let CssProperty::GridAutoColumns(v) = p {
                        Some(v.clone())
                    } else {
                        None
                    }
                })
                .map_or_default(grid_auto_columns_to_taffy);

            taffy_style.grid_auto_flow = cache.compact_cache.as_ref().map_or_else(
                || {
                    cache
                        .get_property(node_data, &id, node_state, &CssPropertyType::GridAutoFlow)
                        .and_then(|p| {
                            if let CssProperty::GridAutoFlow(v) = p {
                                Some(*v)
                            } else {
                                None
                            }
                        })
                        .map_or_default(grid_auto_flow_to_taffy)
                },
                |cc| {
                    #[allow(clippy::wildcard_imports)]
                    // widget/render module pulls in the css property/value types it builds
                    // with
                    use azul_css::compact_cache::*;
                    let bits = ((cc.tier1_enums[id.index()] >> GRID_AUTO_FLOW_SHIFT)
                        & GRID_AUTO_FLOW_MASK) as u8;
                    let val = layout_grid_auto_flow_from_u8(bits);
                    grid_auto_flow_to_taffy(CssPropertyValue::Exact(val))
                },
            );
        } // end if self_is_grid

        if parent_is_grid {
            // Grid item placement. The compact cold cache holds Auto/Line/Span as
            // an i16; NAMED lines and areas (`grid-area: header`) cannot be
            // encoded there and are stored as I16_SENTINEL — for those the REAL
            // property must be consulted, per axis. Decoding the sentinel as
            // Auto silently discarded every named placement, which auto-flowed
            // all grid-template-areas layouts (grid-template-areas-001).
            let slow_grid_column = || {
                cache
                    .get_property(node_data, &id, node_state, &CssPropertyType::GridColumn)
                    .and_then(|p| {
                        if let CssProperty::GridColumn(v) = p {
                            v.get_property().cloned()
                        } else {
                            None
                        }
                    })
            };
            let slow_grid_row = || {
                cache
                    .get_property(node_data, &id, node_state, &CssPropertyType::GridRow)
                    .and_then(|p| {
                        if let CssProperty::GridRow(v) = p {
                            v.get_property().cloned()
                        } else {
                            None
                        }
                    })
            };
            if let Some(cc) = cache.compact_cache.as_ref() {
                use azul_css::compact_cache::{I16_AUTO, I16_SENTINEL};
                let cold = &cc.tier2_cold[id.index()];
                let (cs, ce) = (cold.grid_col_start, cold.grid_col_end);
                if cs == I16_SENTINEL || ce == I16_SENTINEL {
                    if let Some(grid_col) = slow_grid_column() {
                        taffy_style.grid_column = grid_placement_to_taffy(&grid_col);
                    }
                } else if cs != I16_AUTO || ce != I16_AUTO {
                    taffy_style.grid_column = Line {
                        start: decode_compact_grid_line(cs),
                        end: decode_compact_grid_line(ce),
                    };
                }
                let (rs, re) = (cold.grid_row_start, cold.grid_row_end);
                if rs == I16_SENTINEL || re == I16_SENTINEL {
                    if let Some(grid_row) = slow_grid_row() {
                        taffy_style.grid_row = grid_placement_to_taffy(&grid_row);
                    }
                } else if rs != I16_AUTO || re != I16_AUTO {
                    taffy_style.grid_row = Line {
                        start: decode_compact_grid_line(rs),
                        end: decode_compact_grid_line(re),
                    };
                }
            } else {
                if let Some(grid_col) = slow_grid_column() {
                    taffy_style.grid_column = grid_placement_to_taffy(&grid_col);
                }
                if let Some(grid_row) = slow_grid_row() {
                    taffy_style.grid_row = grid_placement_to_taffy(&grid_row);
                }
            }
        } // end if parent_is_grid

        // Flexbox
        taffy_style.flex_direction = match get_flex_direction(styled_dom, id, node_state) {
            MultiValue::Exact(v) => layout_flex_direction_to_taffy(CssPropertyValue::Exact(v)),
            _ => FlexDirection::Row,
        };
        // COMPACT FAST PATH: flex_wrap is Tier 1 enum
        taffy_style.flex_wrap = {
            let compact = if node_state.is_normal() {
                cache.compact_cache.as_ref().map(|cc| {
                    layout_flex_wrap_to_taffy(CssPropertyValue::Exact(cc.get_flex_wrap(id.index())))
                })
            } else {
                None
            };
            compact.unwrap_or_else(|| {
                cache
                    .get_property(node_data, &id, node_state, &CssPropertyType::FlexWrap)
                    .and_then(|p| {
                        if let CssProperty::FlexWrap(v) = p {
                            Some(*v)
                        } else {
                            None
                        }
                    })
                    .map_or(FlexWrap::NoWrap, layout_flex_wrap_to_taffy)
            })
        };
        taffy_style.align_items = match get_align_items(styled_dom, id, node_state) {
            MultiValue::Exact(v) => Some(layout_align_items_to_taffy(CssPropertyValue::Exact(v))),
            _ => None,
        };
        // CSS spec: default align-items is "normal" which acts like "stretch"
        // for non-replaced grid/flex items. Taffy handles this internally when
        // align_items is None, so we should NOT force a default here.
        taffy_style.justify_items = cache.compact_cache.as_ref().map_or_else(
            || {
                cache
                    .get_property(node_data, &id, node_state, &CssPropertyType::JustifyItems)
                    .and_then(|p| {
                        if let CssProperty::JustifyItems(v) = p {
                            Some(*v)
                        } else {
                            None
                        }
                    })
                    .map(layout_justify_items_to_taffy)
            },
            |cc| {
                #[allow(clippy::wildcard_imports)]
                // widget/render module pulls in the css property/value types it builds with
                use azul_css::compact_cache::*;
                use azul_css::props::layout::grid::LayoutJustifyItems;
                let bits = ((cc.tier1_enums[id.index()] >> JUSTIFY_ITEMS_SHIFT)
                    & JUSTIFY_ITEMS_MASK) as u8;
                let val = layout_justify_items_from_u8(bits);
                Some(match val {
                    LayoutJustifyItems::Start => AlignItems::Start,
                    LayoutJustifyItems::End => AlignItems::End,
                    LayoutJustifyItems::Center => AlignItems::Center,
                    LayoutJustifyItems::Stretch => AlignItems::Stretch,
                })
            },
        );
        // COMPACT FAST PATH: justify-content is in tier1 bits 21-23.
        taffy_style.justify_content = cache.compact_cache.as_ref().map_or_else(
            || {
                cache
                    .get_property(node_data, &id, node_state, &CssPropertyType::JustifyContent)
                    .and_then(|p| {
                        if let CssProperty::JustifyContent(v) = p {
                            Some(v)
                        } else {
                            None
                        }
                    })
                    .map(|v| layout_justify_content_to_taffy(*v))
            },
            |cc| {
                #[allow(clippy::wildcard_imports)]
                // widget/render module pulls in the css property/value types it builds with
                use azul_css::compact_cache::*;
                use azul_css::props::layout::LayoutJustifyContent;
                let bits =
                    ((cc.tier1_enums[id.index()] >> JUSTIFY_CONTENT_SHIFT) & JUSTIFY_MASK) as u8;
                Some(match layout_justify_content_from_u8(bits) {
                    LayoutJustifyContent::FlexStart => JustifyContent::FlexStart,
                    LayoutJustifyContent::FlexEnd => JustifyContent::FlexEnd,
                    LayoutJustifyContent::Start => JustifyContent::Start,
                    LayoutJustifyContent::End => JustifyContent::End,
                    LayoutJustifyContent::Center => JustifyContent::Center,
                    LayoutJustifyContent::SpaceBetween => JustifyContent::SpaceBetween,
                    LayoutJustifyContent::SpaceAround => JustifyContent::SpaceAround,
                    LayoutJustifyContent::SpaceEvenly => JustifyContent::SpaceEvenly,
                })
            },
        );
        // CSS spec: default justify-content is "normal". Taffy handles
        // this internally when justify_content is None.
        // COMPACT FAST PATH: flex_grow stored as u16 × 100
        taffy_style.flex_grow = {
            let compact = if node_state.is_normal() {
                cache
                    .compact_cache
                    .as_ref()
                    .and_then(|cc| cc.get_flex_grow(id.index()))
            } else {
                None
            };
            compact.unwrap_or_else(|| {
                cache
                    .get_property(node_data, &id, node_state, &CssPropertyType::FlexGrow)
                    .and_then(|p| {
                        if let CssProperty::FlexGrow(v) = p {
                            // (as the slot gives it at rest: hundredths)
                            Some(azul_css::compact_cache::flex_as_its_slot_reads_it(
                                v.get_property_or_default().unwrap_or_default().inner.get(),
                            ))
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0.0)
            })
        };

        // COMPACT FAST PATH: flex_shrink stored as u16 × 100
        taffy_style.flex_shrink = {
            let compact = if node_state.is_normal() {
                cache
                    .compact_cache
                    .as_ref()
                    .and_then(|cc| cc.get_flex_shrink(id.index()))
            } else {
                None
            };
            compact.unwrap_or_else(|| {
                cache
                    .get_property(node_data, &id, node_state, &CssPropertyType::FlexShrink)
                    .and_then(|p| {
                        if let CssProperty::FlexShrink(v) = p {
                            Some(azul_css::compact_cache::flex_as_its_slot_reads_it(
                                v.get_property_or_default().unwrap_or_default().inner.get(),
                            ))
                        } else {
                            None
                        }
                    })
                    .unwrap_or(1.0)
            })
        };
        // COMPACT FAST PATH: flex_basis stored as u32 with PixelValue encoding
        taffy_style.flex_basis = {
            let compact = if node_state.is_normal() {
                cache.compact_cache.as_ref().and_then(|cc| {
                    let raw = cc.get_flex_basis_raw(id.index());
                    match raw {
                        azul_css::compact_cache::U32_AUTO
                        | azul_css::compact_cache::U32_NONE
                        | azul_css::compact_cache::U32_INITIAL => Some(Dimension::auto()),
                        azul_css::compact_cache::U32_SENTINEL
                        | azul_css::compact_cache::U32_INHERIT => None,
                        _ => {
                            if let Some(pv) = azul_css::compact_cache::decode_pixel_value_u32(raw) {
                                let basis = pixel_value_to_pixels_fallback(&pv)
                                    .map(Dimension::length)
                                    .or_else(|| {
                                        percent_factor(&pv).map(Dimension::percent)
                                    })
                                    .unwrap_or_else(Dimension::auto);
                                definite_basis_takes_the_width(styled_dom, id, basis, &mut taffy_style);
                                Some(basis)
                            } else {
                                Some(Dimension::auto())
                            }
                        }
                    }
                })
            } else {
                None
            };
            compact.unwrap_or_else(|| {
                flex_basis_slow_path(styled_dom, cache, node_data, &id, node_state, &mut taffy_style)
            })
        };
        taffy_style.align_self = cache.compact_cache.as_ref().map_or_else(
            || {
                cache
                    .get_property(node_data, &id, node_state, &CssPropertyType::AlignSelf)
                    .and_then(|p| {
                        if let CssProperty::AlignSelf(v) = p {
                            layout_align_self_to_taffy(*v)
                        } else {
                            None
                        }
                    })
            },
            |cc| {
                #[allow(clippy::wildcard_imports)]
                // widget/render module pulls in the css property/value types it builds with
                use azul_css::compact_cache::*;
                let bits =
                    ((cc.tier1_enums[id.index()] >> ALIGN_SELF_SHIFT) & ALIGN_SELF_MASK) as u8;
                let val = layout_align_self_from_u8(bits);
                match val {
                    LayoutAlignSelf::Auto => None,
                    LayoutAlignSelf::Start => Some(AlignSelf::FlexStart),
                    LayoutAlignSelf::End => Some(AlignSelf::FlexEnd),
                    LayoutAlignSelf::Center => Some(AlignSelf::Center),
                    LayoutAlignSelf::Baseline => Some(AlignSelf::Baseline),
                    LayoutAlignSelf::Stretch => Some(AlignSelf::Stretch),
                }
            },
        );
        taffy_style.justify_self = cache.compact_cache.as_ref().map_or_else(
            || {
                cache
                    .get_property(node_data, &id, node_state, &CssPropertyType::JustifySelf)
                    .and_then(|p| {
                        if let CssProperty::JustifySelf(v) = p {
                            use azul_css::props::layout::grid::LayoutJustifySelf;
                            match v.get_property_or_default().unwrap_or_default() {
                                LayoutJustifySelf::Auto => None,
                                LayoutJustifySelf::Start => Some(AlignSelf::Start),
                                LayoutJustifySelf::End => Some(AlignSelf::End),
                                LayoutJustifySelf::Center => Some(AlignSelf::Center),
                                LayoutJustifySelf::Stretch => Some(AlignSelf::Stretch),
                            }
                        } else {
                            None
                        }
                    })
            },
            |cc| {
                #[allow(clippy::wildcard_imports)]
                // widget/render module pulls in the css property/value types it builds with
                use azul_css::compact_cache::*;
                use azul_css::props::layout::grid::LayoutJustifySelf;
                let bits =
                    ((cc.tier1_enums[id.index()] >> JUSTIFY_SELF_SHIFT) & JUSTIFY_SELF_MASK) as u8;
                let val = layout_justify_self_from_u8(bits);
                match val {
                    LayoutJustifySelf::Auto => None,
                    LayoutJustifySelf::Start => Some(AlignSelf::Start),
                    LayoutJustifySelf::End => Some(AlignSelf::End),
                    LayoutJustifySelf::Center => Some(AlignSelf::Center),
                    LayoutJustifySelf::Stretch => Some(AlignSelf::Stretch),
                }
            },
        );
        taffy_style.align_content = match get_align_content(styled_dom, id, node_state) {
            MultiValue::Exact(v) => Some(layout_align_content_to_taffy(CssPropertyValue::Exact(v))),
            _ => None,
        };
        // CSS spec: default align-content is "normal". Taffy handles
        // this internally when align_content is None.

        // `zoom`: the lengths above are the author's; the box and its subtree are laid out at
        // `zoom` times them ([`zoom_taffy_style`]).
        let zoom = get_effective_zoom(styled_dom, id);
        if (zoom - 1.0).abs() > f32::EPSILON {
            zoom_taffy_style(&mut taffy_style, zoom);
        }

        taffy_style
    }

    /// The Taffy style of a layout node: its DOM node's
    /// ([`Self::translate_style_to_taffy_cached`]), and for a box without a
    /// parent that style with the margin zeroed ([`Self::root_style`]).
    ///
    /// Both are kept by DOM node for the whole pass (`TaffyPassMemo`), so no
    /// bridge builds a style of its own. A bridge used to clone each node's
    /// style into a memo per LAYOUT box (a cell per box of the whole tree,
    /// made and dropped with every bridge) to adjust two things in the clone:
    /// the root's margin, and the cross size of a stretched flex item, which
    /// it set to `auto` - only where `should_suppress_cross_intrinsic` had
    /// found it `auto` already. That second adjustment never changed a style
    /// (asserted below), which leaves the root's margin.
    fn get_taffy_style(&self, node_idx: usize) -> &Style {
        let Some(node) = self.tree.get(LayoutNodeId::new(node_idx)) else {
            return &self.default_style;
        };
        let style = self.translate_style_to_taffy_cached(node.dom_node_id);
        debug_assert!(
            self.cross_suppression_changes_nothing(node_idx, style),
            "a stretched item's cross size is suppressed only where it is `auto` already"
        );
        if node.parent.is_none() {
            return self.root_style(node.dom_node_id, style);
        }
        style
    }

    /// Whether setting the cross sizes [`Self::should_suppress_cross_intrinsic`]
    /// names to `auto` would leave `style` as it is: it names a cross size
    /// only where that size is `auto`. What lets [`Self::get_taffy_style`]
    /// hand the DOM node's style out unchanged.
    fn cross_suppression_changes_nothing(&self, node_idx: usize, style: &Style) -> bool {
        let (suppress_width, suppress_height) =
            self.should_suppress_cross_intrinsic(node_idx, style);
        (!suppress_width || style.size.width == Dimension::auto())
            && (!suppress_height || style.size.height == Dimension::auto())
    }

    /// `style` - the style of DOM node `dom_id` - as the box at the root of
    /// the layout tree hands it to taffy: with the margin zeroed, built on
    /// the first ask of the pass (`TaffyPassMemo::root_styles`), lent after.
    ///
    /// CSS 2.1 § 10.3.3: Root element margin handling for Flex/Grid.
    ///
    /// The root element's margin is already resolved and subtracted from
    /// `available_size` by `calculate_used_size_for_node()` (sizing.rs). The
    /// resulting margin-adjusted size is passed to Taffy as `known_dimensions`.
    ///
    /// Taffy's layout algorithm reads margin from the style and subtracts it
    /// from `known_dimensions` internally. If we also pass the margin through
    /// the style, it gets subtracted twice:
    ///   1. `calculate_used_size_for_node`: viewport - margin → `available_size`
    ///   2. Taffy: `known_dimensions` - style.margin → `content_area`
    ///
    /// Zeroing the style margin for root nodes prevents this double-subtraction.
    /// This is NOT a hack — it's the correct integration point between Azul's
    /// BFC-level sizing and Taffy's Flex/Grid algorithm.
    fn root_style<'s>(&'s self, dom_id: Option<NodeId>, style: &'s Style) -> &'s Style {
        // A box without a DOM node has the default style, whose margin is zero.
        self.altered_style(&self.ctx.pass_memo.taffy.root_styles, dom_id, style, |zeroed| {
            zeroed.margin = Rect::zero();
        })
    }

    /// `style` - the style of the clipped flex item `dom_id` - as its row counts it when it is asked how wide its content
    /// is: not clipped, and free to give way to nothing as the clipped item is.
    ///
    /// taffy answers for an item that clips (`overflow: hidden | auto | scroll`) with its flex basis, so a label with
    /// `flex: 1 1 0px; overflow: hidden; text-overflow: ellipsis` counted nothing in a row that is as wide as its
    /// content, and stood in it as an ellipsis alone. What a box does with content that does not fit says nothing about
    /// how wide the content is (CSS Sizing 3 5.1, Flexbox 9.9.1).
    fn counted_style<'s>(&'s self, dom_id: Option<NodeId>, style: &'s Style) -> &'s Style {
        self.altered_style(&self.ctx.pass_memo.taffy.counted_styles, dom_id, style, |counted| {
            counted.overflow = taffy::Point { x: taffy::Overflow::Visible, y: taffy::Overflow::Visible };
            if counted.min_size.width == Dimension::auto() {
                counted.min_size.width = Dimension::length(0.0);
            }
        })
    }

    /// `style` of DOM node `dom_id` changed by `alter`, built on the first ask of the pass and lent from `cells` after;
    /// `style` itself for a box without a DOM node.
    fn altered_style<'s>(
        &'s self,
        cells: &'s std::cell::OnceCell<Vec<std::cell::OnceCell<Box<Style>>>>,
        dom_id: Option<NodeId>,
        style: &'s Style,
        alter: impl FnOnce(&mut Style),
    ) -> &'s Style {
        let Some(id) = dom_id else {
            return style;
        };
        let dom_nodes = self.ctx.pass_memo.taffy.dom_styles.len();
        let cells = cells.get_or_init(|| {
            #[cfg(test)]
            STYLE_CELLS_MADE.with(|n| n.set(n.get() + dom_nodes));
            core::iter::repeat_with(std::cell::OnceCell::new)
                .take(dom_nodes)
                .collect()
        });
        match cells.get(id.index()) {
            Some(cell) => cell.get_or_init(|| {
                let mut altered = style.clone();
                alter(&mut altered);
                Box::new(altered)
            }),
            // A node the styled DOM does not have: `style` is the default.
            None => style,
        }
    }

    /// The room the horizontal scrollbar of the box `node_idx` takes under its content
    /// (`cache::horizontal_bar_at_the_foot`), in px.
    fn bar_under_the_content(&self, node_idx: usize, content_width: f32, room: f32) -> f32 {
        let Some(dom_id) = self.tree.get(LayoutNodeId::new(node_idx)).and_then(|n| n.dom_node_id) else {
            return 0.0;
        };
        crate::solver3::cache::horizontal_bar_at_the_foot(
            self.ctx,
            dom_id,
            &self.state_of(dom_id),
            content_width,
            room,
        )
    }

    /// The state (hover, focus, ...) the style of `dom_id` is read in.
    fn state_of(&self, dom_id: NodeId) -> azul_core::styled_dom::StyledNodeState {
        self.ctx
            .styled_dom
            .styled_nodes
            .as_container()
            .get(dom_id)
            .map_or_default(|s| s.styled_node_state)
    }

    /// The node's explicit PIXEL `min-height` / `max-height` in BORDER-BOX terms
    /// (`None` for auto / percent / calc — those stay taffy's business). Read
    /// from the memoised taffy style, so it is exactly what taffy was told.
    fn own_px_height_bounds(
        &self,
        node_idx: usize,
        padding_border_height: f32,
    ) -> (Option<f32>, Option<f32>) {
        let dom_id = self
            .tree
            .get(LayoutNodeId::new(node_idx))
            .and_then(|n| n.dom_node_id);
        let style = self.translate_style_to_taffy_cached(dom_id);
        // `min-height` on a content-box node bounds the CONTENT box.
        let extra = if style.box_sizing == BoxSizing::ContentBox {
            padding_border_height
        } else {
            0.0
        };
        let px = |d: Dimension| -> Option<f32> {
            let raw = d.into_raw();
            (raw.tag() == CompactLength::LENGTH_TAG && raw.value().is_finite())
                .then(|| raw.value() + extra)
        };
        (px(style.min_size.height), px(style.max_size.height))
    }

    /// Whether the min-content `calculate_intrinsic_sizes` stored for `node_idx` is the box's own `width` and not its content's: that is
    /// the css-sizing contribution of a box with a definite preferred size, which it stores for a length that needs no containing block
    /// (`px`, `em`, ... not `%` or a viewport unit) and not for a table cell. Read from the CSS, not from the taffy style: a flex item
    /// with a `flex-basis` has the `width` of that style cleared (`definite_basis_takes_the_width`), and its stored min-content is
    /// still its width.
    fn stored_min_content_is_the_own_width(&self, node_idx: usize) -> bool {
        use azul_css::props::layout::dimensions::LayoutWidth;
        let Some(node) = self.tree.get(LayoutNodeId::new(node_idx)) else {
            return false;
        };
        if node.formatting_context == FormattingContext::TableCell {
            return false;
        }
        let Some(dom_id) = node.dom_node_id else {
            return false;
        };
        let state = &self.ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
        match get_css_width(self.ctx.styled_dom, dom_id, state) {
            MultiValue::Exact(LayoutWidth::Px(px)) => !matches!(
                px.metric,
                SizeMetric::Percent
                    | SizeMetric::Vw
                    | SizeMetric::Vh
                    | SizeMetric::Vmin
                    | SizeMetric::Vmax
            ),
            _ => false,
        }
    }

    /// The BORDER-BOX width the node's own style fixes: its `width` - a
    /// length, or a percentage of a known `parent_width` - clamped by its
    /// `min-width` / `max-width` of the same kinds, content-box sizing adding
    /// `padding_border_width`. `None` for `auto` and every width that depends
    /// on the content (min-/max-/fit-content, calc) or on an unknown parent.
    ///
    /// taffy's own leaf algorithm resolves exactly this into the known width
    /// before it measures anything; the bridge's non-flex path must too, or a
    /// min-content query lays a `width: 140px` box's text out at its longest
    /// word while answering "140 wide" - and taffy serves that entry for the
    /// box's real 140 px query
    /// (`tests/flex_items_keep_the_size_their_container_gave_them.rs`, B).
    fn own_definite_width(
        &self,
        node_idx: usize,
        parent_width: Option<f32>,
        padding_border_width: f32,
    ) -> Option<f32> {
        let style = self.get_taffy_style(node_idx);
        let resolve = |d: Dimension| -> Option<f32> {
            let raw = d.into_raw();
            let value = raw.value();
            let resolved = if raw.tag() == CompactLength::LENGTH_TAG {
                Some(value)
            } else if raw.tag() == CompactLength::PERCENT_TAG {
                parent_width.map(|w| w * value)
            } else {
                None
            };
            resolved.filter(|v| v.is_finite())
        };
        let extra = if style.box_sizing == BoxSizing::ContentBox {
            padding_border_width
        } else {
            0.0
        };
        let mut width = resolve(style.size.width)? + extra;
        if let Some(max) = resolve(style.max_size.width) {
            width = width.min(max + extra);
        }
        if let Some(min) = resolve(style.min_size.width) {
            width = width.max(min + extra);
        }
        Some(width.max(padding_border_width))
    }

    /// Determines if cross-axis intrinsic size should be suppressed for stretching.
    ///
    /// Per CSS Flexbox spec, align-items: stretch makes items fill the cross-axis
    /// ONLY if the item's cross-size is 'auto' AND the item has no intrinsic cross-size.
    ///
    /// Returns (`suppress_width`, `suppress_height`) booleans.
    #[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input
                                      // variant (or cross-type bindings that can't merge)
    fn should_suppress_cross_intrinsic(&self, node_idx: usize, style: &Style) -> (bool, bool) {
        let Some(node) = self.tree.get(LayoutNodeId::new(node_idx)) else {
            return (false, false);
        };

        // Check if parent is a flex or grid container
        let Some(parent_fc) = self
            .tree
            .warm(LayoutNodeId::new(node_idx))
            .and_then(|w| w.parent_formatting_context)
        else {
            return (false, false);
        };

        match parent_fc {
            FormattingContext::Flex => {
                // Get parent node to check its flex-direction and align-items
                let Some(parent_idx) = node.parent else {
                    return (false, false);
                };
                let parent_dom_id = self
                    .tree
                    .get(LayoutNodeId::new(parent_idx))
                    .and_then(|n| n.dom_node_id);
                let parent_style = self.translate_style_to_taffy_cached(parent_dom_id);

                // Determine if flex container is row or column
                let is_row = matches!(
                    parent_style.flex_direction,
                    FlexDirection::Row | FlexDirection::RowReverse
                );

                // Get effective align value for this item
                // align-self overrides parent's align-items
                let align = style
                    .align_self
                    .or(parent_style.align_items)
                    .unwrap_or(AlignSelf::Stretch);

                let should_stretch = matches!(align, AlignSelf::Stretch);

                if !should_stretch {
                    return (false, false);
                }

                // Check if cross-axis size is auto
                // For row flex: cross-axis is height
                // For column flex: cross-axis is width
                let cross_size_is_auto = if is_row {
                    style.size.height == Dimension::auto()
                } else {
                    style.size.width == Dimension::auto()
                };

                if !cross_size_is_auto {
                    return (false, false);
                }

                // All conditions met: suppress intrinsic cross-size
                if is_row {
                    (false, true) // Suppress height for row flex
                } else {
                    (true, false) // Suppress width for column flex
                }
            }
            FormattingContext::Grid => {
                // TODO: Implement grid stretch detection
                // Grid is more complex because:
                // 1. Default align-items is 'start', not 'stretch'
                // 2. Items can stretch in both axes simultaneously
                // 3. Need to check grid-auto-flow and track sizing
                (false, false)
            }
            _ => (false, false),
        }
    }

    /// Helper to get children that participate in layout (i.e., not `display: none`).
    fn get_layout_children(&self, node_idx: usize) -> Vec<usize> {
        #[cfg(test)]
        CHILD_LISTS_BUILT.with(|n| n.set(n.get() + 1));
        // No children for a node the tree does not have.
        if self.tree.get(LayoutNodeId::new(node_idx)).is_none() {
            return Vec::new();
        }
        self.tree
            .children(node_idx)
            .iter()
            .copied()
            .filter(|&child_idx| self.is_layout_child(child_idx))
            .collect()
    }

    /// Whether the layout box `child_idx` is laid out by taffy as a child of
    /// its parent: every box but one of a `display: none` node.
    // (CHILD_LISTS_BUILT, below the impl, counts `get_layout_children`.)
    fn is_layout_child(&self, child_idx: usize) -> bool {
        use crate::solver3::getters::{get_display_property, MultiValue};
        let Some(child_node) = self.tree.get(LayoutNodeId::new(child_idx)) else {
            return false;
        };
        let Some(child_dom_id) = child_node.dom_node_id else {
            return true;
        };

        // Check if child has display: none
        let display = get_display_property(self.ctx.styled_dom, Some(child_dom_id));
        let is_display_none = matches!(display, MultiValue::Exact(LayoutDisplay::None));

        !is_display_none
    }
}

/// How many child lists [`TaffyBridge::get_layout_children`] built on this
/// thread (`audit_tests::a3_solver`: one per run of a container, not one per
/// child asked for).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static CHILD_LISTS_BUILT: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Main entry point for laying out a Flexbox or Grid container using Taffy.
///
/// This function now accepts a `text_cache` parameter so that IFC layout can be
/// performed inline during Taffy's measure callbacks, rather than as a post-processing step.
/// # Panics
///
/// Panics if `node_idx` is not present in the layout tree.
pub fn layout_taffy_subtree<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    text_cache: &mut crate::font_traits::TextLayoutCache,
    node_idx: usize,
    inputs: LayoutInput,
) -> LayoutOutput {
    let children: Vec<usize> = tree.children(node_idx).to_vec();

    // DEBUG: Log Taffy inputs
    if ctx.debug_messages.is_some() {
        ctx.debug_info_inner(format!(
            "[TAFFY INPUT] node_idx={} known_dims=({:?}, {:?}) available=({:?}, {:?}) \
             parent_size=({:?}, {:?}) children={:?}",
            node_idx,
            inputs.known_dimensions.width,
            inputs.known_dimensions.height,
            inputs.available_space.width,
            inputs.available_space.height,
            inputs.parent_size.width,
            inputs.parent_size.height,
            children
        ));
    }

    // NOTE (2026-08-08): the unconditional "clear every child's taffy_cache
    // to force re-measure" that used to live here (Nov 2025, pre-reconcile)
    // is GONE. Dirty-driven invalidation now happens once per pass in
    // layout_document Step 1.2 over the ancestor closure of
    // `intrinsic_dirty`; everything else is covered by taffy's own
    // (known_dimensions, available_space, run_mode) cache key. The hammer
    // was re-running full min/max-content subtree layouts for every flex
    // child on every pass — 312 of them per steady-state resize on big.md,
    // each re-breaking every IFC line in the subtree — and, worse, each
    // measure STORE evicted the Definite entry in the single-slot IFC cache
    // (`should_replace_with`: width type changed), so the final pass
    // re-flowed the text AGAIN. Measured: root_layout_pass 25.5 ms → see
    // scripts/ for the after numbers.

    // SAFETY: We pass text_cache as a raw pointer because TaffyBridge needs to call
    // layout_ifc from within compute_child_layout, but we already have &mut ctx and &mut tree.
    // The pointer is only valid for the duration of this function call.
    let text_cache_ptr = core::ptr::from_mut::<crate::font_traits::TextLayoutCache>(text_cache);

    let mut bridge = TaffyBridge::new(ctx, tree, text_cache_ptr);
    let fc = bridge.tree.get(LayoutNodeId::new(node_idx)).unwrap().formatting_context;

    let output = match fc {
        // a scroll container takes the gutter its last layout's bar asked for out of its children (the pass that finds a bar
        // asks for another, as a block container's does)
        FormattingContext::Flex | FormattingContext::Grid => {
            bridge.compute_container_inside_its_bars(node_idx.into(), inputs, fc, SideBar::AsLastLaidOut)
        }
        _ => LayoutOutput::HIDDEN,
    };

    // DEBUG: Log Taffy output
    if bridge.ctx.debug_messages.is_some() {
        bridge.ctx.debug_info_inner(format!(
            "[TAFFY OUTPUT] node_idx={} output_size=({:?}, {:?})",
            node_idx, output.size.width, output.size.height
        ));

        // Log child layout results
        for &child_idx in &children {
            if let Some(child) = bridge.tree.get(LayoutNodeId::new(child_idx)) {
                bridge.ctx.debug_info_inner(format!(
                    "[TAFFY CHILD RESULT] child_idx={} used_size={:?} relative_pos={:?}",
                    child_idx,
                    child.used_size,
                    bridge
                        .tree
                        .warm(LayoutNodeId::new(child_idx))
                        .and_then(|w| w.relative_position)
                ));
            }
        }
    }

    output
}

// --- Trait Implementations for the Bridge ---

impl<T: ParsedFontTrait> TraversePartialTree for TaffyBridge<'_, '_, T> {
    type ChildIter<'c>
        = std::vec::IntoIter<taffy::NodeId>
    where
        Self: 'c;

    fn child_ids(&self, node_id: taffy::NodeId) -> Self::ChildIter<'_> {
        let node_idx: usize = node_id.into();
        let children = self.get_layout_children(node_idx);
        children
            .into_iter()
            .map(Into::into)
            .collect::<Vec<taffy::NodeId>>()
            .into_iter()
    }

    // `child_count` and `get_child_id` count and step through the children
    // `get_layout_children` lists, without the list: they built it for every
    // ask, and taffy's final pass asks `get_child_id` for every child of a
    // container twice (2 n + 4 lists of n per container and run).
    fn child_count(&self, node_id: taffy::NodeId) -> usize {
        let node_idx: usize = node_id.into();
        if self.tree.get(LayoutNodeId::new(node_idx)).is_none() {
            return 0;
        }
        self.tree
            .children(node_idx)
            .iter()
            .filter(|&&child_idx| self.is_layout_child(child_idx))
            .count()
    }

    fn get_child_id(&self, node_id: taffy::NodeId, index: usize) -> taffy::NodeId {
        let node_idx: usize = node_id.into();
        let child = if self.tree.get(LayoutNodeId::new(node_idx)).is_some() {
            self.tree
                .children(node_idx)
                .iter()
                .copied()
                .filter(|&child_idx| self.is_layout_child(child_idx))
                .nth(index)
        } else {
            None
        };
        child
            .expect("taffy asks for a child below child_count")
            .into()
    }
}

impl<T: ParsedFontTrait> LayoutPartialTree for TaffyBridge<'_, '_, T> {
    type CoreContainerStyle<'c>
        = &'c Style
    where
        Self: 'c;
    type CustomIdent = String;

    fn get_core_container_style(&self, node_id: taffy::NodeId) -> Self::CoreContainerStyle<'_> {
        let node_idx: usize = node_id.into();
        // Use get_taffy_style instead of translate_style_to_taffy to apply
        // cross-axis intrinsic suppression for stretch alignment
        self.get_taffy_style(node_idx)
    }

    fn set_unrounded_layout(&mut self, node_id: taffy::NodeId, layout: &Layout) {
        let node_idx: usize = node_id.into();
        // A child is placed: a write that stays.
        self.note_unrestored_write();

        // FIX: Retrieve parent border/padding to adjust position.
        // Taffy positions are relative to the parent's Border Box origin.
        // Azul expects positions relative to the parent's Content Box origin.
        // We must subtract the parent's border and padding from the Taffy-returned position.
        let (parent_border_left, parent_border_top, parent_padding_left, parent_padding_top) = {
            if let Some(child) = self.tree.get(LayoutNodeId::new(node_idx)) {
                if let Some(parent_idx) = child.parent {
                    self.tree.get(LayoutNodeId::new(parent_idx)).map_or(
                        (0.0, 0.0, 0.0, 0.0),
                        |parent| {
                            let pbp = parent.box_props.unpack();
                            (
                                pbp.border.left,
                                pbp.border.top,
                                pbp.padding.left,
                                pbp.padding.top,
                            )
                        },
                    )
                } else {
                    (0.0, 0.0, 0.0, 0.0)
                }
            } else {
                (0.0, 0.0, 0.0, 0.0)
            }
        };

        if let Some(node) = self.tree.get_mut(LayoutNodeId::new(node_idx)) {
            let size = translate_taffy_size_back(layout.size);
            let mut pos = translate_taffy_point_back(layout.location);

            // DEBUG: Log Taffy's raw layout result before adjustment
            if self.ctx.debug_messages.is_some() {
                self.ctx.debug_info_inner(format!(
                    "[TAFFY set_unrounded_layout] node_idx={} taffy_size=({:.2}, {:.2}) \
                     taffy_pos=({:.2}, {:.2}) parent_border=({:.2}, {:.2}) parent_padding=({:.2}, \
                     {:.2})",
                    node_idx,
                    layout.size.width,
                    layout.size.height,
                    layout.location.x,
                    layout.location.y,
                    parent_border_left,
                    parent_border_top,
                    parent_padding_left,
                    parent_padding_top
                ));
            }

            // Subtract parent's border and padding offset to convert
            // from border-box-relative to content-box-relative position
            pos.x -= parent_border_left + parent_padding_left;
            pos.y -= parent_border_top + parent_padding_top;

            node.used_size = Some(size);
        }
        if let Some(warm) = self.tree.warm_mut(LayoutNodeId::new(node_idx)) {
            let mut pos = translate_taffy_point_back(layout.location);
            pos.x -= parent_border_left + parent_padding_left;
            pos.y -= parent_border_top + parent_padding_top;
            warm.relative_position = Some(pos);
        }
    }

    fn resolve_calc_value(&self, val: *const (), basis: f32) -> f32 {
        // SAFETY: `val` came from `store_calc_and_make_dimension` which stored
        // a `Box<CalcResolveContext>` in the pass's `TaffyPassMemo::calc_storage`,
        // beside the style that holds the pointer. The Box is alive as long as
        // the `LayoutContext` this bridge borrows, and taffy only clears the low 3 bits.
        let ctx = unsafe { &*val.cast::<CalcResolveContext>() };
        crate::solver3::calc::evaluate_calc(ctx, basis)
    }

    fn compute_child_layout(
        &mut self,
        node_id: taffy::NodeId,
        inputs: LayoutInput,
    ) -> LayoutOutput {
        let node_idx: usize = node_id.into();

        // The block axis has ONE intrinsic size, as in Chrome: a box is as
        // tall as its content laid out at its width, whether the question is
        // asked at min-content or at max-content height. taffy asks a
        // column's items for their min-content height to find how far they
        // may shrink, and a wrapping column answered with every item in a
        // column of its own: a page of cards in a scroller was squeezed to
        // that height instead of scrolling, and every card with it.
        let inputs = if inputs.available_space.height == AvailableSpace::MinContent {
            LayoutInput {
                available_space: Size {
                    width: inputs.available_space.width,
                    height: AvailableSpace::MaxContent,
                },
                ..inputs
            }
        } else {
            inputs
        };

        // An auto-height flex COLUMN is as tall as its content: the sum of its items' hypothetical main sizes (an item's flex
        // base size, raised to its automatic minimum, which is its content), at whatever height the page has left. The height
        // that is left is not a question the block axis answers: it decides no box's own height (only a flex line's wrap, in
        // a column that has a height of its own). taffy's answer for a DEFINITE available main space is the sum of the flex
        // BASES, cheaper and smaller: an item with `flex-basis: 260px` that holds 600 px of content made its column 260
        // (`flex_item_ops_tests`), and with `align-content: stretch` the row around it spread the difference over its lines.
        // So the available height of a column with no height of its own is asked as an unbounded one, as for min-content.
        let inputs = if matches!(inputs.available_space.height, AvailableSpace::Definite(_))
            && inputs.known_dimensions.height.is_none()
            && self.is_flex_column_with_auto_height(node_idx)
        {
            LayoutInput {
                available_space: Size {
                    width: inputs.available_space.width,
                    height: AvailableSpace::MaxContent,
                },
                ..inputs
            }
        } else {
            inputs
        };

        // DEBUG: Log the style being used for this child
        if self.ctx.debug_messages.is_some() {
            let style = self.get_taffy_style(node_idx);
            self.ctx.debug_info_inner(format!(
                "[TAFFY compute_child_layout] node_idx={} flex_grow={} flex_shrink={} \
                 flex_basis={:?} size=({:?}, {:?}) inputs.known_dims=({:?}, {:?})",
                node_idx,
                style.flex_grow,
                style.flex_shrink,
                style.flex_basis,
                style.size.width,
                style.size.height,
                inputs.known_dimensions.width,
                inputs.known_dimensions.height
            ));
        }

        // Get formatting context
        let fc = self
            .tree
            .get(LayoutNodeId::new(node_idx))
            .map_or_default(|s| s.formatting_context);

        // A WIDTH-ONLY measure of a flex ROW (a parent asking for its
        // min-/max-content width, or its width at a known height): taffy runs
        // the whole row algorithm, and every item is laid out to find the
        // height the line would have - which the width does not depend on. The
        // items' height measures are stubbed while the row answers, and the
        // answer is not cached (taffy's cache key ignores the axis). AzContacts'
        // split panes were laid out at widths 0, 49, 79, 190 for these
        // questions, every name in the list with them (2026-10-06).
        //
        // That includes the BASELINE layouts: in a row with `align-items:
        // baseline` taffy lays every baseline item out - `RunMode::PerformLayout`,
        // even inside a measure - to read its first baseline, at the item's
        // target width and the stubbed height 0. Those wrote the item's final
        // layout (its text, its used size, its memo, flagged current) at the
        // measure's width; once the row's own final layout was served from
        // taffy's cache, nothing laid the items out again: AzCtl's facts rows
        // beside the one a poll changed kept a 0 px high label and an ungrown
        // value (tests/a_facts_row_in_a_card_keeps_its_words.rs).
        let item_of_width_only_row = self.width_only_row_around(node_idx).is_some();
        if item_of_width_only_row
            && (inputs.run_mode == RunMode::PerformLayout
                || inputs.axis == taffy::RequestedAxis::Vertical)
        {
            drop(crate::probe::Probe::span("taffy_width_only_row_item"));
            return LayoutOutput::from_outer_size(Size {
                width: inputs.known_dimensions.width.unwrap_or(0.0),
                height: inputs.known_dimensions.height.unwrap_or(0.0),
            });
        }
        // A row or a block that is as wide as its content where some room is left (an item of a column that is not
        // stretched).
        let fitted = self.fitted_width_of_a_row(node_idx, fc, &inputs).or_else(|| self.fitted_width_of_a_block(node_idx, fc, &inputs));
        let inputs = match fitted {
            Some(width) if inputs.run_mode == RunMode::ComputeSize && inputs.axis == taffy::RequestedAxis::Horizontal => {
                return LayoutOutput::from_outer_size(Size { width, height: 0.0 });
            }
            Some(width) => LayoutInput {
                known_dimensions: Size { width: Some(width), height: inputs.known_dimensions.height },
                ..inputs
            },
            None => inputs,
        };
        if inputs.run_mode == RunMode::ComputeSize
            && inputs.axis == taffy::RequestedAxis::Horizontal
            && fc == FormattingContext::Flex
            && inputs.known_dimensions.width.is_none()
            && matches!(
                self.get_taffy_style(node_idx).flex_direction,
                FlexDirection::Row | FlexDirection::RowReverse
            )
        {
            return LayoutOutput::from_outer_size(Size {
                width: self.width_of_a_row(node_idx, inputs),
                height: 0.0,
            });
        }

        // A WIDTH-ONLY measure of a block-level item (taffy's
        // `measure_child_size` for a flex basis or a min-content contribution
        // reads nothing but the width): answered from the intrinsic widths the
        // sizing pass computed, which is what the full layout below returns
        // for it anyway. That layout - the whole subtree, every paragraph
        // shaped and broken at the probe's width - only produced a height
        // nobody read: AzContacts' list was laid out at every probe of its
        // split pane, 47 visits per paragraph (2026-10-06). NOT stored in
        // taffy's cache: its key ignores the axis, and a both-axes query must
        // not be served a width-only answer.
        if inputs.run_mode == RunMode::ComputeSize
            && inputs.axis == taffy::RequestedAxis::Horizontal
            && !matches!(fc, FormattingContext::Flex | FormattingContext::Grid)
        {
            if let Some(width) = self.width_only_answer(node_idx, &inputs) {
                drop(crate::probe::Probe::span("taffy_width_only_answer"));
                return LayoutOutput::from_outer_size(Size { width, height: 0.0 });
            }
        }

        // A WIDTH-ONLY measure of a flex COLUMN (a row returned above) whose
        // width does not follow the height it is given
        // (`cache::answers_its_width_alike_at_every_given_height`): kept like
        // a row's (`TaffyWidthOnlyAnswers`) and found again at any height. A
        // ribbon group's flex basis is asked with the height the ribbon
        // stretches it to as a known height, a new one on every frame of the
        // ribbon opening: taffy's cache, keyed by it, missed each time and the
        // column ran its algorithm over its items again.
        let free_column_width_query = inputs.run_mode == RunMode::ComputeSize
            && inputs.axis == taffy::RequestedAxis::Horizontal
            && fc == FormattingContext::Flex
            && inputs.known_dimensions.width.is_none()
            && self.answers_its_width_alike_at_every_given_height(node_idx);
        if free_column_width_query {
            if let Some(width) = self.width_only_answer_kept(node_idx, &inputs) {
                drop(crate::probe::Probe::span("taffy_width_only_column_hit"));
                return LayoutOutput::from_outer_size(Size { width, height: 0.0 });
            }
        }

        // PURE CONTENT MEASURE cache (min-/max-content, no known dimensions).
        // These answers are viewport-independent, but taffy's own cache
        // cannot keep them alive: the flex algorithm's candidate-width
        // probes share their slot class and evict them within every pass.
        // Serve them from the warm node instead — invalidated with
        // `taffy_cache` by the intrinsic-dirty ancestor closure. Gated off
        // for documents that use viewport units (vw/vh in font sizes make
        // "content size" viewport-dependent), mirroring the collect gate.
        let pure_measure_slot = if inputs.run_mode == RunMode::ComputeSize
            && inputs.known_dimensions.width.is_none()
            && inputs.known_dimensions.height.is_none()
            && !self
                .ctx
                .styled_dom
                .css_property_cache
                .ptr
                .compact_cache
                .as_ref()
                .is_none_or(|cc| cc.uses_viewport_units)
        {
            match inputs.available_space.width {
                AvailableSpace::MinContent => Some(0usize),
                AvailableSpace::MaxContent => Some(1usize),
                AvailableSpace::Definite(_) => None,
            }
        } else {
            None
        };
        if let Some(slot) = pure_measure_slot {
            if let Some(warm) = self.tree.warm(LayoutNodeId::new(node_idx)) {
                let cached = match slot {
                    0 => warm.measured_content_sizes.0,
                    _ => warm.measured_content_sizes.1,
                };
                if let Some(out) = cached {
                    drop(crate::probe::Probe::span("taffy_pure_measure_hit"));
                    return out;
                }
            }
            drop(crate::probe::Probe::span("taffy_pure_measure_miss"));
        }

        // A WIDTH-ONLY measure of a flex COLUMN (a flex row's basis for it, a
        // min-/max-content contribution) stays out of taffy's cache. taffy
        // lays a column's items out at the column's content width BEFORE it
        // caps the column by its max-width, so the height of this answer
        // belongs to a width the column never has. Cached as (capped width,
        // that height), it would answer the next question - the height at
        // the capped width - because taffy's cache matches a known width
        // against a stored result's width: a modal's panel would stay a
        // wrapped line short, its button row hanging out of it. Its width is
        // right, and the pure-measure cache above keys by the width question
        // only.
        //
        // Only a column its own min-/max-width can clamp: every other column
        // is laid out at the width it ends up with, so its answer is safe to
        // cache. Measuring every column uncached laid out every card of a
        // settings page again on each frame of an animation beside them.
        let width_only_column = inputs.run_mode == RunMode::ComputeSize
            && inputs.axis == taffy::RequestedAxis::Horizontal
            && fc == FormattingContext::Flex
            && inputs.known_dimensions.width.is_none()
            && width_can_be_clamped(self.get_taffy_style(node_idx));
        let mut result = if width_only_column {
            drop(crate::probe::Probe::span("taffy_width_only_column"));
            // What `compute_cached_layout` would mark: the measure rewrote
            // the subtree, its last final layout no longer describes it -
            // unless every answer of its items was found or taken back
            // (`MeasureJournal`).
            let was_current = self.final_layout_current(node_idx);
            let writes_before = self.unrestored_writes();
            self.set_final_layout_current(node_idx, false);
            let output = compute_flexbox_layout(self, node_id, inputs);
            if was_current && self.measure_journal_on() && self.unrestored_writes() == writes_before
            {
                self.set_final_layout_current(node_idx, true);
            }
            output
        } else {
            compute_cached_layout(self, node_id, inputs, |tree, node_id, inputs| {
            let node_idx: usize = node_id.into();
            let fc = tree
                .tree
                .get(LayoutNodeId::new(node_idx))
                .map_or_default(|s| s.formatting_context);

            // Whatever this computes - a measure or the final layout - it
            // rewrites the subtree's state (children's used sizes and
            // offsets, inline layout, scrollbars) for THESE inputs, so the
            // memoised final layout no longer describes it until a final
            // computation has run again (`NodeCache::final_layout_current`).
            //
            // A MEASURE need not leave that behind (A3-solver-17c). Of a block
            // or inline box it is journaled: the subtree is copied before and
            // put back after (`MeasureJournal`), flag included. Of a flex or
            // grid container it writes nothing itself - its items' answers do
            // - so the container holds what it held when none of them left a
            // write (`TaffyPassMemo::unrestored_writes`).
            let is_measure = inputs.run_mode == RunMode::ComputeSize;
            let container = matches!(fc, FormattingContext::Flex | FormattingContext::Grid);
            let journal = if is_measure && !container {
                tree.begin_measure_journal(node_idx)
            } else {
                None
            };
            let was_current = tree.final_layout_current(node_idx);
            let writes_before = tree.unrestored_writes();
            tree.set_final_layout_current(node_idx, false);
            let output = match fc {
                FormattingContext::Flex | FormattingContext::Grid => {
                    tree.compute_container_inside_its_bars(node_id, inputs, fc, SideBar::Found)
                }
                // For Block, Inline, Table, InlineBlock - delegate to layout_formatting_context
                // This ensures proper recursive layout of all formatting contexts
                _ => tree.compute_non_flex_layout_inside_its_gutter(node_idx, inputs),
            };
            if !is_measure {
                // A final layout: its writes are the subtree's state.
                tree.note_unrestored_write();
                #[cfg(test)]
                FINAL_LAYOUTS_COMPUTED.with(|n| n.set(n.get() + 1));
                if inputs.run_mode == RunMode::PerformLayout {
                    tree.set_final_layout_current(node_idx, true);
                }
            } else if let Some(journal) = journal {
                // Put back, with the flag the node had: current.
                tree.end_measure_journal(journal);
            } else if container {
                if was_current
                    && tree.measure_journal_on()
                    && tree.unrestored_writes() == writes_before
                {
                    tree.set_final_layout_current(node_idx, true);
                }
            } else {
                // A measure of a block or inline box that is not journaled
                // (its final layout was not current, it is computed inside a
                // journaled one, or the journal is off): what it wrote stays.
                tree.note_unrestored_write();
            }
            output
            })
        };

        // Populate the pure-measure cache from the result we just computed.
        if let Some(slot) = pure_measure_slot {
            if let Some(warm) = self.tree.warm_mut(LayoutNodeId::new(node_idx)) {
                match slot {
                    0 => warm.measured_content_sizes.0 = Some(result),
                    _ => warm.measured_content_sizes.1 = Some(result),
                }
            }
            if let Some(kept) = self.ctx.pass_memo.taffy.measure_journal.as_mut() {
                kept.push(KeptMeasure::Pure {
                    node_idx,
                    min_content: slot == 0,
                    output: result,
                });
            }
        }
        if free_column_width_query {
            self.keep_width_only_answer(node_idx, &inputs, result.size.width);
        }

        // Store the FINAL layout's size on the node. Only a final layout
        // (`RunMode::PerformLayout`) may write it: a MEASURE answers a
        // question ("how tall at this width?", "how wide at min-content?")
        // and must leave the node as the last final layout left it. Writing
        // every answer here - cache hits included - let a block parent's
        // second measure of a flex row overwrite a stretched item with its
        // measured size; the item's column then served its own final layout
        // from taffy's cache, so the item's final layout never ran again and
        // a 260 px capacity bar stayed 2 px wide
        // (tests/flex_items_keep_the_size_their_container_gave_them.rs, A).
        if inputs.run_mode == RunMode::PerformLayout {
            if let Some(node) = self.tree.get_mut(LayoutNodeId::new(node_idx)) {
                let size = translate_taffy_size_back(result.size);
                node.used_size = Some(size);
            }
        }

        // CRITICAL FIX: For Flex/Grid children with overflow:auto/scroll,
        // compute scrollbar_info by comparing Taffy's content_size against the
        // CSS-specified container size.
        //
        // We skip when content_size is (0,0) because that's the sizing pass
        // where Taffy hasn't determined actual content size yet. The final
        // layout pass always has non-zero content_size for nodes that need
        // scroll. This avoids 2/3 of the compute_taffy_scrollbar_info calls
        // (one sizing pass per axis) while still getting correct final values.
        if matches!(fc, FormattingContext::Flex | FormattingContext::Grid) {
            let taffy_content_width = result.content_size.width;
            let taffy_content_height = result.content_size.height;

            // Skip on sizing pass where content_size is still zero:
            // scrollbar_info computed from zero content would be wrong anyway.
            if taffy_content_width <= 0.0 && taffy_content_height <= 0.0 {
                return result;
            }
            // A measure of a flex or grid container carries no content size
            // (taffy answers `LayoutOutput::from_outer_size`), so this is a
            // final layout. Should a measure ever get here, what it writes
            // below is not the final layout's: say so.
            if inputs.run_mode == RunMode::ComputeSize {
                self.note_unrestored_write();
                self.set_final_layout_current(node_idx, false);
            }

            let (scrollbar_info, eff_content_w, eff_content_h) = compute_taffy_scrollbar_info(
                self.ctx,
                self.tree,
                node_idx,
                result.size.width,
                result.size.height,
                taffy_content_width,
                taffy_content_height,
                ContentSizeOrigin::BorderBox,
            );

            if let Some(warm) = self.tree.warm_mut(LayoutNodeId::new(node_idx)) {
                warm.scrollbar_info = Some(scrollbar_info);
                // eff_content_w/h are already in content-box coordinates
                // (the border+padding inset is subtracted in
                // compute_taffy_scrollbar_info), so store directly without
                // further subtraction.
                warm.overflow_content_size = Some(LogicalSize::new(eff_content_w, eff_content_h));
            }
        }

        result
    }
}

impl<T: ParsedFontTrait> TaffyBridge<'_, '_, T> {
    /// Whether measures are journaled ([`MeasureJournal`]): unless the pass runs under
    /// `SolverSettings::taffy_measure_journal` off (`AZ_NO_TAFFY_MEASURE_JOURNAL`).
    const fn measure_journal_on(&self) -> bool {
        self.ctx.settings().taffy_measure_journal
    }

    /// Does the subtree of `node_idx` still hold what its last final layout
    /// wrote? See `NodeCache::final_layout_current`. `false` for a node the
    /// per-node cache does not cover (a context without one): its final
    /// layout is then always computed.
    fn final_layout_current(&self, node_idx: usize) -> bool {
        self.ctx
            .cache_map
            .entries
            .get(node_idx)
            .is_some_and(|c| c.final_layout_current)
    }

    fn set_final_layout_current(&mut self, node_idx: usize, current: bool) {
        if let Some(c) = self.ctx.cache_map.entries.get_mut(node_idx) {
            c.final_layout_current = current;
        }
    }

    /// `TaffyPassMemo::unrestored_writes`.
    const fn unrestored_writes(&self) -> u64 {
        self.ctx.pass_memo.taffy.unrestored_writes
    }

    /// A computation wrote into the tree and leaves what it wrote.
    const fn note_unrestored_write(&mut self) {
        let memo = &mut self.ctx.pass_memo.taffy;
        memo.unrestored_writes = memo.unrestored_writes.wrapping_add(1);
    }

    /// Opens a [`MeasureJournal`] for a measure of `node_idx` that is about
    /// to be computed: a copy of what every node of its subtree holds. `None`
    /// - and the measure's writes stay - when the node's final layout is not
    /// current, when a journal is open already (this measure is computed
    /// inside a journaled one), for a subtree above
    /// [`JOURNALED_NODES_AT_MOST`], or when journals are off.
    fn begin_measure_journal(&mut self, node_idx: usize) -> Option<MeasureJournal> {
        if !self.measure_journal_on()
            || self.ctx.pass_memo.taffy.measure_journal.is_some()
            || !self.final_layout_current(node_idx)
        {
            return None;
        }
        let mut nodes: Vec<JournaledNode> = Vec::new();
        let mut walk = vec![node_idx];
        while let Some(index) = walk.pop() {
            if nodes.len() >= JOURNALED_NODES_AT_MOST {
                return None;
            }
            let (Some(hot), Some(warm)) = (self.tree.nodes.get(index), self.tree.warm.get(index))
            else {
                return None;
            };
            nodes.push(JournaledNode {
                index,
                hot: hot.clone(),
                warm: warm.clone(),
                cold: self.tree.cold.get(index).cloned(),
                cache: self.ctx.cache_map.entries.get(index).cloned(),
            });
            walk.extend_from_slice(self.tree.children(index));
        }
        #[cfg(test)]
        MEASURES_JOURNALED.with(|n| n.set(n.get() + 1));
        self.ctx.pass_memo.taffy.measure_journal = Some(Vec::new());
        Some(MeasureJournal {
            nodes,
            writes: self.unrestored_writes(),
        })
    }

    /// Closes `journal`: every node of the subtree holds again what it held
    /// when the journal was opened - its sizes and offsets, its lines, its
    /// scrollbars, its per-node caches and the flag that says its final
    /// layout is current - and the measurements the nodes below answered
    /// meanwhile are stored again on top ([`KeptMeasure`]).
    fn end_measure_journal(&mut self, journal: MeasureJournal) {
        let kept = self
            .ctx
            .pass_memo
            .taffy
            .measure_journal
            .take()
            .unwrap_or_default();
        for node in journal.nodes {
            let JournaledNode {
                index,
                hot,
                warm,
                cold,
                cache,
            } = node;
            if let Some(slot) = self.tree.nodes.get_mut(index) {
                *slot = hot;
            }
            if let Some(slot) = self.tree.warm.get_mut(index) {
                // What the measure flowed of the node's text is an answer
                // too: it stays beside what the node held.
                let measured = core::mem::replace(slot, warm);
                keep_inline_answers(slot, measured);
            }
            if let (Some(slot), Some(cold)) = (self.tree.cold.get_mut(index), cold) {
                *slot = cold;
            }
            if let (Some(slot), Some(cache)) = (self.ctx.cache_map.entries.get_mut(index), cache)
            {
                *slot = cache;
            }
        }
        // What was written since the journal opened is taken back ...
        self.ctx.pass_memo.taffy.unrestored_writes = journal.writes;
        // ... but it was written: a visit that keeps an absolutely positioned
        // box's interior by the tree's write count (A3-solver-14) must see a
        // write it cannot take for the box's own.
        self.ctx.cache_map.tree_writes = self.ctx.cache_map.tree_writes.wrapping_add(1);
        for measure in kept {
            match measure {
                KeptMeasure::Stored {
                    node_idx,
                    input,
                    output,
                } => self.cache_store(node_idx.into(), &input, output),
                KeptMeasure::Pure {
                    node_idx,
                    min_content,
                    output,
                } => {
                    if let Some(warm) = self.tree.warm_mut(LayoutNodeId::new(node_idx)) {
                        if min_content {
                            warm.measured_content_sizes.0 = Some(output);
                        } else {
                            warm.measured_content_sizes.1 = Some(output);
                        }
                    }
                }
                KeptMeasure::WidthOnly {
                    node_idx,
                    input,
                    width,
                } => self.keep_width_only_answer(node_idx, &input, width),
            }
        }
    }

    /// The key taffy's cache keeps `input` of `node_idx` under. A measure
    /// asked in a definite height, the node's own height unknown, of a node
    /// whose layout comes out alike at every definite height it is given
    /// (`cache::lays_out_alike_at_every_given_height`) is kept under one
    /// height for all of them: its answer is the same. A ribbon group asked
    /// how tall it is in a row a few pixels taller on every frame of the
    /// ribbon opening finds what it answered on the frame before. An
    /// indefinite height keeps a key of its own (a column sizes itself
    /// differently in an indefinite space), and so does every other input.
    ///
    /// Reads the decision only (`cache_get` cannot make it); `cache_store`
    /// makes it first, so a node's answers are stored under the key the next
    /// lookup asks for.
    fn measure_key(&self, node_idx: usize, input: &LayoutInput) -> LayoutInput {
        let free = self
            .ctx
            .cache_map
            .entries
            .get(node_idx)
            .and_then(|c| c.free_of_given_height)
            == Some(true);
        if free && asked_in_a_definite_height(input) {
            LayoutInput {
                available_space: Size {
                    width: input.available_space.width,
                    height: AvailableSpace::Definite(ANY_GIVEN_HEIGHT),
                },
                ..*input
            }
        } else {
            *input
        }
    }

    /// The width `node_idx` (a flex row) answered to this width-only question
    /// before, while its taffy cache still holds what it measured since -
    /// see [`TaffyWidthOnlyAnswers`].
    ///
    /// An EMPTY taffy cache says the subtree changed since anything kept was
    /// answered, with one exception: answers this bridge started itself
    /// ([`Self::width_only_fresh`]) were all given after that change. A
    /// width-only run of a row never stores into the row's taffy cache, and
    /// inside a width-only run of its parent the row is asked for nothing
    /// else - so on a cold pass (and under every dirty subtree) a row asked
    /// its width again, by the next run of its parent, ran again, and each of
    /// its runs asked its own rows twice or three times (basis, min-content,
    /// content contribution): 2 to 3 runs per run of the parent, to the power
    /// of the nesting.
    fn width_only_answer_kept(&mut self, node_idx: usize, inputs: &LayoutInput) -> Option<f32> {
        if !self.width_only_answers_keep() {
            return None;
        }
        let primary_empty = self
            .tree
            .warm(LayoutNodeId::new(node_idx))?
            .taffy_cache
            .is_empty();
        if primary_empty && !self.width_only_fresh.contains(&node_idx) {
            return None;
        }
        let free_of_height = self.answers_its_width_alike_at_every_given_height(node_idx);
        self.ctx
            .cache_map
            .entries
            .get(node_idx)?
            .taffy_width_only
            .as_deref()?
            .get(inputs, free_of_height)
    }

    /// Keep the width `node_idx` answered to a width-only question. An empty
    /// taffy cache means the subtree changed since anything kept was
    /// answered: that goes first - once per bridge. The first answer of this
    /// bridge drops what was kept and marks the node
    /// ([`Self::width_only_fresh`]); its later answers join the first.
    fn keep_width_only_answer(&mut self, node_idx: usize, inputs: &LayoutInput, width: f32) {
        if !self.width_only_answers_keep() {
            return;
        }
        if let Some(kept) = self.ctx.pass_memo.taffy.measure_journal.as_mut() {
            kept.push(KeptMeasure::WidthOnly {
                node_idx,
                input: *inputs,
                width,
            });
        }
        let primary_empty = self
            .tree
            .warm(LayoutNodeId::new(node_idx))
            .is_none_or(|w| w.taffy_cache.is_empty());
        let free_of_height = self.answers_its_width_alike_at_every_given_height(node_idx);
        let starts_anew = primary_empty && !self.width_only_fresh.contains(&node_idx);
        let Some(cache) = self.ctx.cache_map.entries.get_mut(node_idx) else {
            return;
        };
        if starts_anew {
            cache.taffy_width_only = None;
        }
        cache
            .taffy_width_only
            .get_or_insert_with(Box::default)
            .store(inputs, width, free_of_height);
        if starts_anew {
            self.width_only_fresh.insert(node_idx);
        }
    }

    /// Whether width-only answers are kept at all: not in a document that
    /// uses viewport units, where a resize moves a width without emptying
    /// any cache (the same gate as the pure-measure cache above).
    fn width_only_answers_keep(&self) -> bool {
        self.ctx
            .styled_dom
            .css_property_cache
            .ptr
            .compact_cache
            .as_ref()
            .is_some_and(|cc| !cc.uses_viewport_units)
    }

    /// Whether `node_idx` is a flex container whose main axis is the column and whose height is `auto`: the box
    /// whose own height is its content's, whatever height is available to it.
    fn is_flex_column_with_auto_height(&self, node_idx: usize) -> bool {
        let is_flex = self
            .tree
            .get(LayoutNodeId::new(node_idx))
            .is_some_and(|n| n.formatting_context == FormattingContext::Flex);
        if !is_flex {
            return false;
        }
        let style = self.get_taffy_style(node_idx);
        matches!(
            style.flex_direction,
            FlexDirection::Column | FlexDirection::ColumnReverse
        ) && style.size.height == Dimension::auto()
    }

    /// The row whose width alone is being measured, if `node_idx` is one of its items.
    fn width_only_row_around(&self, node_idx: usize) -> Option<&WidthOnlyRow> {
        let row = self.width_only_rows.last()?;
        let parent = self.tree.get(LayoutNodeId::new(node_idx))?.parent?;
        (parent == row.node_idx).then_some(row)
    }

    /// The width a flex row answers to a width-only question ([`Self::compute_child_layout`]), or answered before.
    fn width_of_a_row(&mut self, node_idx: usize, inputs: LayoutInput) -> f32 {
        // Asked before: the answer, and nothing in the subtree is touched
        // - the row's last final layout still describes it.
        if let Some(width) = self.width_only_answer_kept(node_idx, &inputs) {
            drop(crate::probe::Probe::span("taffy_width_only_row_hit"));
            return width;
        }
        drop(crate::probe::Probe::span("taffy_width_only_row"));
        #[cfg(test)]
        WIDTH_ONLY_ROW_RUNS.with(|n| n.set(n.get() + 1));
        self.width_only_rows.push(WidthOnlyRow { node_idx, room: inputs.available_space.width });
        let was_current = self.final_layout_current(node_idx);
        let writes_before = self.unrestored_writes();
        let output = compute_flexbox_layout(self, node_idx.into(), inputs);
        self.width_only_rows.pop();
        // This bypasses `compute_cached_layout`, which marks what it
        // computes stale; the row's items still answered their width
        // questions in it (an item's min-content measure lays its text out
        // at that width), so the row's last final layout no longer
        // describes its subtree and the next one runs again - unless every
        // one of those answers was found or taken back
        // (`MeasureJournal`): then the row holds what it held.
        let untouched = was_current
            && self.measure_journal_on()
            && self.unrestored_writes() == writes_before;
        self.set_final_layout_current(node_idx, untouched);
        self.keep_width_only_answer(node_idx, &inputs, output.size.width);
        output.size.width
    }

    /// The width of a flex row that is as wide as its content where `inputs` say how much room there is:
    /// `min(max-content, max(min-content, room))` (CSS Sizing 3, fit-content). `None`: not such a row.
    ///
    /// taffy's answer there is the sum of the flex BASES: an item with `flex: 1 1 0px` counted nothing, and the words of
    /// the cards in AzWorkspace's overview stood in a box of no width, one under the other and all but the first out of
    /// sight. Its sum stays the least the content counts: a wrapping row of items with `flex: 1 1 260px` around less
    /// content than that keeps them beside each other.
    fn fitted_width_of_a_row(&mut self, node_idx: usize, fc: FormattingContext, inputs: &LayoutInput) -> Option<f32> {
        if fc != FormattingContext::Flex
            || inputs.known_dimensions.width.is_some()
            || !self.is_flex_row_with_a_basis_inside(node_idx)
        {
            return None;
        }
        let question = |width: AvailableSpace| LayoutInput {
            run_mode: RunMode::ComputeSize,
            axis: taffy::RequestedAxis::Horizontal,
            available_space: Size { width, height: inputs.available_space.height },
            ..*inputs
        };
        let room = match inputs.available_space.width {
            AvailableSpace::Definite(room) => room,
            // The width at which the row is as tall as it is asked to say, with its clipped items counted
            // ([`Self::counted_style`]).
            AvailableSpace::MaxContent => {
                return Some(self.width_of_a_row(node_idx, question(AvailableSpace::MaxContent)));
            }
            AvailableSpace::MinContent => return None,
        };
        let left = self.room_for_the_border_box(node_idx, room)?;
        let bases = self.width_of_a_row(node_idx, question(inputs.available_space.width));
        let widest = self.width_of_a_row(node_idx, question(AvailableSpace::MaxContent)).max(bases);
        if widest <= left {
            return Some(widest);
        }
        let narrowest = self.width_of_a_row(node_idx, question(AvailableSpace::MinContent));
        Some(narrowest.max(left).min(widest))
    }

    /// The border-box width of a block that holds blocks and is as wide as its content where `inputs` say how much room
    /// there is: `min(max-content, max(min-content, room))` (CSS Sizing 3, fit-content). `None`: not such a box.
    ///
    /// The blocks in it are as wide as the room they are laid out in, so their layout says nothing of the content's
    /// width: such an item of a column with `align-items: center` was as wide as the column, and stood at its left.
    /// (A box of lines answers the width of its widest line.)
    fn fitted_width_of_a_block(&self, node_idx: usize, fc: FormattingContext, inputs: &LayoutInput) -> Option<f32> {
        let AvailableSpace::Definite(room) = inputs.available_space.width else {
            return None;
        };
        if !matches!(fc, FormattingContext::Block { .. }) || inputs.known_dimensions.width.is_some() {
            return None;
        }
        // A size of its own, or of what it shows (an image).
        let node = self.tree.get(LayoutNodeId::new(node_idx))?;
        let edges = node.box_props.unpack();
        let around = edges.padding.left + edges.padding.right + edges.border.left + edges.border.right;
        let shows_an_image = node
            .dom_node_id
            .is_some_and(|id| self.ctx.styled_dom.node_data.as_container()[id].is_sized_replaced_node());
        if shows_an_image || self.own_definite_width(node_idx, inputs.parent_size.width, around).is_some() {
            return None;
        }
        let content = self.tree.warm(LayoutNodeId::new(node_idx))?.intrinsic_sizes?;
        // (An empty box, or one nothing was measured of.)
        if content.max_content_width <= 0.0 {
            return None;
        }
        let left = self.room_for_the_border_box(node_idx, room)?;
        Some((content.max_content_width + around).min(left.max(content.min_content_width + around)))
    }

    /// What `room` leaves for the border box of `node_idx`: it is the room of its margin box, except in a grid, which
    /// takes the margins off itself.
    fn room_for_the_border_box(&self, node_idx: usize, room: f32) -> Option<f32> {
        let node = self.tree.get(LayoutNodeId::new(node_idx))?;
        let margins = node.box_props.unpack().margin;
        let in_a_grid = node
            .parent
            .and_then(|parent| self.tree.get(LayoutNodeId::new(parent)))
            .is_some_and(|parent| parent.formatting_context == FormattingContext::Grid);
        Some(if in_a_grid { room } else { (room - (margins.left + margins.right).max(0.0)).max(0.0) })
    }

    /// Whether `node_idx` is a flex row without a width of its own that holds an item whose `flex-basis` is not its
    /// content or its width: the row whose items' bases say less than what is in it.
    fn is_flex_row_with_a_basis_inside(&self, node_idx: usize) -> bool {
        let style = self.get_taffy_style(node_idx);
        matches!(style.flex_direction, FlexDirection::Row | FlexDirection::RowReverse)
            && style.size.width == Dimension::auto()
            && self
                .tree
                .children(node_idx)
                .iter()
                .any(|item| self.get_taffy_style(*item).flex_basis != Dimension::auto())
    }

    /// Whether the width `node_idx` answers when asked how wide it is comes
    /// out the same at every height it is given
    /// (`cache::answers_its_width_alike_at_every_given_height`, memoised in
    /// the node's `NodeCache`).
    fn answers_its_width_alike_at_every_given_height(&mut self, node_idx: usize) -> bool {
        let styled_dom = self.ctx.styled_dom;
        crate::solver3::cache::answers_its_width_alike_at_every_given_height(
            &mut self.ctx.cache_map,
            &*self.tree,
            styled_dom,
            node_idx,
        )
    }

    /// Whether `node_idx`'s subtree lays out alike at every height it is
    /// given (`cache::lays_out_alike_at_every_given_height`, memoised in the
    /// node's `NodeCache`).
    fn lays_out_alike_at_every_given_height(&mut self, node_idx: usize) -> bool {
        let styled_dom = self.ctx.styled_dom;
        crate::solver3::cache::lays_out_alike_at_every_given_height(
            &mut self.ctx.cache_map,
            &*self.tree,
            styled_dom,
            node_idx,
        )
    }

    /// The border-box width [`Self::compute_non_flex_layout`] answers for
    /// `inputs`, when it follows without laying anything out: a known width,
    /// the node's own definite width, or (a min-/max-content query) the
    /// intrinsic width plus padding and border. `None` when only the layout
    /// knows: a definite available width, a replaced element, a content-size
    /// query of a box with its own width, an intrinsic width of 0.
    fn width_only_answer(&self, node_idx: usize, inputs: &LayoutInput) -> Option<f32> {
        if let Some(width) = inputs.known_dimensions.width {
            return Some(width);
        }
        let node = self.tree.get(LayoutNodeId::new(node_idx))?;
        let bp = node.box_props.unpack();
        let padding_border = bp.padding.left + bp.padding.right + bp.border.left + bp.border.right;
        let content_size_query = inputs.sizing_mode == taffy::SizingMode::ContentSize;
        let own = self.own_definite_width(node_idx, inputs.parent_size.width, padding_border);
        if !content_size_query {
            if let Some(width) = own {
                return Some(width);
            }
        }
        let min_content = match inputs.available_space.width {
            AvailableSpace::MinContent => true,
            AvailableSpace::MaxContent => false,
            AvailableSpace::Definite(_) => return None,
        };
        if content_size_query
            && min_content
            && (own.is_some() || self.stored_min_content_is_the_own_width(node_idx))
        {
            return None;
        }
        if let Some(dom_id) = node.dom_node_id {
            let nd = &self.ctx.styled_dom.node_data.as_container()[dom_id];
            if nd.is_sized_replaced_node() {
                return None;
            }
        }
        let intrinsic = self.tree.warm(LayoutNodeId::new(node_idx))?.intrinsic_sizes?;
        let content = if min_content {
            intrinsic.min_content_width
        } else {
            intrinsic.max_content_width
        };
        (content > 0.0).then_some(content + padding_border)
    }

    /// Writes the bars the children of the scroll container `dom_id` are laid out inside into its memoised taffy style.
    ///
    /// Taffy takes `scrollbar_width` out of the container's content box on each axis whose `overflow` is `Scroll` (`auto` is
    /// `scroll` to it) - of the width for `overflow.y`, of the height for `overflow.x` - so an axis whose bar takes no room
    /// is `Hidden` to it. The style is a function of the styled DOM alone, except for this, which is the layout's to find.
    fn lay_out_inside(&mut self, dom_id: NodeId, bars: Bars, px: f32) {
        // the cell of the pass's memo is filled before it is written
        let _ = self.translate_style_to_taffy_cached(Some(dom_id));
        let state = self.state_of(dom_id);
        let overflow = taffy::Point {
            x: azul_overflow_to_taffy(get_overflow_x(self.ctx.styled_dom, dom_id, &state)),
            y: azul_overflow_to_taffy(get_overflow_y(self.ctx.styled_dom, dom_id, &state)),
        };
        let without_room = |overflow: taffy::Overflow| match overflow {
            taffy::Overflow::Scroll => taffy::Overflow::Hidden,
            other @ (taffy::Overflow::Visible | taffy::Overflow::Clip | taffy::Overflow::Hidden) => other,
        };
        let Some(style) = self
            .ctx
            .pass_memo
            .taffy
            .dom_styles
            .get_mut(dom_id.index())
            .and_then(std::cell::OnceCell::get_mut)
        else {
            return;
        };
        style.scrollbar_width = px;
        style.overflow = match bars {
            Bars::None => taffy::Point { x: without_room(overflow.x), y: without_room(overflow.y) },
            Bars::Side => taffy::Point { x: without_room(overflow.x), y: overflow.y },
            Bars::Foot => taffy::Point { x: overflow.x, y: without_room(overflow.y) },
            Bars::Both => overflow,
        };
    }

    /// The taffy layout of the flex or grid container `node_id`, inside the room its scrollbars take.
    ///
    /// A container that scrolls (`overflow: auto | scroll`) takes its bars out of its children's room, and only a layout of its
    /// children shows which bars it needs: when a final layout finds other bars than it was made inside, the children are laid
    /// out once more inside the ones that are right, as a block box's are
    /// ([`Self::compute_non_flex_layout_inside_its_gutter`]). Before, they stayed as wide as the box BESIDE the bar on a
    /// platform whose bars are classic: the right edge of every row was cut off and a horizontal bar appeared for it.
    ///
    /// The first guess for the bar at the side is the one the last layout had (`scrollbar_reservation`). The bar at the foot
    /// makes a container of automatic height taller, so a measure of the height has to find it as well.
    fn compute_container_inside_its_bars(
        &mut self,
        node_id: taffy::NodeId,
        inputs: LayoutInput,
        fc: FormattingContext,
        side_bar: SideBar,
    ) -> LayoutOutput {
        let run = |this: &mut Self, inputs: LayoutInput| match fc {
            FormattingContext::Grid => compute_grid_layout(this, node_id, inputs),
            _ => compute_flexbox_layout(this, node_id, inputs),
        };
        let node_idx: usize = node_id.into();
        let Some(dom_id) = scrolling_container(self.ctx, self.tree, node_idx) else {
            return run(self, inputs);
        };
        let px = crate::solver3::getters::get_layout_scrollbar_width_px(self.ctx, dom_id, &self.state_of(dom_id));
        // bars that lie over the content take no room
        if px <= 0.0 {
            return run(self, inputs);
        }
        // `scrollbar-gutter: stable`: the room at the side is taken whether or not the content is found to be too tall
        let kept = Bars::of(crate::solver3::scrollbar::keeps_its_gutter(self.ctx, dom_id), false);
        let side = crate::solver3::scrollbar::scrollbar_reservation(self.ctx, self.tree, node_idx, dom_id) > 0.0;
        // (on paper there is none)
        let always_at_the_foot = self.ctx.fragmentation_context.is_none()
            && matches!(
                get_overflow_x(self.ctx.styled_dom, dom_id, &self.state_of(dom_id)),
                MultiValue::Exact(azul_css::props::layout::LayoutOverflow::Scroll)
            );
        let mut bars = Bars::of(side, always_at_the_foot);
        self.lay_out_inside(dom_id, bars, px);
        match inputs.run_mode {
            RunMode::PerformLayout => {}
            RunMode::ComputeSize => {
                if !bars.foot() && self.height_depends_on_a_bar_at_the_foot(node_idx, fc, &inputs) {
                    let laid_out = run(self, LayoutInput { run_mode: RunMode::PerformLayout, ..inputs });
                    if self.bars_of(node_idx, &laid_out, bars).foot() {
                        self.lay_out_inside(dom_id, Bars::of(side, true), px);
                    }
                }
                return run(self, inputs);
            }
            RunMode::PerformHiddenLayout => return run(self, inputs),
        }
        let mut output = run(self, inputs);
        // The first turn puts the guess right, the next ones only add bars for what the one before showed: a bar that is
        // needed only while it is not there stays, as in a browser.
        for turn in 0..3 {
            // the sizing pass of a layout has no content size yet
            if output.content_size.width <= 0.0 && output.content_size.height <= 0.0 {
                return output;
            }
            let found = self.bars_of(node_idx, &output, bars).and(kept);
            let found = match side_bar {
                SideBar::Found => found,
                SideBar::AsLastLaidOut => Bars::of(side, found.foot()),
            };
            let found = if turn == 0 { found } else { found.and(bars) };
            if found == bars {
                return output;
            }
            bars = found;
            self.lay_out_inside(dom_id, bars, px);
            output = run(self, inputs);
        }
        output
    }

    /// Whether a measure of the container `node_idx` asks for a height of its own that a horizontal bar may add to: its
    /// children have to be laid out to see it ([`Self::compute_container_inside_its_bars`]). Not where they cannot stand
    /// out at the side - a list that scrolls down is measured often and laid out once.
    fn height_depends_on_a_bar_at_the_foot(&self, node_idx: usize, fc: FormattingContext, inputs: &LayoutInput) -> bool {
        if inputs.axis == taffy::RequestedAxis::Horizontal || inputs.known_dimensions.height.is_some() {
            return false;
        }
        let room = match (inputs.known_dimensions.width, inputs.available_space.width) {
            (Some(width), _) | (None, AvailableSpace::Definite(width)) => width,
            // as wide as its content
            (None, AvailableSpace::MinContent | AvailableSpace::MaxContent) => return false,
        };
        let id = LayoutNodeId::new(node_idx);
        let extra = self.tree.get(id).map_or(0.0, |node| {
            let bp = node.box_props.unpack();
            bp.padding.left + bp.padding.right + bp.border.left + bp.border.right
        });
        let widths = self.tree.warm(id).and_then(|w| w.intrinsic_sizes).unwrap_or_default();
        let is_row = fc == FormattingContext::Flex
            && matches!(
                self.get_taffy_style(node_idx).flex_direction,
                FlexDirection::Row | FlexDirection::RowReverse
            );
        // The items of a row may be wider than their content's least width, by their basis or because they do not shrink.
        let widest = if is_row {
            let starts_wider = self
                .tree
                .children(node_idx)
                .iter()
                .any(|item| self.get_taffy_style(*item).flex_basis != Dimension::auto());
            if starts_wider {
                return true;
            }
            widths.max_content_width
        } else {
            widths.min_content_width
        };
        widest > room - extra
    }

    /// The bars the container `node_idx` needs, by a layout of its children (`output`) made inside `bars`.
    fn bars_of(&self, node_idx: usize, output: &LayoutOutput, bars: Bars) -> Bars {
        let found = |height: f32| {
            compute_taffy_scrollbar_info(
                self.ctx,
                self.tree,
                node_idx,
                output.size.width,
                height,
                output.content_size.width,
                output.content_size.height,
                ContentSizeOrigin::BorderBox,
            )
            .0
        };
        // A bar at the foot that this layout left no room for is not yet a reason for one at the side: the layout inside
        // it shows whether the content is too tall.
        let room_for_the_foot = if bars.foot() { 0.0 } else { found(f32::INFINITY).scrollbar_height };
        let info = found(output.size.height + room_for_the_foot);
        Bars::of(info.needs_vertical, info.needs_horizontal)
    }

    /// Compute layout for non-flex/grid nodes by delegating to `layout_formatting_context`.
    /// This handles Block, Inline, Table, `InlineBlock` formatting contexts recursively.
    #[allow(clippy::match_same_arms)]
    // enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that
    // can't merge)
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse
                                     // routine (one branch per case)
    /// [`Self::compute_non_flex_layout`], once more when the final layout
    /// decided a vertical scrollbar whose gutter it did not reserve, or
    /// dropped one it did. An `overflow: auto` box reserves the gutter its
    /// last layout's bar asked for (`layout_bfc`), and only its layout finds
    /// whether it overflows: in block flow the bar's first appearance asks
    /// the pass for a reflow, but a flex or grid item lays itself out here,
    /// and its children stayed as wide as the box beside the bar.
    fn compute_non_flex_layout_inside_its_gutter(
        &mut self,
        node_idx: usize,
        inputs: LayoutInput,
    ) -> LayoutOutput {
        let reserves = |tree: &LayoutTree| {
            tree.warm(LayoutNodeId::new(node_idx))
                .and_then(|w| w.scrollbar_info.as_ref())
                .is_some_and(|s| s.needs_vertical && s.scrollbar_width > 0.0)
        };
        let before = reserves(&*self.tree);
        let output = self.compute_non_flex_layout(node_idx, inputs);
        if inputs.run_mode == RunMode::PerformLayout && reserves(&*self.tree) != before {
            return self.compute_non_flex_layout(node_idx, inputs);
        }
        output
    }

    fn compute_non_flex_layout(&mut self, node_idx: usize, inputs: LayoutInput) -> LayoutOutput {
        // Taffy's known_dimensions are BORDER-BOX sizes (the child's outer size
        // as determined by the parent flex/grid algorithm, e.g. via stretch alignment).
        // Our BFC/IFC layout expects the available_size to be the CONTENT-BOX width
        // (i.e. the space available for the child's own content, excluding the child's
        // own padding and border).
        //
        // Get padding/border early so we can convert border-box → content-box.
        let (node_padding_width, node_padding_height, node_border_width, node_border_height) = self
            .tree
            .get(LayoutNodeId::new(node_idx))
            .map_or((0.0, 0.0, 0.0, 0.0), |node| {
                let bp = node.box_props.unpack();
                (
                    bp.padding.left + bp.padding.right,
                    bp.padding.top + bp.padding.bottom,
                    bp.border.left + bp.border.right,
                    bp.border.top + bp.border.bottom,
                )
            });
        // The item's horizontal margins: an available width (no known one) is
        // the space for its MARGIN box.
        let node_margin_width = self
            .tree
            .get(LayoutNodeId::new(node_idx))
            .map_or(0.0, |node| {
                let bp = node.box_props.unpack();
                (bp.margin.left + bp.margin.right).max(0.0)
            });

        // A box whose own style fixes its width lays its content out at that
        // width, whatever the query's available space says: taffy resolves it
        // into the known width in its own leaf algorithm (`own_definite_width`).
        // The answer then describes one box - "140 wide, as tall as the text at
        // 140" - not "140 wide, as tall as the text at its longest word", which
        // taffy's cache served for the real 140 px query and a whole flex row
        // came out four times too tall. The cache entry keeps the original
        // inputs as its key (this runs inside `compute_cached_layout`).
        // EXCEPT under `SizingMode::ContentSize`: that query asks for the
        // CONTENT's size with the node's own size styles ignored - taffy's
        // automatic minimum size of a flex item is min(specified size,
        // content size) (CSS Flexbox 4.5), and answering it with the item's
        // own `width` kept every `width: 32px` cell at 32 however narrow its
        // row was (Chrome shrinks a date picker's columns to fit its pane).
        let content_size_query = inputs.sizing_mode == taffy::SizingMode::ContentSize;
        let inputs = match inputs.known_dimensions.width {
            Some(_) => inputs,
            None if content_size_query => inputs,
            None => match self.own_definite_width(
                node_idx,
                inputs.parent_size.width,
                node_padding_width + node_border_width,
            ) {
                Some(width) => LayoutInput {
                    known_dimensions: Size {
                        width: Some(width),
                        height: inputs.known_dimensions.height,
                    },
                    ..inputs
                },
                None => inputs,
            },
        };

        // Determine available size from Taffy's inputs.
        // When known_dimensions is set (e.g. flex stretch), subtract the child's own
        // padding+border to convert from border-box to content-box available space.
        // For MinContent/MaxContent, use INFINITY and let the text layout calculate
        // its actual intrinsic width.
        // An available width (no known one) is the space for the item's margin
        // box: its content gets what its margins, border and padding leave. A
        // fit-content measure (a column's `align-items: flex-start` item) broke
        // its text at the full width and came out wider than the column by its
        // own padding.
        let available_content_width = |w: f32| {
            (w - node_margin_width - node_padding_width - node_border_width).max(0.0)
        };
        let available_width = inputs
            .known_dimensions
            .width
            .map(|kw| (kw - node_padding_width - node_border_width).max(0.0))
            .or_else(|| match inputs.available_space.width {
                AvailableSpace::Definite(w) => Some(available_content_width(w)),
                AvailableSpace::MinContent => None, // Use infinity, return intrinsic min-content
                AvailableSpace::MaxContent => None, // Use infinity for max-content
            })
            .unwrap_or(f32::INFINITY);

        let available_height = inputs
            .known_dimensions
            .height
            .map(|kh| (kh - node_padding_height - node_border_height).max(0.0))
            .or(match inputs.available_space.height {
                AvailableSpace::Definite(h) => Some(h),
                AvailableSpace::MinContent => None, // Use infinity, return intrinsic min-content
                AvailableSpace::MaxContent => None,
            })
            .unwrap_or(f32::INFINITY);

        let mut available_size = LogicalSize {
            width: available_width,
            height: available_height,
        };

        // The TYPED containing block for everything that resolves a used size:
        // built straight from Taffy's sum type, so "indefinite" never becomes a
        // float on that path. The flattened `available_size` above remains for
        // the text/inline constraint plumbing, where INFINITY genuinely encodes
        // "unbounded line" inside the line breaker (stage-2 migration).
        let typed_cb = {
            let axis = |known: Option<f32>, pad_border: f32, avail: AvailableSpace| match known {
                Some(k) => crate::text3::cache::AvailableSpace::Definite((k - pad_border).max(0.0)),
                None => match avail {
                    AvailableSpace::Definite(v) => crate::text3::cache::AvailableSpace::Definite(v),
                    AvailableSpace::MinContent => crate::text3::cache::AvailableSpace::MinContent,
                    AvailableSpace::MaxContent => crate::text3::cache::AvailableSpace::MaxContent,
                },
            };
            crate::solver3::geometry::ContainingBlock::from_axes(
                match (inputs.known_dimensions.width, inputs.available_space.width) {
                    (None, AvailableSpace::Definite(w)) => {
                        crate::text3::cache::AvailableSpace::Definite(available_content_width(w))
                    }
                    (known, avail) => axis(known, node_padding_width + node_border_width, avail),
                },
                axis(
                    inputs.known_dimensions.height,
                    node_padding_height + node_border_height,
                    inputs.available_space.height,
                ),
                available_size,
            )
        };

        // NOTE: Scrollbar reservation is handled inside layout_bfc() where it subtracts
        // scrollbar width from children_containing_block_size. We do NOT subtract here
        // to avoid double-subtraction when compute_non_flex_layout delegates to
        // layout_formatting_context → layout_bfc.

        // Convert Taffy's AvailableSpace to our Text3AvailableSpace for caching.
        // When the child has known_dimensions.width (from flex/grid layout), use that
        // instead of the parent's available_space — otherwise text centers/wraps in
        // the wrong width (e.g., 404px parent instead of 120px child).
        let available_width_type = if inputs.known_dimensions.width.is_some() {
            crate::text3::cache::AvailableSpace::Definite(available_width)
        } else {
            match inputs.available_space.width {
                AvailableSpace::Definite(_) => {
                    crate::text3::cache::AvailableSpace::Definite(available_width)
                }
                AvailableSpace::MinContent => crate::text3::cache::AvailableSpace::MinContent,
                AvailableSpace::MaxContent => crate::text3::cache::AvailableSpace::MaxContent,
            }
        };

        // Get text-align from CSS for this node (important for centering content in flex items)
        let text_align = self
            .tree
            .get(LayoutNodeId::new(node_idx))
            .and_then(|node| node.dom_node_id)
            .map_or_default(|dom_id| {
                let node_state =
                    &self.ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
                crate::solver3::getters::get_text_align(self.ctx.styled_dom, dom_id, node_state)
                    .unwrap_or_default()
            });

        // Convert CSS text-align to our internal TextAlign enum
        let fc_text_align = match text_align {
            azul_css::props::style::StyleTextAlign::Left => FcTextAlign::Start,
            azul_css::props::style::StyleTextAlign::Right => FcTextAlign::End,
            azul_css::props::style::StyleTextAlign::Center => FcTextAlign::Center,
            azul_css::props::style::StyleTextAlign::Justify => FcTextAlign::Justify,
            azul_css::props::style::StyleTextAlign::Start => FcTextAlign::Start,
            azul_css::props::style::StyleTextAlign::End => FcTextAlign::End,
        };

        // SAFETY: `self.text_cache` was derived from `&mut TextLayoutCache` in
        // `layout_taffy_subtree` and no other reference to it exists at this point.
        // The raw pointer is necessary because we already hold `&mut self` (which
        // borrows `ctx` and `tree`), and Rust's borrow checker cannot express the
        // disjointness of text_cache from ctx/tree.
        let text_cache = unsafe { &mut *self.text_cache };

        let constraints = LayoutConstraints {
            available_size,
            writing_mode: LayoutWritingMode::HorizontalTb,
            writing_mode_ctx: super::geometry::WritingModeContext::default(),
            bfc_state: None,
            text_align: fc_text_align,
            containing_block_size: available_size,
            available_width_type,
            fragmentainer: None,
            column_flow: None,
        };

        // A prior Taffy measurement pass (e.g. the min-content pass Taffy runs to
        // find a flex item's intrinsic width) stores its result in `node.used_size`
        // at the end of this function. layout_bfc then reads `used_size` as the
        // children's containing-block width. When the subsequent definite-width
        // cross-sizing pass re-enters here, that STALE min-content width (not this
        // pass's `known_dimensions.width`) drives child wrapping — so a flex item
        // with long text wraps at min-content and reports an over-tall cross size,
        // over-sizing the container (invoice `.head` measured 125px for ~45px of
        // content). Reset `used_size` to the border-box dims Taffy fixed for THIS
        // measure. When width is unknown (an intrinsic pass), clear it so layout_bfc
        // falls back to `constraints.available_size` (INFINITY → true intrinsic).
        //
        // A MEASURE hands the size back afterwards: what the node held before
        // (its last FINAL layout) is restored below, so a measure leaves no
        // size behind (see `compute_child_layout`, and
        // tests/flex_items_keep_the_size_their_container_gave_them.rs, A).
        let used_size_before_measure = self
            .tree
            .get(LayoutNodeId::new(node_idx))
            .and_then(|n| n.used_size);
        if let Some(n) = self.tree.get_mut(LayoutNodeId::new(node_idx)) {
            n.used_size = match (
                inputs.known_dimensions.width,
                inputs.known_dimensions.height,
            ) {
                (Some(w), Some(h)) => Some(LogicalSize {
                    width: w,
                    height: h,
                }),
                (Some(w), None) if available_height.is_finite() => Some(LogicalSize {
                    width: w,
                    height: available_height + node_padding_height + node_border_height,
                }),
                // Height genuinely unknown with INFINITE available height —
                // the main-axis content-measure pass of a COLUMN flex
                // container (cross width is known via stretch, height is
                // what taffy is asking us to compute). The old arm
                // fabricated height 0.0 here, and layout_bfc then used that
                // used_size as the children's containing block: every
                // descendant laid out inside a 0-HEIGHT box, the results
                // were cached, and auto-height text content inside a
                // fixed-height column flex item rendered as NOTHING (row
                // containers dodged it because the UNKNOWN axis there is
                // the width, which maps to None). Clear instead — layout_bfc
                // falls back to constraints.available_size (the true
                // content-measure request), same as the width-unknown case.
                _ => None,
            };
        }

        // Use a temporary float cache for this subtree
        let mut float_cache = HashMap::new();

        // Call layout_formatting_context - this handles ALL formatting context types
        // including nested flex/grid, tables, BFC, and IFC
        let fc_result = crate::solver3::fc::layout_formatting_context(
            self.ctx,
            self.tree,
            text_cache,
            node_idx,
            &constraints,
            &mut float_cache,
        );

        match fc_result {
            Ok(bfc_result) => {
                let output = bfc_result.output;
                let content_width = output.overflow_size.width;
                let content_height = output.overflow_size.height;

                // Padding/border already computed at start of function
                let padding_width = node_padding_width;
                let padding_height = node_padding_height;
                let border_width = node_border_width;
                let border_height = node_border_height;

                // Get intrinsic sizes for min/max-content queries
                let intrinsic = self
                    .tree
                    .warm(LayoutNodeId::new(node_idx))
                    .and_then(|w| w.intrinsic_sizes)
                    .unwrap_or_default();

                // min-content size in the main axis; for items with a preferred aspect ratio, it
                // should be clamped by definite min/max cross sizes converted through the ratio.
                // For MinContent/MaxContent queries, use intrinsic sizes instead of layout result.
                // HOWEVER: If intrinsic sizes are 0 but content_width is non-zero, use
                // content_width. This happens for FormattingContext::Inline nodes
                // that are measured by their parent IFC root and don't have their
                // own intrinsic sizes stored.
                //
                // CRITICAL FIX: For InlineBlock elements with width: auto (known_dimensions.width =
                // None), we must use intrinsic max-content width instead of
                // content_width from BFC layout. The BFC layout was done with the
                // full container width, but InlineBlock should shrink-to-fit its
                // content. This is per CSS 2.1 § 10.3.9: "shrink-to-fit width".
                let fc = self
                    .tree
                    .get(LayoutNodeId::new(node_idx))
                    .map_or_default(|s| s.formatting_context);

                let is_shrink_to_fit = matches!(fc, FormattingContext::InlineBlock)
                    && inputs.known_dimensions.width.is_none();

                let effective_content_width = match inputs.available_space.width {
                    // A content-size query of a box with its own width: taffy
                    // asks for the CONTENT SIZE SUGGESTION of a flex item (its
                    // automatic minimum is min(that, the specified size), CSS
                    // Flexbox 4.5). The stored min-content is the box's own
                    // width (its css-sizing CONTRIBUTION, not its content), so
                    // the content's own width - what this layout at min-content
                    // just measured - answers, and an EMPTY box, which has no
                    // content, answers 0: a row item `width: 200px;
                    // flex-basis: 50px` is 50 wide, as in Chrome, and an empty
                    // spacer or swatch with a width may shrink to nothing.
                    AvailableSpace::MinContent
                        if content_size_query
                            && (self.stored_min_content_is_the_own_width(node_idx)
                                || self
                                    .own_definite_width(
                                        node_idx,
                                        inputs.parent_size.width,
                                        node_padding_width + node_border_width,
                                    )
                                    .is_some()) =>
                    {
                        content_width
                    }
                    AvailableSpace::MinContent => {
                        if intrinsic.min_content_width > 0.0 {
                            intrinsic.min_content_width
                        } else {
                            content_width
                        }
                    }
                    AvailableSpace::MaxContent => {
                        if intrinsic.max_content_width > 0.0 {
                            intrinsic.max_content_width
                        } else {
                            content_width
                        }
                    }
                    AvailableSpace::Definite(_) => {
                        // For shrink-to-fit elements (InlineBlock with auto width),
                        // use intrinsic max-content width clamped by available space.
                        // CSS 2.1 § 10.3.9: shrink-to-fit = min(max(preferred minimum, available),
                        // preferred)
                        if is_shrink_to_fit && intrinsic.max_content_width > 0.0 {
                            // Use max-content (preferred width) - already clamped by min/max-width
                            // in sizing
                            intrinsic.max_content_width
                        } else {
                            content_width
                        }
                    }
                };

                // Replaced elements (image / VirtualView) have NO flow content, so the
                // BFC content_height above is 0 (and shrink-to-fit width may be wrong).
                // Their content size is the CSS/intrinsic-resolved size from
                // calculate_used_size_for_node (border-box) — strip padding+border back
                // to content-box. Fixes blank / 0-height images as flex/grid items.
                let (effective_content_width, content_height, is_replaced) = {
                    let dom_id = self
                        .tree
                        .get(LayoutNodeId::new(node_idx))
                        .and_then(|n| n.dom_node_id);
                    let is_replaced = dom_id.is_some_and(|id| {
                        self.ctx.styled_dom.node_data.as_container()[id].is_sized_replaced_node()
                    });
                    match (is_replaced, dom_id) {
                        (true, Some(id)) => {
                            let bp = self
                                .tree
                                .get(LayoutNodeId::new(node_idx))
                                .unwrap()
                                .box_props
                                .unpack();
                            crate::solver3::sizing::calculate_used_size_for_node(
                                self.ctx.styled_dom,
                                Some(id),
                                &typed_cb,
                                intrinsic,
                                &bp,
                                &self.ctx.viewport_size,
                            )
                            .map_or(
                                (effective_content_width, content_height, true),
                                |sz| {
                                    (
                                        (sz.width - padding_width - border_width).max(0.0),
                                        (sz.height - padding_height - border_height).max(0.0),
                                        true,
                                    )
                                },
                            )
                        }
                        _ => (effective_content_width, content_height, false),
                    }
                };

                // Convert content-box size to border-box size (for when we compute our own size)
                let border_box_width = effective_content_width + padding_width + border_width;

                // CRITICAL: Taffy's known_dimensions is BORDER-BOX (the child's
                // outer size as set by the parent flex/grid algorithm). Our BFC/IFC
                // layout computes content-box sizes, but Taffy expects the returned
                // `size` to be BORDER-BOX for correct positioning of subsequent items.
                //
                // When known_dimensions is set: use it directly (it's already border-box).
                // When it's None: add padding+border to our content-box result.
                let final_width = inputs
                    .known_dimensions
                    .width
                    .unwrap_or(border_box_width);
                // Its height, where it is its content's: with the horizontal bar that stands under the content.
                let bar = if is_replaced || inputs.known_dimensions.height.is_some() {
                    0.0
                } else {
                    self.bar_under_the_content(
                        node_idx,
                        content_width,
                        final_width - padding_width - border_width,
                    )
                };
                let border_box_height = content_height + bar + padding_height + border_height;

                // For grid items: if known_dimensions.height is None but available_space.height
                // is definite, use the available space. This ensures empty grid items stretch
                // to fill their grid cell, per CSS Grid spec behavior.
                let final_height = if let Some(border_box_h) = inputs.known_dimensions.height {
                    border_box_h
                } else {
                    // Check if parent is a grid container and available_space is definite
                    let parent_is_grid = self
                        .tree
                        .get(LayoutNodeId::new(node_idx))
                        .and_then(|n| n.parent)
                        .and_then(|p| self.tree.get(LayoutNodeId::new(p)))
                        .is_some_and(|p| matches!(p.formatting_context, FormattingContext::Grid));

                    let content_sized = if parent_is_grid {
                        // For grid items, use available space if content is smaller
                        match inputs.available_space.height {
                            AvailableSpace::Definite(h) => {
                                // Grid items stretch to fill their cell by default
                                // Use the larger of content size or available space
                                h.max(border_box_height)
                            }
                            _ => border_box_height,
                        }
                    } else {
                        border_box_height
                    };
                    // A CONTENT-SIZED leaf honours its own explicit min/max-height
                    // here, not only through taffy's `min_size` clamp. The slot a
                    // flex container reserved for a `min-height: 64px` textarea
                    // came out as its 26 px of content; the node's own layout then
                    // applied the min-height and painted 64 px into that slot —
                    // over the widget beneath. Measuring the clamped size is the
                    // one answer both authorities agree on.
                    let (min_h, max_h) = self
                        .own_px_height_bounds(node_idx, node_padding_height + node_border_height);
                    let clamped = min_h.map_or(content_sized, |m| content_sized.max(m));
                    max_h.map_or(clamped, |m| clamped.min(m.max(min_h.unwrap_or(0.0))))
                };

                if inputs.run_mode == RunMode::PerformLayout {
                    // CRITICAL: Transfer positions from layout_formatting_context to child
                    // nodes. Without this, children of flex items won't have their
                    // relative_position set, causing them to all render at (0,0) relative to
                    // their parent.
                    for (child_idx, child_pos) in &output.positions {
                        if let Some(child_warm) = self.tree.warm_mut(LayoutNodeId::new(*child_idx))
                        {
                            child_warm.relative_position = Some(*child_pos);
                        }
                    }

                    // Compute scrollbar_info for this node (it's a child of a Flex/Grid
                    // container, so calculate_layout_for_subtree won't be called for it).
                    // Uses the unified compute_scrollbar_info_core path.
                    //
                    // content_width/height come from our own BFC/IFC overflow_size,
                    // which is already content-box relative — unlike Taffy's
                    // border-box-origin content_size.
                    let (scrollbar_info, _, _) = compute_taffy_scrollbar_info(
                        self.ctx,
                        self.tree,
                        node_idx,
                        final_width,
                        final_height,
                        content_width,
                        content_height,
                        ContentSizeOrigin::ContentBox,
                    );

                    // Store the border-box size and scrollbar_info on the node for display
                    // list generation
                    if let Some(node) = self.tree.get_mut(LayoutNodeId::new(node_idx)) {
                        node.used_size = Some(LogicalSize {
                            width: final_width,
                            height: final_height,
                        });
                    }
                    if let Some(warm) = self.tree.warm_mut(LayoutNodeId::new(node_idx)) {
                        warm.scrollbar_info = Some(scrollbar_info);
                        // Store the actual content size for scroll calculations
                        warm.overflow_content_size = Some(LogicalSize {
                            width: content_width,
                            height: content_height,
                        });
                    }
                } else if let Some(node) = self.tree.get_mut(LayoutNodeId::new(node_idx)) {
                    // A MEASURE: its children's positions, the scroll bars of a box
                    // this tall and the size are the answer to a question, not the
                    // node's layout - hand the size the last final layout left back
                    // (taken before the reset above) and write nothing else.
                    node.used_size = used_size_before_measure;
                }

                // Return the same size to Taffy for correct positioning
                LayoutOutput {
                    size: Size {
                        width: final_width,
                        height: final_height,
                    },
                    content_size: Size {
                        width: content_width,
                        height: content_height,
                    },
                    first_baselines: taffy::Point {
                        x: None,
                        y: output.baseline,
                    },
                    top_margin: taffy::CollapsibleMarginSet::ZERO,
                    bottom_margin: taffy::CollapsibleMarginSet::ZERO,
                    margins_can_collapse_through: false,
                }
            }
            Err(_e) => {
                // A measure leaves no size behind, as on the success path.
                if inputs.run_mode != RunMode::PerformLayout {
                    if let Some(node) = self.tree.get_mut(LayoutNodeId::new(node_idx)) {
                        node.used_size = used_size_before_measure;
                    }
                }
                // Fallback to intrinsic sizes if layout fails
                let intrinsic = self
                    .tree
                    .warm(LayoutNodeId::new(node_idx))
                    .and_then(|w| w.intrinsic_sizes)
                    .unwrap_or_default();

                let width = inputs
                    .known_dimensions
                    .width
                    .unwrap_or(intrinsic.max_content_width);
                let height = inputs
                    .known_dimensions
                    .height
                    .unwrap_or(intrinsic.max_content_height);

                LayoutOutput {
                    size: Size { width, height },
                    content_size: Size { width, height },
                    first_baselines: taffy::Point { x: None, y: None },
                    top_margin: taffy::CollapsibleMarginSet::ZERO,
                    bottom_margin: taffy::CollapsibleMarginSet::ZERO,
                    margins_can_collapse_through: false,
                }
            }
        }
    }
}

/// The second way of taffy's measurement cache for one node.
///
/// taffy's `Cache` keeps ONE measurement per slot class (nine classes: which
/// of width and height are known, and whether an unknown axis is asked at
/// min-content). A flex container measured twice in one pass with different
/// available main sizes - its basis at max-content and its automatic minimum
/// at min-content, as every flex item with a visible overflow is - asks each
/// of its items for its cross size at the main size the item got in THAT
/// run. An item whose size depends on that (anything holding wrapping lines)
/// is asked several keys of one class: each run evicts the other's entry,
/// and every pass misses them all, the item's whole subtree with it - and
/// the levels below repeat it with keys of their own. `AzWidgets`' page column
/// asked its form section `(None, 938)` and `(None, 906)`, the section's
/// descendants up to four keys of one class and up to seven in all per pass:
/// 173 of a switch-knob frame's 184 taffy misses and its 76 text re-flows.
///
/// Keeps the last `SPILL_ENTRIES` distinct measurements of such a node, of
/// any class, matched by taffy's own rule; a pass that asks a node no more
/// keys than that hits every one of them from the second pass on. It lives
/// in the node's `NodeCache` (which follows the node across passes) and is
/// allocated at the node's first eviction, beginning with the measurement
/// that was evicted and the one that evicted it. It is part of the taffy cache for
/// validity: never read while that cache is empty, dropped by the first
/// store after it was emptied (a dirty subtree, a restyle, a clone that
/// could not keep it all empty it).
#[derive(Debug, Clone, Default)]
pub struct TaffyMeasureSpill {
    /// A ring, oldest overwritten first.
    entries: [Option<SpilledMeasure>; SPILL_ENTRIES],
    next: usize,
}

/// How many measurements a [`TaffyMeasureSpill`] keeps: above the seven
/// distinct keys per pass the busiest `AzWidgets` node is asked.
const SPILL_ENTRIES: usize = 12;

/// One measurement in a [`TaffyMeasureSpill`]: the key taffy keys it by and
/// the outer size it answered.
#[derive(Debug, Clone, Copy)]
struct SpilledMeasure {
    known_dimensions: Size<Option<f32>>,
    available_space: Size<AvailableSpace>,
    size: Size<f32>,
}

impl SpilledMeasure {
    /// taffy's own rule for a measurement answering a query (`Cache::get`,
    /// `RunMode::ComputeSize`): a known axis matches the stored known value
    /// or the stored result; an unknown axis matches the stored available
    /// space.
    fn answers(&self, input: &LayoutInput) -> bool {
        let known = input.known_dimensions;
        let avail = input.available_space;
        (known.width == self.known_dimensions.width || known.width == Some(self.size.width))
            && (known.height == self.known_dimensions.height
                || known.height == Some(self.size.height))
            && (known.width.is_some() || self.available_space.width.is_roughly_equal(avail.width))
            && (known.height.is_some()
                || self.available_space.height.is_roughly_equal(avail.height))
    }

    fn same_key(&self, other: &Self) -> bool {
        self.known_dimensions == other.known_dimensions
            && self
                .available_space
                .width
                .is_roughly_equal(other.available_space.width)
            && self
                .available_space
                .height
                .is_roughly_equal(other.available_space.height)
    }
}

impl TaffyMeasureSpill {
    /// Any kept measurement that answers the query - taffy's `Cache::get`
    /// searches all its measurement slots the same way.
    fn get(&self, input: &LayoutInput) -> Option<Size<f32>> {
        self.entries
            .iter()
            .flatten()
            .find(|m| m.answers(input))
            .map(|m| m.size)
    }

    /// Record a measurement: the same key again is refreshed where it is, a
    /// new one overwrites the oldest.
    fn keep(&mut self, new: SpilledMeasure) {
        if let Some(same) = self.entries.iter_mut().flatten().find(|m| m.same_key(&new)) {
            *same = new;
            return;
        }
        self.entries[self.next] = Some(new);
        self.next = (self.next + 1) % SPILL_ENTRIES;
    }
}

/// The widths one flex row answered to width-only questions
/// (`TaffyBridge::compute_child_layout`): a parent asking for its min- or
/// max-content width, or for its width at a known height. Such a question
/// runs the row algorithm over every item with the items' heights stubbed,
/// and its answer stays out of taffy's own cache, whose key ignores the
/// axis: a both-axes query must never be served a width-only answer. Kept
/// here, keyed by what the question gives the row, the next ask of the same
/// question is a lookup - a ribbon group re-laid out by a tween asked each of
/// its button rows how wide it is on every frame. A flex column whose width
/// does not follow its height keeps its width-only answers here too.
///
/// Lives in the node's `NodeCache` (`taffy_width_only`) and is valid exactly
/// as long as the node's taffy cache: never read while that cache is empty,
/// dropped by the first store into it after it was emptied (a dirty subtree,
/// a restyle, a clone that could not keep its measurements all empty it).
#[derive(Debug, Clone, Copy, Default)]
pub struct TaffyWidthOnlyAnswers {
    /// A ring, oldest overwritten first.
    entries: [Option<WidthOnlyAnswer>; WIDTH_ONLY_ENTRIES],
    next: usize,
}

/// How many width-only answers a row keeps: its parent asks for its
/// max-content and min-content widths, and its width at a height or two.
const WIDTH_ONLY_ENTRIES: usize = 4;

/// One answer in a [`TaffyWidthOnlyAnswers`]: what the question gave the row
/// and the border-box width the row answered.
#[derive(Debug, Clone, Copy)]
struct WidthOnlyAnswer {
    known_height: Option<f32>,
    available_space: Size<AvailableSpace>,
    parent_width: Option<f32>,
    sizing_mode: taffy::SizingMode,
    width: f32,
}

impl WidthOnlyAnswer {
    /// taffy's rule for a measurement answering a query (`Cache::get`), for
    /// a question whose width is never known: the known height matches, an
    /// unknown height's available space matches, and so does the available
    /// width. The parent's width and the sizing mode match too: an item's
    /// percentage width resolves against the first, and the second says
    /// whether the row's own size styles count.
    ///
    /// `free_of_height`: the row answers its width alike at every height it
    /// is given (`cache::answers_its_width_alike_at_every_given_height`) - a
    /// row of ribbon groups stretched taller on every frame of the ribbon
    /// opening, a row of scroll containers whose bars come and go with their
    /// height. Its heights are no part of the question then.
    fn answers(&self, input: &LayoutInput, free_of_height: bool) -> bool {
        (free_of_height
            || (input.known_dimensions.height == self.known_height
                && (self.known_height.is_some()
                    || self
                        .available_space
                        .height
                        .is_roughly_equal(input.available_space.height))))
            && self
                .available_space
                .width
                .is_roughly_equal(input.available_space.width)
            && input.parent_size.width == self.parent_width
            && input.sizing_mode == self.sizing_mode
    }
}

impl TaffyWidthOnlyAnswers {
    /// The width kept for this question, if any (`free_of_height`: see
    /// [`WidthOnlyAnswer::answers`]).
    fn get(&self, input: &LayoutInput, free_of_height: bool) -> Option<f32> {
        self.entries
            .iter()
            .flatten()
            .find(|a| a.answers(input, free_of_height))
            .map(|a| a.width)
    }

    /// Record an answer: the same question again is refreshed where it is,
    /// a new one overwrites the oldest.
    fn store(&mut self, input: &LayoutInput, width: f32, free_of_height: bool) {
        let new = WidthOnlyAnswer {
            known_height: input.known_dimensions.height,
            available_space: input.available_space,
            parent_width: input.parent_size.width,
            sizing_mode: input.sizing_mode,
            width,
        };
        if let Some(same) = self
            .entries
            .iter_mut()
            .flatten()
            .find(|a| a.answers(input, free_of_height))
        {
            *same = new;
            return;
        }
        self.entries[self.next] = Some(new);
        self.next = (self.next + 1) % WIDTH_ONLY_ENTRIES;
    }
}

/// Whether `input` is a measure asked in a definite height with the node's
/// own height unknown - the questions [`TaffyBridge::measure_key`] keeps
/// under one height for a node free of the height it is given.
fn asked_in_a_definite_height(input: &LayoutInput) -> bool {
    input.run_mode == RunMode::ComputeSize
        && input.known_dimensions.height.is_none()
        && matches!(input.available_space.height, AvailableSpace::Definite(_))
}

/// The available height every such measure is kept under
/// ([`TaffyBridge::measure_key`]). Negative: no space a node is really given.
const ANY_GIVEN_HEIGHT: f32 = -1.0;

/// taffy's measurement slot class of a key (`Cache::compute_cache_slot`,
/// private there): 0 both axes known; 1 / 2 only the width, the height asked
/// at max-content-or-definite / min-content; 3 / 4 only the height, likewise
/// for the width; 5 - 8 neither, by which of the two are asked at
/// min-content.
fn measure_slot(
    known_dimensions: Size<Option<f32>>,
    available_space: Size<AvailableSpace>,
) -> usize {
    let min = |a: AvailableSpace| usize::from(a == AvailableSpace::MinContent);
    match (known_dimensions.width, known_dimensions.height) {
        (Some(_), Some(_)) => 0,
        (Some(_), None) => 1 + min(available_space.height),
        (None, Some(_)) => 3 + min(available_space.width),
        (None, None) => 5 + 2 * min(available_space.width) + min(available_space.height),
    }
}

impl<T: ParsedFontTrait> CacheTree for TaffyBridge<'_, '_, T> {
    fn cache_get(&self, node_id: taffy::NodeId, input: &LayoutInput) -> Option<LayoutOutput> {
        let node_idx: usize = node_id.into();
        // A final layout is memoised by its inputs, but its side effects are
        // not in the memo: a measure computed since then rewrote them. Serve
        // it only while the subtree still holds what it wrote
        // (`NodeCache::final_layout_current`), else lay it out again.
        if input.run_mode == RunMode::PerformLayout && !self.final_layout_current(node_idx) {
            drop(crate::probe::Probe::span("taffy_final_layout_stale"));
            return None;
        }
        let input = &self.measure_key(node_idx, input);
        let primary = &self.tree.warm(LayoutNodeId::new(node_idx))?.taffy_cache;
        let mut hit = primary.get(input);
        // A measurement taffy's one entry per slot class evicted lives on in
        // the node's second way (`TaffyMeasureSpill`). Never read past an
        // empty primary: everything in the spill then predates its clear.
        if hit.is_none() && input.run_mode == RunMode::ComputeSize && !primary.is_empty() {
            hit = self
                .ctx
                .cache_map
                .entries
                .get(node_idx)
                .and_then(|c| c.taffy_measure_spill.as_deref())
                .and_then(|spill| spill.get(input))
                .map(LayoutOutput::from_outer_size);
            if hit.is_some() {
                drop(crate::probe::Probe::span("taffy_cache_get_spill_hit"));
            }
        }
        drop(crate::probe::Probe::span(if hit.is_some() {
            "taffy_cache_get_hit"
        } else {
            "taffy_cache_get_miss"
        }));
        // AZ_TAFFY_DEBUG: one line per lookup with the full taffy cache key.
        // Diffing two passes' lines for the same node names WHICH component
        // (known_dimensions / available_space / run_mode) moved and broke
        // the key — aggregates can't tell that.
        if self.ctx.settings().trace_taffy {
            eprintln!(
                "[taffy] {} n{} kd=({:?},{:?}) avail=({:?},{:?}) mode={:?}",
                if hit.is_some() { "HIT " } else { "MISS" },
                node_idx,
                input.known_dimensions.width,
                input.known_dimensions.height,
                input.available_space.width,
                input.available_space.height,
                input.run_mode,
            );
        }
        hit
    }

    fn cache_store(
        &mut self,
        node_id: taffy::NodeId,
        input: &LayoutInput,
        layout_output: LayoutOutput,
    ) {
        let node_idx: usize = node_id.into();
        // Inside a journaled measure the nodes below are put back as they
        // were: what they answer meanwhile is stored again afterwards.
        if input.run_mode == RunMode::ComputeSize {
            if let Some(kept) = self.ctx.pass_memo.taffy.measure_journal.as_mut() {
                kept.push(KeptMeasure::Stored {
                    node_idx,
                    input: *input,
                    output: layout_output,
                });
            }
        }
        // Decide what the key reads, so the answer is stored under the key
        // the next `cache_get` looks for.
        if asked_in_a_definite_height(input) {
            self.lays_out_alike_at_every_given_height(node_idx);
        }
        let input = &self.measure_key(node_idx, input);
        let mut primary_was_empty = true;
        if let Some(warm) = self.tree.warm_mut(LayoutNodeId::new(node_idx)) {
            primary_was_empty = warm.taffy_cache.is_empty();
            warm.taffy_cache.store(input, layout_output);
        }
        let width_only_fresh = self.width_only_fresh.contains(&node_idx);
        let Some(cache) = self.ctx.cache_map.entries.get_mut(node_idx) else {
            return;
        };
        // The first store after the primary was emptied: whatever the second
        // way and the width-only answers hold was measured before that clear
        // - but for the width-only answers this bridge started while the
        // primary was empty (`width_only_fresh`), which were all given after
        // it: they stay, and the row's parent finds them at its next run.
        if primary_was_empty {
            cache.taffy_measure_spill = None;
            cache.taffy_slots_stored = 0;
            if !width_only_fresh {
                cache.taffy_width_only = None;
            }
        }
        if input.run_mode != RunMode::ComputeSize {
            return;
        }
        // A store is only ever made after a miss, so a second store into a
        // slot class is an eviction: from then on this node keeps a second
        // way for every measurement it stores.
        let slot = measure_slot(input.known_dimensions, input.available_space);
        let bit = 1u16 << slot;
        let evicts = cache.taffy_slots_stored & bit != 0 && cache.taffy_measure_spill.is_none();
        let has_second_way = cache.taffy_measure_spill.is_some();
        cache.taffy_slots_stored |= bit;
        let measured = SpilledMeasure {
            known_dimensions: input.known_dimensions,
            available_space: input.available_space,
            size: layout_output.size,
        };
        if !evicts && !has_second_way {
            // The class holds this measurement until its next store: the
            // pass remembers it for the second way that store makes.
            self.ctx
                .pass_memo
                .taffy
                .last_measures
                .insert((node_idx, slot), measured);
            return;
        }
        // The measurement an eviction evicts goes into the second way it
        // makes, where this pass stored it itself (`last_measures`: it was in
        // the primary until the store above). The second way began with the
        // evicting measurement alone: the first key of the class was in
        // neither cache, and its next ask computed it a second time.
        let evicted = if evicts {
            self.ctx
                .pass_memo
                .taffy
                .last_measures
                .remove(&(node_idx, slot))
        } else {
            None
        };
        let Some(cache) = self.ctx.cache_map.entries.get_mut(node_idx) else {
            return;
        };
        let spill = cache.taffy_measure_spill.get_or_insert_with(Box::default);
        if let Some(evicted) = evicted {
            spill.keep(evicted);
        }
        spill.keep(measured);
    }

    fn cache_clear(&mut self, node_id: taffy::NodeId) {
        drop(crate::probe::Probe::span("taffy_cache_clear"));
        let node_idx: usize = node_id.into();
        if let Some(warm) = self.tree.warm_mut(LayoutNodeId::new(node_idx)) {
            warm.taffy_cache.clear();
            warm.measured_content_sizes = (None, None);
        }
        // What this bridge kept for the node was answered before this clear.
        self.width_only_fresh.remove(&node_idx);
        // The node's memo is gone: a write that stays.
        self.note_unrestored_write();
    }
}

impl<T: ParsedFontTrait> LayoutFlexboxContainer for TaffyBridge<'_, '_, T> {
    type FlexboxContainerStyle<'c>
        = &'c Style
    where
        Self: 'c;
    type FlexboxItemStyle<'c>
        = &'c Style
    where
        Self: 'c;

    fn get_flexbox_container_style(
        &self,
        node_id: taffy::NodeId,
    ) -> Self::FlexboxContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_flexbox_child_style(&self, child_node_id: taffy::NodeId) -> Self::FlexboxItemStyle<'_> {
        let style = self.get_core_container_style(child_node_id);
        let node_idx: usize = child_node_id.into();
        let clips = |overflow: taffy::Overflow| match overflow {
            taffy::Overflow::Hidden | taffy::Overflow::Scroll => true,
            taffy::Overflow::Visible | taffy::Overflow::Clip => false,
        };
        if style.flex_basis != Dimension::auto()
            && (clips(style.overflow.x) || clips(style.overflow.y))
            && self
                .width_only_row_around(node_idx)
                .is_some_and(|row| row.room == AvailableSpace::MaxContent)
        {
            let dom_id = self.tree.get(LayoutNodeId::new(node_idx)).and_then(|n| n.dom_node_id);
            return self.counted_style(dom_id, style);
        }
        style
    }
}

impl<T: ParsedFontTrait> LayoutGridContainer for TaffyBridge<'_, '_, T> {
    type GridContainerStyle<'c>
        = &'c Style
    where
        Self: 'c;
    type GridItemStyle<'c>
        = &'c Style
    where
        Self: 'c;

    fn get_grid_container_style(&self, node_id: taffy::NodeId) -> Self::GridContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_grid_child_style(&self, child_node_id: taffy::NodeId) -> Self::GridItemStyle<'_> {
        self.get_core_container_style(child_node_id)
    }
}

// --- Conversion Functions ---

#[allow(clippy::match_same_arms)]
// enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that can't
// merge)
#[allow(clippy::vec_box)] // calc_storage Box gives stable addresses for taffy calc() pointers
fn from_layout_width(
    val: LayoutWidth,
    calc_storage: &std::cell::RefCell<Vec<Box<CalcResolveContext>>>,
    em_size: f32,
    rem_size: f32,
) -> Dimension {
    match val {
        LayoutWidth::Auto => Dimension::auto(),
        LayoutWidth::Px(px) => pixel_value_to_pixels_ctx(&px, em_size, rem_size).map_or_else(
            || {
                large_percent(&px, calc_storage, em_size, rem_size)
                    .or_else(|| percent_factor(&px).map(Dimension::percent))
                    .unwrap_or_else(Dimension::auto)
            },
            Dimension::length,
        ),
        LayoutWidth::MinContent | LayoutWidth::MaxContent | LayoutWidth::FitContent(_) => {
            Dimension::auto()
        }
        LayoutWidth::Calc(items) => {
            store_calc_and_make_dimension(items, calc_storage, em_size, rem_size)
        }
    }
}

#[allow(clippy::match_same_arms)]
// enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that can't
// merge)
#[allow(clippy::vec_box)] // calc_storage Box gives stable addresses for taffy calc() pointers
fn from_layout_height(
    val: LayoutHeight,
    calc_storage: &std::cell::RefCell<Vec<Box<CalcResolveContext>>>,
    em_size: f32,
    rem_size: f32,
) -> Dimension {
    match val {
        LayoutHeight::Auto => Dimension::auto(),
        LayoutHeight::Px(px) => pixel_value_to_pixels_ctx(&px, em_size, rem_size).map_or_else(
            || {
                large_percent(&px, calc_storage, em_size, rem_size)
                    .or_else(|| percent_factor(&px).map(Dimension::percent))
                    .unwrap_or_else(Dimension::auto)
            },
            Dimension::length,
        ),
        LayoutHeight::MinContent | LayoutHeight::MaxContent | LayoutHeight::FitContent(_) => {
            Dimension::auto()
        }
        LayoutHeight::Calc(items) => {
            store_calc_and_make_dimension(items, calc_storage, em_size, rem_size)
        }
    }
}

/// Stores the calc AST + font-size context in heap-pinned storage and returns
/// a `Dimension::calc(ptr)` with a stable pointer to the `CalcResolveContext`.
///
/// The `Box` ensures the address doesn't move when the outer `Vec` reallocates.
/// The `RefCell<Vec<…>>` keeps all boxes alive for the layout pass duration.
#[allow(clippy::vec_box)] // calc_storage Box gives stable addresses for taffy calc() pointers
fn store_calc_and_make_dimension(
    items: CalcAstItemVec,
    storage: &std::cell::RefCell<Vec<Box<CalcResolveContext>>>,
    em_size: f32,
    rem_size: f32,
) -> Dimension {
    let boxed = Box::new(CalcResolveContext {
        items,
        em_size,
        rem_size,
    });
    let ptr: *const CalcResolveContext = &raw const *boxed;
    storage.borrow_mut().push(boxed);
    // SAFETY: Box gives ≥8-byte-aligned heap pointer; taffy masks low 3 bits.
    Dimension::calc(ptr.cast::<()>())
}

#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
const fn from_layout_position(val: LayoutPosition) -> Position {
    match val {
        LayoutPosition::Static => Position::Relative, // Taffy treats Static as Relative
        LayoutPosition::Relative => Position::Relative,
        LayoutPosition::Absolute => Position::Absolute,
        LayoutPosition::Fixed => Position::Absolute, // Taffy doesn't distinguish Fixed
        LayoutPosition::Sticky => Position::Relative, // Sticky = Relative for Taffy
    }
}

#[cfg(test)]
#[allow(
    clippy::float_cmp,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]
mod autotest_generated {
    use azul_css::props::layout::{
        dimensions::CalcAstItem,
        grid::{
            GridLine as AzGridLine, GridMinMax, GridPlacement as AzGridPlacement,
            GridTrackSizingVec, LayoutJustifyItems, NamedGridLine,
        },
        LayoutOverflow,
    };

    use super::*;

    // ==================================================================
    // Fixtures
    // ==================================================================

    fn track_vec(v: Vec<GridTrackSizing>) -> GridTrackSizingVec {
        GridTrackSizingVec::from_vec(v)
    }

    fn template(v: Vec<GridTrackSizing>) -> GridTemplate {
        GridTemplate {
            tracks: track_vec(v),
        }
    }

    fn auto_tracks(v: Vec<GridTrackSizing>) -> GridAutoTracks {
        GridAutoTracks {
            tracks: track_vec(v),
        }
    }

    /// The absolute metrics `pixel_value_to_pixels_fallback` can resolve.
    const ABSOLUTE_METRICS: [SizeMetric; 7] = [
        SizeMetric::Px,
        SizeMetric::Pt,
        SizeMetric::In,
        SizeMetric::Cm,
        SizeMetric::Mm,
        SizeMetric::Em,
        SizeMetric::Rem,
    ];

    /// The metrics that need a resolution context this function does not have.
    const CONTEXTUAL_METRICS: [SizeMetric; 5] = [
        SizeMetric::Percent,
        SizeMetric::Vw,
        SizeMetric::Vh,
        SizeMetric::Vmin,
        SizeMetric::Vmax,
    ];

    fn approx(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-3,
            "expected ~{expected}, got {actual}"
        );
    }

    // ==================================================================
    // pixel_value_to_pixels_fallback — numeric
    // ==================================================================

    #[test]
    fn pixel_value_to_pixels_fallback_is_zero_at_zero_for_every_absolute_metric() {
        for m in ABSOLUTE_METRICS {
            assert_eq!(
                pixel_value_to_pixels_fallback(&PixelValue::from_metric(m, 0.0)),
                Some(0.0),
                "{m:?}"
            );
        }
    }

    #[test]
    fn pixel_value_to_pixels_fallback_converts_each_absolute_unit_to_css_px() {
        assert_eq!(
            pixel_value_to_pixels_fallback(&PixelValue::px(10.5)),
            Some(10.5)
        );
        assert_eq!(
            pixel_value_to_pixels_fallback(&PixelValue::inch(1.0)),
            Some(96.0)
        );
        assert_eq!(
            pixel_value_to_pixels_fallback(&PixelValue::em(2.0)),
            Some(2.0 * DEFAULT_FONT_SIZE)
        );
        assert_eq!(
            pixel_value_to_pixels_fallback(&PixelValue::rem(2.0)),
            Some(2.0 * DEFAULT_FONT_SIZE)
        );
        approx(
            pixel_value_to_pixels_fallback(&PixelValue::pt(72.0)).unwrap(),
            96.0,
        );
        approx(
            pixel_value_to_pixels_fallback(&PixelValue::cm(2.54)).unwrap(),
            96.0,
        );
        approx(
            pixel_value_to_pixels_fallback(&PixelValue::mm(25.4)).unwrap(),
            96.0,
        );
        // PT_TO_PX is the documented factor — 1pt = 96/72 px.
        approx(
            pixel_value_to_pixels_fallback(&PixelValue::pt(1.0)).unwrap(),
            PT_TO_PX,
        );
    }

    #[test]
    fn pixel_value_to_pixels_fallback_keeps_the_sign_of_negative_lengths() {
        for m in ABSOLUTE_METRICS {
            let out = pixel_value_to_pixels_fallback(&PixelValue::from_metric(m, -4.0))
                .expect("absolute metric resolves");
            assert!(out < 0.0, "{m:?} produced {out} for -4");
        }
    }

    #[test]
    fn pixel_value_to_pixels_fallback_returns_none_for_context_dependent_metrics() {
        for m in CONTEXTUAL_METRICS {
            assert_eq!(
                pixel_value_to_pixels_fallback(&PixelValue::from_metric(m, 50.0)),
                None,
                "{m:?} must not be resolved without a containing block / viewport"
            );
        }
    }

    #[test]
    fn pixel_value_to_pixels_fallback_sanitises_nan_and_infinite_inputs() {
        // `FloatValue` stores `f32 * 1000` in an `isize` via an `as` cast, which
        // saturates: NaN → 0, ±inf → isize::MIN/MAX. So no NaN and no infinity can
        // reach the layout through a PixelValue, whatever the caller passes in.
        assert_eq!(
            pixel_value_to_pixels_fallback(&PixelValue::px(f32::NAN)),
            Some(0.0),
            "NaN must be flattened to 0, not propagated"
        );

        let pos =
            pixel_value_to_pixels_fallback(&PixelValue::px(f32::INFINITY)).expect("px resolves");
        assert!(pos.is_finite() && pos > 0.0, "+inf px became {pos}");

        let neg = pixel_value_to_pixels_fallback(&PixelValue::px(f32::NEG_INFINITY))
            .expect("px resolves");
        assert!(neg.is_finite() && neg < 0.0, "-inf px became {neg}");
    }

    #[test]
    fn pixel_value_to_pixels_fallback_stays_finite_at_the_f32_extremes() {
        for v in [f32::MAX, f32::MIN, f32::MIN_POSITIVE, -f32::MIN_POSITIVE] {
            for m in ABSOLUTE_METRICS {
                let out = pixel_value_to_pixels_fallback(&PixelValue::from_metric(m, v))
                    .expect("absolute metric resolves");
                assert!(out.is_finite(), "{m:?} at {v} overflowed to {out}");
            }
        }
    }

    // ==================================================================
    // minmax + translate_track
    // ==================================================================

    #[test]
    fn minmax_puts_the_arguments_where_it_says_it_does() {
        let t = minmax(
            MinTrackSizingFunction::length(1.0),
            MaxTrackSizingFunction::fr(2.0),
        );
        assert_eq!(t.min, MinTrackSizingFunction::length(1.0));
        assert_eq!(t.max, MaxTrackSizingFunction::fr(2.0));
    }

    #[test]
    fn translate_track_maps_the_intrinsic_keywords() {
        assert_eq!(
            translate_track(&GridTrackSizing::MinContent),
            minmax(
                MinTrackSizingFunction::min_content(),
                MaxTrackSizingFunction::min_content()
            )
        );
        assert_eq!(
            translate_track(&GridTrackSizing::MaxContent),
            minmax(
                MinTrackSizingFunction::max_content(),
                MaxTrackSizingFunction::max_content()
            )
        );
        // `auto` is minmax(min-content, max-content) per CSS Grid §7.2.
        assert_eq!(
            translate_track(&GridTrackSizing::Auto),
            minmax(
                MinTrackSizingFunction::min_content(),
                MaxTrackSizingFunction::max_content()
            )
        );
    }

    #[test]
    fn translate_track_resolves_fixed_tracks_through_the_absolute_unit_table() {
        assert_eq!(
            translate_track(&GridTrackSizing::Fixed(PixelValue::px(120.0))),
            minmax(
                MinTrackSizingFunction::length(120.0),
                MaxTrackSizingFunction::length(120.0)
            )
        );
        assert_eq!(
            translate_track(&GridTrackSizing::Fixed(PixelValue::em(2.0))),
            minmax(
                MinTrackSizingFunction::length(32.0),
                MaxTrackSizingFunction::length(32.0)
            )
        );
        assert_eq!(
            translate_track(&GridTrackSizing::FitContent(PixelValue::px(50.0))),
            minmax(
                MinTrackSizingFunction::length(50.0),
                MaxTrackSizingFunction::max_content()
            )
        );
    }

    #[test]
    fn translate_track_collapses_unresolvable_track_units_to_zero_px() {
        // % / vw / vh cannot be expressed as a taffy track sizing fn here, and the
        // `.unwrap_or(0.0)` inside translate_track turns them into a 0px track
        // rather than dropping the track. Locking the (lossy) behaviour in.
        for m in CONTEXTUAL_METRICS {
            let pv = PixelValue::from_metric(m, 50.0);
            assert_eq!(
                translate_track(&GridTrackSizing::Fixed(pv)),
                minmax(
                    MinTrackSizingFunction::length(0.0),
                    MaxTrackSizingFunction::length(0.0)
                ),
                "{m:?}"
            );
            assert_eq!(
                translate_track(&GridTrackSizing::FitContent(pv)),
                minmax(
                    MinTrackSizingFunction::length(0.0),
                    MaxTrackSizingFunction::max_content()
                ),
                "{m:?}"
            );
        }
    }

    #[test]
    fn translate_track_divides_fr_by_the_hundredfold_scaling_factor() {
        assert_eq!(
            translate_track(&GridTrackSizing::Fr(100)),
            minmax(
                MinTrackSizingFunction::auto(),
                MaxTrackSizingFunction::fr(1.0)
            )
        );
        assert_eq!(
            translate_track(&GridTrackSizing::Fr(50)),
            minmax(
                MinTrackSizingFunction::auto(),
                MaxTrackSizingFunction::fr(0.5)
            )
        );
        assert_eq!(
            translate_track(&GridTrackSizing::Fr(0)),
            minmax(
                MinTrackSizingFunction::auto(),
                MaxTrackSizingFunction::fr(0.0)
            )
        );
    }

    #[test]
    fn translate_track_does_not_overflow_at_the_fr_integer_bounds() {
        for fr in [i32::MIN, i32::MIN + 1, -100, i32::MAX, i32::MAX - 1] {
            let t = translate_track(&GridTrackSizing::Fr(fr));
            let v = t.max.into_raw().value();
            assert!(v.is_finite(), "Fr({fr}) produced a non-finite fr: {v}");
            assert_eq!(v, fr as f32 / 100.0, "Fr({fr})");
        }
    }

    #[test]
    fn translate_track_minmax_takes_the_min_of_the_min_and_the_max_of_the_max() {
        let t = GridTrackSizing::MinMax(GridMinMax::new(
            GridTrackSizing::Fixed(PixelValue::px(10.0)),
            GridTrackSizing::Fr(200),
        ));
        assert_eq!(
            translate_track(&t),
            minmax(
                MinTrackSizingFunction::length(10.0),
                MaxTrackSizingFunction::fr(2.0)
            )
        );

        // The *other* halves are discarded: only minmax_box.min.min and
        // minmax_box.max.max survive the translation.
        let t = GridTrackSizing::MinMax(GridMinMax::new(
            GridTrackSizing::MaxContent,
            GridTrackSizing::MinContent,
        ));
        assert_eq!(
            translate_track(&t),
            minmax(
                MinTrackSizingFunction::max_content(),
                MaxTrackSizingFunction::min_content()
            )
        );
    }

    #[test]
    fn translate_track_terminates_on_a_left_nested_minmax_chain() {
        // Nesting only on the `min` side keeps the recursion linear.
        let mut t = GridTrackSizing::Fixed(PixelValue::px(7.0));
        for _ in 0..64 {
            t = GridTrackSizing::MinMax(GridMinMax::new(t, GridTrackSizing::MaxContent));
        }
        assert_eq!(
            translate_track(&t),
            minmax(
                MinTrackSizingFunction::length(7.0),
                MaxTrackSizingFunction::max_content()
            )
        );
    }

    #[test]
    fn translate_track_terminates_on_a_doubly_nested_minmax_chain() {
        // NOTE: translate_track calls itself on BOTH halves of a MinMax, so a
        // minmax nested on both sides costs O(2^depth). CSS grammar forbids
        // minmax() inside minmax(), so the parser can't reach this — but the type
        // can express it. Depth 10 = ~1k calls; it must still terminate and pick
        // the leaf on each side.
        let mut t = GridTrackSizing::Fixed(PixelValue::px(3.0));
        for _ in 0..10 {
            t = GridTrackSizing::MinMax(GridMinMax::new(t.clone(), t));
        }
        assert_eq!(
            translate_track(&t),
            minmax(
                MinTrackSizingFunction::length(3.0),
                MaxTrackSizingFunction::length(3.0)
            )
        );
    }

    // ==================================================================
    // grid-template-* / grid-auto-* → taffy
    // ==================================================================

    #[test]
    fn grid_templates_are_empty_for_every_non_exact_css_value() {
        for v in [
            CssPropertyValue::None,
            CssPropertyValue::Inherit,
            CssPropertyValue::Revert,
            CssPropertyValue::Unset,
            CssPropertyValue::Auto,
            CssPropertyValue::Initial,
        ] {
            assert!(grid_template_rows_to_taffy(v.clone()).is_empty(), "{v:?}");
            assert!(grid_template_columns_to_taffy(v).is_empty());
        }
        assert!(
            grid_template_rows_to_taffy(CssPropertyValue::Exact(template(Vec::new()))).is_empty()
        );
    }

    #[test]
    fn grid_auto_tracks_are_empty_for_every_non_exact_css_value() {
        for v in [
            CssPropertyValue::None,
            CssPropertyValue::Inherit,
            CssPropertyValue::Revert,
            CssPropertyValue::Unset,
            CssPropertyValue::Auto,
            CssPropertyValue::Initial,
        ] {
            assert!(grid_auto_rows_to_taffy(v.clone()).is_empty(), "{v:?}");
            assert!(grid_auto_columns_to_taffy(v).is_empty());
        }
    }

    #[test]
    fn grid_template_rows_and_columns_translate_each_track_in_order() {
        let t = template(vec![
            GridTrackSizing::Fr(100),
            GridTrackSizing::Fixed(PixelValue::px(20.0)),
            GridTrackSizing::Auto,
        ]);
        let rows = grid_template_rows_to_taffy(CssPropertyValue::Exact(t.clone()));
        let cols = grid_template_columns_to_taffy(CssPropertyValue::Exact(t));

        assert_eq!(rows.len(), 3);
        assert_eq!(rows, cols, "rows and columns share one translation path");
        assert_eq!(
            rows[0],
            GridTemplateComponent::Single(minmax(
                MinTrackSizingFunction::auto(),
                MaxTrackSizingFunction::fr(1.0)
            ))
        );
        assert_eq!(
            rows[1],
            GridTemplateComponent::Single(minmax(
                MinTrackSizingFunction::length(20.0),
                MaxTrackSizingFunction::length(20.0)
            ))
        );
        assert_eq!(
            rows[2],
            GridTemplateComponent::Single(minmax(
                MinTrackSizingFunction::min_content(),
                MaxTrackSizingFunction::max_content()
            ))
        );
    }

    #[test]
    fn grid_auto_rows_and_columns_agree_on_every_track() {
        let tracks = vec![
            GridTrackSizing::Fr(250),
            GridTrackSizing::MinContent,
            GridTrackSizing::FitContent(PixelValue::px(9.0)),
            GridTrackSizing::MinMax(GridMinMax::new(
                GridTrackSizing::Fixed(PixelValue::px(1.0)),
                GridTrackSizing::MaxContent,
            )),
        ];
        let rows = grid_auto_rows_to_taffy(CssPropertyValue::Exact(auto_tracks(tracks.clone())));
        let cols = grid_auto_columns_to_taffy(CssPropertyValue::Exact(auto_tracks(tracks.clone())));

        assert_eq!(rows.len(), tracks.len());
        // grid_auto_rows_to_taffy rebuilds the MinMax by calling translate_track
        // twice; it must land on exactly the same value as the single-call path.
        assert_eq!(rows, cols);
        for (i, track) in tracks.iter().enumerate() {
            assert_eq!(rows[i], translate_track(track), "track #{i}");
        }
    }

    #[test]
    fn grid_templates_handle_a_very_long_track_list() {
        let tracks: Vec<GridTrackSizing> = (0..2048).map(GridTrackSizing::Fr).collect();
        let out = grid_template_columns_to_taffy(CssPropertyValue::Exact(template(tracks)));
        assert_eq!(out.len(), 2048);
        assert_eq!(
            out[2047],
            GridTemplateComponent::Single(minmax(
                MinTrackSizingFunction::auto(),
                MaxTrackSizingFunction::fr(20.47)
            ))
        );
    }

    // ==================================================================
    // decode_compact_grid_line — numeric
    // ==================================================================

    #[test]
    fn decode_compact_grid_line_maps_both_sentinels_to_auto() {
        assert_eq!(
            decode_compact_grid_line(azul_css::compact_cache::I16_AUTO),
            GridPlacement::<String>::Auto
        );
        assert_eq!(
            decode_compact_grid_line(azul_css::compact_cache::I16_SENTINEL),
            GridPlacement::<String>::Auto
        );
        // i16::MAX *is* the sentinel, so the top of the range is Auto, not a line.
        assert_eq!(
            decode_compact_grid_line(i16::MAX),
            GridPlacement::<String>::Auto
        );
    }

    #[test]
    fn decode_compact_grid_line_zero_is_line_zero_not_auto() {
        assert_eq!(
            decode_compact_grid_line(0),
            GridPlacement::<String>::from_line_index(0)
        );
    }

    #[test]
    fn decode_compact_grid_line_positive_is_a_line_and_negative_is_a_span() {
        assert_eq!(
            decode_compact_grid_line(3),
            GridPlacement::<String>::from_line_index(3)
        );
        assert_eq!(
            decode_compact_grid_line(32_765),
            GridPlacement::<String>::from_line_index(32_765),
            "the largest value below I16_SENTINEL_THRESHOLD is still a line"
        );
        assert_eq!(
            decode_compact_grid_line(-1),
            GridPlacement::<String>::from_span(1)
        );
        assert_eq!(
            decode_compact_grid_line(-4),
            GridPlacement::<String>::from_span(4)
        );
        assert_eq!(
            decode_compact_grid_line(-32_767),
            GridPlacement::<String>::from_span(32_767)
        );
    }

    #[test]
    fn decode_compact_grid_line_at_i16_min_overflows_the_negation() {
        // `(-v) as u16` on i16::MIN: -(-32768) is not representable in i16.
        // Debug builds panic ("attempt to negate with overflow"); release wraps
        // back to i16::MIN, whose bit pattern as u16 is 32768. Neither is a
        // sensible span. Accept both so the test is profile-independent, and see
        // the report: this input should be rejected (or the negation widened to
        // i32) inside decode_compact_grid_line.
        let decoded = std::panic::catch_unwind(|| decode_compact_grid_line(i16::MIN));
        match decoded {
            Err(_) => { /* debug: overflow panic */ }
            Ok(p) => assert_eq!(
                p,
                GridPlacement::<String>::from_span(32_768),
                "release build: the negation wraps"
            ),
        }
    }

    // ==================================================================
    // grid_line_to_taffy / grid_placement_to_taffy
    // ==================================================================

    #[test]
    fn grid_line_to_taffy_maps_auto_lines_and_spans() {
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Auto),
            GridPlacement::<String>::Auto
        );
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Line(0)),
            GridPlacement::<String>::from_line_index(0)
        );
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Line(4)),
            GridPlacement::<String>::from_line_index(4)
        );
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Line(-2)),
            GridPlacement::<String>::from_line_index(-2),
            "negative lines count from the end of the explicit grid"
        );
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Span(3)),
            GridPlacement::<String>::from_span(3)
        );
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Span(0)),
            GridPlacement::<String>::from_span(0)
        );
    }

    #[test]
    fn grid_line_to_taffy_truncates_out_of_range_line_numbers_instead_of_clamping() {
        // azul stores grid lines as i32, taffy as i16 — the `as i16` cast wraps.
        // A `grid-column: 70000` therefore silently becomes line 4464 rather than
        // being clamped to i16::MAX. Documented here; see the report.
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Line(70_000)),
            GridPlacement::<String>::from_line_index(70_000_i32 as i16)
        );
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Line(i32::MAX)),
            GridPlacement::<String>::from_line_index(-1),
            "i32::MAX wraps to line -1 — the far end of the grid"
        );
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Line(i32::MIN)),
            GridPlacement::<String>::from_line_index(0)
        );
    }

    #[test]
    fn grid_line_to_taffy_wraps_out_of_range_and_negative_spans() {
        // `span -1` is not valid CSS, but the i32 → u16 cast turns it into the
        // largest possible span rather than rejecting it.
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Span(-1)),
            GridPlacement::<String>::from_span(u16::MAX)
        );
        // `span 65536` wraps to `span 0`.
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Span(65_536)),
            GridPlacement::<String>::from_span(0)
        );
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Span(i32::MIN)),
            GridPlacement::<String>::from_span(0)
        );
    }

    #[test]
    fn grid_line_to_taffy_named_lines_keep_their_name_and_split_on_the_span_count() {
        let named = |name: &str, span: i32| {
            AzGridLine::Named(NamedGridLine {
                grid_line_name: name.into(),
                span_count: span,
            })
        };

        assert_eq!(
            grid_line_to_taffy(&named("sidebar", 0)),
            GridPlacement::NamedLine("sidebar".to_string(), 0)
        );
        assert_eq!(
            grid_line_to_taffy(&named("sidebar", 2)),
            GridPlacement::NamedSpan("sidebar".to_string(), 2)
        );
        // A negative span_count is not > 0, so it falls back to a named *line*.
        assert_eq!(
            grid_line_to_taffy(&named("sidebar", -5)),
            GridPlacement::NamedLine("sidebar".to_string(), 0)
        );
        // Empty and non-ASCII names must survive the AzString → String hop.
        assert_eq!(
            grid_line_to_taffy(&named("", 0)),
            GridPlacement::NamedLine(String::new(), 0)
        );
        assert_eq!(
            grid_line_to_taffy(&named("行 🎉 col", 1)),
            GridPlacement::NamedSpan("行 🎉 col".to_string(), 1)
        );
    }

    #[test]
    fn grid_line_to_taffy_named_span_count_wraps_at_u16() {
        assert_eq!(
            grid_line_to_taffy(&AzGridLine::Named(NamedGridLine {
                grid_line_name: "x".into(),
                span_count: 65_536,
            })),
            GridPlacement::NamedSpan("x".to_string(), 0),
            "span_count 65536 wraps to a 0-track named span"
        );
    }

    #[test]
    fn grid_placement_to_taffy_does_not_swap_start_and_end() {
        let p = AzGridPlacement {
            grid_start: AzGridLine::Line(2),
            grid_end: AzGridLine::Span(3),
        };
        let out = grid_placement_to_taffy(&p);
        assert_eq!(out.start, GridPlacement::<String>::from_line_index(2));
        assert_eq!(out.end, GridPlacement::<String>::from_span(3));

        let both_auto = AzGridPlacement {
            grid_start: AzGridLine::Auto,
            grid_end: AzGridLine::Auto,
        };
        let out = grid_placement_to_taffy(&both_auto);
        assert_eq!(out.start, GridPlacement::<String>::Auto);
        assert_eq!(out.end, GridPlacement::<String>::Auto);
    }

    // ==================================================================
    // enum → taffy mapping tables
    // ==================================================================

    #[test]
    fn layout_display_to_taffy_maps_flex_and_grid_and_folds_the_rest_into_block() {
        assert_eq!(
            layout_display_to_taffy(CssPropertyValue::Exact(LayoutDisplay::None)),
            Display::None
        );
        for d in [LayoutDisplay::Flex, LayoutDisplay::InlineFlex] {
            assert_eq!(
                layout_display_to_taffy(CssPropertyValue::Exact(d)),
                Display::Flex,
                "{d:?}"
            );
        }
        for d in [LayoutDisplay::Grid, LayoutDisplay::InlineGrid] {
            assert_eq!(
                layout_display_to_taffy(CssPropertyValue::Exact(d)),
                Display::Grid,
                "{d:?}"
            );
        }
        // Everything else — including `contents`, `table*` and `list-item` — is
        // handed to taffy as a plain block box.
        for d in [
            LayoutDisplay::Block,
            LayoutDisplay::Inline,
            LayoutDisplay::InlineBlock,
            LayoutDisplay::Table,
            LayoutDisplay::TableCell,
            LayoutDisplay::TableRow,
            LayoutDisplay::FlowRoot,
            LayoutDisplay::ListItem,
            LayoutDisplay::Contents,
        ] {
            assert_eq!(
                layout_display_to_taffy(CssPropertyValue::Exact(d)),
                Display::Block,
                "{d:?}"
            );
        }
    }

    #[test]
    fn layout_display_to_taffy_distinguishes_css_wide_none_from_display_none() {
        // `CssPropertyValue::None` means "the property is absent", NOT `display: none`.
        // It must fall back to the initial value (block), or nothing would render.
        assert_eq!(
            layout_display_to_taffy(CssPropertyValue::None),
            Display::Block
        );
        assert_eq!(
            layout_display_to_taffy(CssPropertyValue::Inherit),
            Display::Block
        );
        assert_eq!(
            layout_display_to_taffy(CssPropertyValue::Auto),
            Display::Block
        );
        assert_eq!(
            layout_display_to_taffy(CssPropertyValue::Exact(LayoutDisplay::None)),
            Display::None,
            "…but an explicit `display: none` still means none"
        );
    }

    #[test]
    fn layout_position_to_taffy_and_from_layout_position_agree_on_every_variant() {
        let all = [
            LayoutPosition::Static,
            LayoutPosition::Relative,
            LayoutPosition::Absolute,
            LayoutPosition::Fixed,
            LayoutPosition::Sticky,
        ];
        for p in all {
            assert_eq!(
                layout_position_to_taffy(CssPropertyValue::Exact(p)),
                from_layout_position(p),
                "the two position paths disagree on {p:?}"
            );
        }
        assert_eq!(
            from_layout_position(LayoutPosition::Static),
            Position::Relative
        );
        assert_eq!(
            from_layout_position(LayoutPosition::Relative),
            Position::Relative
        );
        assert_eq!(
            from_layout_position(LayoutPosition::Sticky),
            Position::Relative
        );
        assert_eq!(
            from_layout_position(LayoutPosition::Absolute),
            Position::Absolute
        );
        assert_eq!(
            from_layout_position(LayoutPosition::Fixed),
            Position::Absolute
        );
        // Absent property → `static` → relative.
        assert_eq!(
            layout_position_to_taffy(CssPropertyValue::None),
            Position::Relative
        );
        assert_eq!(
            layout_position_to_taffy(CssPropertyValue::Inherit),
            Position::Relative
        );
    }

    #[test]
    fn grid_auto_flow_to_taffy_maps_all_four_variants_and_defaults_to_row() {
        assert_eq!(
            grid_auto_flow_to_taffy(CssPropertyValue::Exact(LayoutGridAutoFlow::Row)),
            GridAutoFlow::Row
        );
        assert_eq!(
            grid_auto_flow_to_taffy(CssPropertyValue::Exact(LayoutGridAutoFlow::Column)),
            GridAutoFlow::Column
        );
        assert_eq!(
            grid_auto_flow_to_taffy(CssPropertyValue::Exact(LayoutGridAutoFlow::RowDense)),
            GridAutoFlow::RowDense
        );
        assert_eq!(
            grid_auto_flow_to_taffy(CssPropertyValue::Exact(LayoutGridAutoFlow::ColumnDense)),
            GridAutoFlow::ColumnDense
        );
        for v in [
            CssPropertyValue::None,
            CssPropertyValue::Inherit,
            CssPropertyValue::Revert,
            CssPropertyValue::Unset,
            CssPropertyValue::Auto,
            CssPropertyValue::Initial,
        ] {
            assert_eq!(grid_auto_flow_to_taffy(v), GridAutoFlow::Row, "{v:?}");
        }
    }

    #[test]
    fn layout_flex_direction_to_taffy_maps_all_four_variants_and_defaults_to_row() {
        assert_eq!(
            layout_flex_direction_to_taffy(CssPropertyValue::Exact(LayoutFlexDirection::Row)),
            FlexDirection::Row
        );
        assert_eq!(
            layout_flex_direction_to_taffy(CssPropertyValue::Exact(
                LayoutFlexDirection::RowReverse
            )),
            FlexDirection::RowReverse
        );
        assert_eq!(
            layout_flex_direction_to_taffy(CssPropertyValue::Exact(LayoutFlexDirection::Column)),
            FlexDirection::Column
        );
        assert_eq!(
            layout_flex_direction_to_taffy(CssPropertyValue::Exact(
                LayoutFlexDirection::ColumnReverse
            )),
            FlexDirection::ColumnReverse
        );
        assert_eq!(
            layout_flex_direction_to_taffy(CssPropertyValue::Inherit),
            FlexDirection::Row
        );
    }

    #[test]
    fn layout_flex_wrap_to_taffy_maps_all_three_variants_and_defaults_to_nowrap() {
        assert_eq!(
            layout_flex_wrap_to_taffy(CssPropertyValue::Exact(LayoutFlexWrap::NoWrap)),
            FlexWrap::NoWrap
        );
        assert_eq!(
            layout_flex_wrap_to_taffy(CssPropertyValue::Exact(LayoutFlexWrap::Wrap)),
            FlexWrap::Wrap
        );
        assert_eq!(
            layout_flex_wrap_to_taffy(CssPropertyValue::Exact(LayoutFlexWrap::WrapReverse)),
            FlexWrap::WrapReverse
        );
        assert_eq!(
            layout_flex_wrap_to_taffy(CssPropertyValue::Inherit),
            FlexWrap::NoWrap
        );
    }

    #[test]
    fn layout_align_items_to_taffy_maps_start_and_end_onto_the_flex_variants() {
        assert_eq!(
            layout_align_items_to_taffy(CssPropertyValue::Exact(LayoutAlignItems::Stretch)),
            AlignItems::Stretch
        );
        assert_eq!(
            layout_align_items_to_taffy(CssPropertyValue::Exact(LayoutAlignItems::Center)),
            AlignItems::Center
        );
        assert_eq!(
            layout_align_items_to_taffy(CssPropertyValue::Exact(LayoutAlignItems::Start)),
            AlignItems::FlexStart
        );
        assert_eq!(
            layout_align_items_to_taffy(CssPropertyValue::Exact(LayoutAlignItems::End)),
            AlignItems::FlexEnd
        );
        assert_eq!(
            layout_align_items_to_taffy(CssPropertyValue::Exact(LayoutAlignItems::Baseline)),
            AlignItems::Baseline
        );
        // Absent → the CSS initial value, `stretch`.
        assert_eq!(
            layout_align_items_to_taffy(CssPropertyValue::Inherit),
            AlignItems::Stretch
        );
    }

    #[test]
    fn layout_align_self_to_taffy_returns_none_only_for_auto() {
        assert_eq!(
            layout_align_self_to_taffy(CssPropertyValue::Exact(LayoutAlignSelf::Auto)),
            None
        );
        // `auto` is the initial value, so an absent property is None too — that is
        // what lets taffy inherit the parent's align-items.
        assert_eq!(layout_align_self_to_taffy(CssPropertyValue::Inherit), None);
        assert_eq!(layout_align_self_to_taffy(CssPropertyValue::Initial), None);

        assert_eq!(
            layout_align_self_to_taffy(CssPropertyValue::Exact(LayoutAlignSelf::Start)),
            Some(AlignSelf::FlexStart)
        );
        assert_eq!(
            layout_align_self_to_taffy(CssPropertyValue::Exact(LayoutAlignSelf::End)),
            Some(AlignSelf::FlexEnd)
        );
        assert_eq!(
            layout_align_self_to_taffy(CssPropertyValue::Exact(LayoutAlignSelf::Center)),
            Some(AlignSelf::Center)
        );
        assert_eq!(
            layout_align_self_to_taffy(CssPropertyValue::Exact(LayoutAlignSelf::Baseline)),
            Some(AlignSelf::Baseline)
        );
        assert_eq!(
            layout_align_self_to_taffy(CssPropertyValue::Exact(LayoutAlignSelf::Stretch)),
            Some(AlignSelf::Stretch)
        );
    }

    #[test]
    fn layout_align_content_to_taffy_maps_every_variant_and_defaults_to_stretch() {
        assert_eq!(
            layout_align_content_to_taffy(CssPropertyValue::Exact(LayoutAlignContent::Start)),
            AlignContent::FlexStart
        );
        assert_eq!(
            layout_align_content_to_taffy(CssPropertyValue::Exact(LayoutAlignContent::End)),
            AlignContent::FlexEnd
        );
        assert_eq!(
            layout_align_content_to_taffy(CssPropertyValue::Exact(LayoutAlignContent::Center)),
            AlignContent::Center
        );
        assert_eq!(
            layout_align_content_to_taffy(CssPropertyValue::Exact(LayoutAlignContent::Stretch)),
            AlignContent::Stretch
        );
        assert_eq!(
            layout_align_content_to_taffy(CssPropertyValue::Exact(
                LayoutAlignContent::SpaceBetween
            )),
            AlignContent::SpaceBetween
        );
        assert_eq!(
            layout_align_content_to_taffy(CssPropertyValue::Exact(LayoutAlignContent::SpaceAround)),
            AlignContent::SpaceAround
        );
        assert_eq!(
            layout_align_content_to_taffy(CssPropertyValue::Inherit),
            AlignContent::Stretch
        );
    }

    #[test]
    fn layout_justify_content_to_taffy_keeps_start_distinct_from_flex_start() {
        assert_eq!(
            layout_justify_content_to_taffy(CssPropertyValue::Exact(
                LayoutJustifyContent::FlexStart
            )),
            JustifyContent::FlexStart
        );
        assert_eq!(
            layout_justify_content_to_taffy(CssPropertyValue::Exact(LayoutJustifyContent::Start)),
            JustifyContent::Start
        );
        assert_ne!(JustifyContent::Start, JustifyContent::FlexStart);
        assert_eq!(
            layout_justify_content_to_taffy(CssPropertyValue::Exact(LayoutJustifyContent::FlexEnd)),
            JustifyContent::FlexEnd
        );
        assert_eq!(
            layout_justify_content_to_taffy(CssPropertyValue::Exact(LayoutJustifyContent::End)),
            JustifyContent::End
        );
        assert_eq!(
            layout_justify_content_to_taffy(CssPropertyValue::Exact(LayoutJustifyContent::Center)),
            JustifyContent::Center
        );
        assert_eq!(
            layout_justify_content_to_taffy(CssPropertyValue::Exact(
                LayoutJustifyContent::SpaceBetween
            )),
            JustifyContent::SpaceBetween
        );
        assert_eq!(
            layout_justify_content_to_taffy(CssPropertyValue::Exact(
                LayoutJustifyContent::SpaceAround
            )),
            JustifyContent::SpaceAround
        );
        assert_eq!(
            layout_justify_content_to_taffy(CssPropertyValue::Exact(
                LayoutJustifyContent::SpaceEvenly
            )),
            JustifyContent::SpaceEvenly
        );
        // Initial value of justify-content in this codebase is `start`.
        assert_eq!(
            layout_justify_content_to_taffy(CssPropertyValue::Inherit),
            JustifyContent::Start
        );
    }

    #[test]
    fn layout_justify_items_to_taffy_maps_all_four_variants_and_defaults_to_stretch() {
        assert_eq!(
            layout_justify_items_to_taffy(CssPropertyValue::Exact(LayoutJustifyItems::Start)),
            AlignItems::Start
        );
        assert_eq!(
            layout_justify_items_to_taffy(CssPropertyValue::Exact(LayoutJustifyItems::End)),
            AlignItems::End
        );
        assert_eq!(
            layout_justify_items_to_taffy(CssPropertyValue::Exact(LayoutJustifyItems::Center)),
            AlignItems::Center
        );
        assert_eq!(
            layout_justify_items_to_taffy(CssPropertyValue::Exact(LayoutJustifyItems::Stretch)),
            AlignItems::Stretch
        );
        assert_eq!(
            layout_justify_items_to_taffy(CssPropertyValue::Inherit),
            AlignItems::Stretch
        );
        // justify-items uses the *logical* Start/End, unlike align-items, which is
        // mapped onto FlexStart/FlexEnd. Guard the asymmetry.
        assert_ne!(
            layout_justify_items_to_taffy(CssPropertyValue::Exact(LayoutJustifyItems::Start)),
            layout_align_items_to_taffy(CssPropertyValue::Exact(LayoutAlignItems::Start))
        );
    }

    #[test]
    fn azul_overflow_to_taffy_treats_auto_as_scroll_and_everything_unset_as_visible() {
        assert_eq!(
            azul_overflow_to_taffy(MultiValue::Exact(LayoutOverflow::Visible)),
            taffy::Overflow::Visible
        );
        assert_eq!(
            azul_overflow_to_taffy(MultiValue::Exact(LayoutOverflow::Hidden)),
            taffy::Overflow::Hidden
        );
        assert_eq!(
            azul_overflow_to_taffy(MultiValue::Exact(LayoutOverflow::Scroll)),
            taffy::Overflow::Scroll
        );
        assert_eq!(
            azul_overflow_to_taffy(MultiValue::Exact(LayoutOverflow::Clip)),
            taffy::Overflow::Clip
        );
        // Taffy has no `auto`; `auto` constrains the box exactly like `scroll`.
        assert_eq!(
            azul_overflow_to_taffy(MultiValue::Exact(LayoutOverflow::Auto)),
            taffy::Overflow::Scroll
        );
        for v in [MultiValue::Auto, MultiValue::Initial, MultiValue::Inherit] {
            assert_eq!(azul_overflow_to_taffy(v), taffy::Overflow::Visible);
        }
    }

    // ==================================================================
    // css_width_to_px / css_height_to_px
    // ==================================================================

    #[test]
    fn css_width_and_height_to_px_only_resolve_absolute_px_lengths() {
        assert_eq!(
            css_width_to_px(&LayoutWidth::Px(PixelValue::px(120.0))),
            Some(120.0)
        );
        assert_eq!(
            css_height_to_px(&LayoutHeight::Px(PixelValue::px(120.0))),
            Some(120.0)
        );
        // em/rem go through the 16px fallback rather than returning None.
        assert_eq!(
            css_width_to_px(&LayoutWidth::Px(PixelValue::em(2.0))),
            Some(32.0)
        );
        assert_eq!(
            css_height_to_px(&LayoutHeight::Px(PixelValue::rem(2.0))),
            Some(32.0)
        );
        // …but a percentage width has no containing block here.
        assert_eq!(
            css_width_to_px(&LayoutWidth::Px(PixelValue::percent(50.0))),
            None
        );
        assert_eq!(
            css_height_to_px(&LayoutHeight::Px(PixelValue::percent(50.0))),
            None
        );
    }

    #[test]
    fn css_width_and_height_to_px_return_none_for_every_non_px_variant() {
        let widths = [
            LayoutWidth::Auto,
            LayoutWidth::MinContent,
            LayoutWidth::MaxContent,
            LayoutWidth::FitContent(PixelValue::px(10.0)),
            LayoutWidth::Calc(CalcAstItemVec::from_vec(vec![CalcAstItem::Value(
                PixelValue::px(10.0),
            )])),
        ];
        for w in &widths {
            assert_eq!(css_width_to_px(w), None, "{w:?}");
        }

        let heights = [
            LayoutHeight::Auto,
            LayoutHeight::MinContent,
            LayoutHeight::MaxContent,
            LayoutHeight::FitContent(PixelValue::px(10.0)),
            LayoutHeight::Calc(CalcAstItemVec::from_vec(Vec::new())),
        ];
        for h in &heights {
            assert_eq!(css_height_to_px(h), None, "{h:?}");
        }
    }

    #[test]
    fn css_width_to_px_never_returns_nan_for_a_nan_pixel_value() {
        let w = css_width_to_px(&LayoutWidth::Px(PixelValue::px(f32::NAN)));
        assert_eq!(w, Some(0.0));
        let h = css_height_to_px(&LayoutHeight::Px(PixelValue::px(f32::INFINITY)));
        assert!(h.expect("px resolves").is_finite());
    }

    // ==================================================================
    // MultiValue<PixelValue> → taffy lengths
    // ==================================================================

    #[test]
    fn multi_value_to_lpa_maps_the_css_wide_keywords_to_auto() {
        for mv in [MultiValue::Auto, MultiValue::Initial, MultiValue::Inherit] {
            assert!(
                multi_value_to_lpa(mv).is_auto(),
                "inset keywords must stay auto"
            );
        }
    }

    #[test]
    fn multi_value_to_lpa_resolves_lengths_percentages_and_falls_back_to_auto() {
        assert_eq!(
            multi_value_to_lpa(MultiValue::Exact(PixelValue::px(0.0))),
            LengthPercentageAuto::length(0.0)
        );
        assert_eq!(
            multi_value_to_lpa(MultiValue::Exact(PixelValue::px(-12.5))),
            LengthPercentageAuto::length(-12.5),
            "negative insets are legal and must not be clamped"
        );
        assert_eq!(
            multi_value_to_lpa(MultiValue::Exact(PixelValue::percent(50.0))),
            LengthPercentageAuto::percent(0.5),
            "taffy percentages are 0..1, azul's are 0..100"
        );
        assert_eq!(
            multi_value_to_lpa(MultiValue::Exact(PixelValue::em(2.0))),
            LengthPercentageAuto::length(32.0)
        );
        // Viewport units resolve to neither a length nor a percent → auto.
        for m in [
            SizeMetric::Vw,
            SizeMetric::Vh,
            SizeMetric::Vmin,
            SizeMetric::Vmax,
        ] {
            assert!(
                multi_value_to_lpa(MultiValue::Exact(PixelValue::from_metric(m, 10.0))).is_auto(),
                "{m:?} is silently dropped to auto"
            );
        }
    }

    /// Bug class: a relative unit resolved against a CONSTANT. The fallback's
    /// 16 px is only right for a 16 px font; the UA `<p>` margin is `1em`, so
    /// an 11 px widget label carried 16 px of margin top and bottom. With the
    /// node's font sizes in hand, `em`/`rem` resolve against them and every
    /// absolute unit is untouched.
    #[test]
    fn margins_paddings_and_borders_resolve_em_and_rem_against_the_nodes_font() {
        let (em, rem) = (11.0, 16.0);
        assert_eq!(
            multi_value_to_lpa_margin_ctx(MultiValue::Exact(PixelValue::em(1.0)), em, rem),
            LengthPercentageAuto::length(11.0)
        );
        assert_eq!(
            multi_value_to_lpa_margin_ctx(
                MultiValue::Exact(PixelValue::from_metric(SizeMetric::Rem, 2.0)),
                em,
                rem
            ),
            LengthPercentageAuto::length(32.0)
        );
        assert_eq!(
            multi_value_to_lp_ctx(MultiValue::Exact(PixelValue::em(0.5)), em, rem),
            LengthPercentage::length(5.5)
        );
        // Absolute units and the keywords go through the plain converters unchanged.
        assert_eq!(
            multi_value_to_lpa_margin_ctx(MultiValue::Exact(PixelValue::px(7.0)), em, rem),
            multi_value_to_lpa_margin(MultiValue::Exact(PixelValue::px(7.0)))
        );
        assert!(multi_value_to_lpa_margin_ctx(MultiValue::Auto, em, rem).is_auto());
        assert_eq!(
            multi_value_to_lp_ctx(MultiValue::Initial, em, rem),
            LengthPercentage::ZERO
        );
        // And the constant-based fallback still says 16 — which is the point.
        assert_eq!(
            pixel_value_to_pixels_fallback(&PixelValue::em(1.0)),
            Some(DEFAULT_FONT_SIZE)
        );
    }

    #[test]
    fn multi_value_to_lpa_margin_keeps_auto_but_zeroes_the_other_keywords() {
        // The whole point of the margin variant: `auto` survives (flex centering),
        // `initial`/`inherit` become 0 (the CSS initial margin).
        assert!(multi_value_to_lpa_margin(MultiValue::Auto).is_auto());
        assert_eq!(
            multi_value_to_lpa_margin(MultiValue::Initial),
            LengthPercentageAuto::length(0.0)
        );
        assert_eq!(
            multi_value_to_lpa_margin(MultiValue::Inherit),
            LengthPercentageAuto::length(0.0)
        );
        // …which is exactly where it differs from the inset variant.
        assert!(multi_value_to_lpa(MultiValue::Initial).is_auto());
    }

    #[test]
    fn multi_value_to_lpa_margin_falls_back_to_zero_not_auto_for_unresolvable_units() {
        assert_eq!(
            multi_value_to_lpa_margin(MultiValue::Exact(PixelValue::from_metric(
                SizeMetric::Vw,
                10.0
            ))),
            LengthPercentageAuto::length(0.0),
            "an unresolvable margin must not turn into `margin: auto` (it would centre the item)"
        );
        assert_eq!(
            multi_value_to_lpa_margin(MultiValue::Exact(PixelValue::percent(25.0))),
            LengthPercentageAuto::percent(0.25)
        );
        assert_eq!(
            multi_value_to_lpa_margin(MultiValue::Exact(PixelValue::px(-8.0))),
            LengthPercentageAuto::length(-8.0),
            "negative margins are legal CSS"
        );
        assert_eq!(
            multi_value_to_lpa_margin(MultiValue::Exact(PixelValue::px(f32::NAN))),
            LengthPercentageAuto::length(0.0)
        );
    }

    #[test]
    fn multi_value_to_lp_maps_every_keyword_and_unresolvable_unit_to_zero() {
        for mv in [MultiValue::Auto, MultiValue::Initial, MultiValue::Inherit] {
            assert_eq!(multi_value_to_lp(mv), LengthPercentage::ZERO);
        }
        for m in CONTEXTUAL_METRICS
            .iter()
            .filter(|m| **m != SizeMetric::Percent)
        {
            assert_eq!(
                multi_value_to_lp(MultiValue::Exact(PixelValue::from_metric(*m, 10.0))),
                LengthPercentage::ZERO,
                "{m:?}"
            );
        }
        assert_eq!(
            multi_value_to_lp(MultiValue::Exact(PixelValue::px(4.0))),
            LengthPercentage::length(4.0)
        );
        assert_eq!(
            multi_value_to_lp(MultiValue::Exact(PixelValue::percent(10.0))),
            LengthPercentage::percent(0.1)
        );
    }

    #[test]
    fn pixel_to_lp_agrees_with_multi_value_to_lp_on_every_exact_value() {
        let values = [
            PixelValue::px(0.0),
            PixelValue::px(12.0),
            PixelValue::px(-12.0),
            PixelValue::px(f32::NAN),
            PixelValue::px(f32::INFINITY),
            PixelValue::em(1.5),
            PixelValue::rem(1.5),
            PixelValue::pt(12.0),
            PixelValue::percent(33.0),
            PixelValue::from_metric(SizeMetric::Vw, 100.0),
            PixelValue::from_metric(SizeMetric::Vmax, 100.0),
        ];
        for pv in values {
            assert_eq!(
                pixel_to_lp(pv),
                multi_value_to_lp(MultiValue::Exact(pv)),
                "{pv:?}"
            );
        }
        assert_eq!(
            pixel_to_lp(PixelValue::from_metric(SizeMetric::Vw, 100.0)),
            LengthPercentage::ZERO
        );
    }

    // ==================================================================
    // from_layout_width / from_layout_height / store_calc_and_make_dimension
    // ==================================================================

    #[allow(clippy::vec_box)] // return type must mirror the production calc_storage (Box = stable
                              // element addresses)
    fn empty_calc_storage() -> std::cell::RefCell<Vec<Box<CalcResolveContext>>> {
        std::cell::RefCell::new(Vec::new())
    }

    #[test]
    fn from_layout_width_and_height_agree_on_every_shared_variant() {
        let storage = empty_calc_storage();
        let pairs: [(LayoutWidth, LayoutHeight); 6] = [
            (LayoutWidth::Auto, LayoutHeight::Auto),
            (
                LayoutWidth::Px(PixelValue::px(100.0)),
                LayoutHeight::Px(PixelValue::px(100.0)),
            ),
            (
                LayoutWidth::Px(PixelValue::percent(50.0)),
                LayoutHeight::Px(PixelValue::percent(50.0)),
            ),
            (LayoutWidth::MinContent, LayoutHeight::MinContent),
            (LayoutWidth::MaxContent, LayoutHeight::MaxContent),
            (
                LayoutWidth::FitContent(PixelValue::px(10.0)),
                LayoutHeight::FitContent(PixelValue::px(10.0)),
            ),
        ];
        for (w, h) in pairs {
            assert_eq!(
                from_layout_width(w.clone(), &storage, 16.0, 16.0),
                from_layout_height(h, &storage, 16.0, 16.0),
                "{w:?}"
            );
        }
        assert!(storage.borrow().is_empty(), "no calc() → no storage growth");
    }

    #[test]
    fn from_layout_width_maps_the_intrinsic_keywords_to_auto() {
        let storage = empty_calc_storage();
        for v in [
            LayoutWidth::Auto,
            LayoutWidth::MinContent,
            LayoutWidth::MaxContent,
            LayoutWidth::FitContent(PixelValue::px(10.0)),
        ] {
            assert_eq!(
                from_layout_width(v.clone(), &storage, 16.0, 16.0),
                Dimension::auto(),
                "{v:?} is not forwarded to taffy — it becomes auto"
            );
        }
    }

    #[test]
    fn from_layout_width_resolves_lengths_and_percentages_and_defaults_to_auto() {
        let storage = empty_calc_storage();
        assert_eq!(
            from_layout_width(LayoutWidth::Px(PixelValue::px(0.0)), &storage, 16.0, 16.0),
            Dimension::length(0.0)
        );
        assert_eq!(
            from_layout_width(LayoutWidth::Px(PixelValue::px(-50.0)), &storage, 16.0, 16.0),
            Dimension::length(-50.0),
            "a negative width is nonsense CSS, but the bridge passes it straight through"
        );
        assert_eq!(
            from_layout_width(
                LayoutWidth::Px(PixelValue::percent(100.0)),
                &storage,
                16.0,
                16.0
            ),
            Dimension::percent(1.0)
        );
        assert_eq!(
            from_layout_height(LayoutHeight::Px(PixelValue::em(3.0)), &storage, 16.0, 16.0),
            Dimension::length(48.0),
            "em uses the 16px fallback, NOT the em_size argument"
        );
        // Viewport units cannot be resolved here → auto.
        assert_eq!(
            from_layout_width(
                LayoutWidth::Px(PixelValue::from_metric(SizeMetric::Vw, 100.0)),
                &storage,
                16.0,
                16.0
            ),
            Dimension::auto()
        );
        // NaN is already flattened to 0 by PixelValue itself.
        assert_eq!(
            from_layout_width(
                LayoutWidth::Px(PixelValue::px(f32::NAN)),
                &storage,
                16.0,
                16.0
            ),
            Dimension::length(0.0)
        );
        let huge = from_layout_height(
            LayoutHeight::Px(PixelValue::px(f32::INFINITY)),
            &storage,
            16.0,
            16.0,
        );
        assert!(huge.value().is_finite(), "an infinite height reached taffy");
    }

    #[test]
    fn a_large_percentage_is_a_calc_that_is_held_at_the_longest_length() {
        let storage = empty_calc_storage();
        let of = |percent: f32| from_layout_height(LayoutHeight::Px(PixelValue::percent(percent)), &storage, 16.0, 16.0);
        assert_eq!(of(1_600.0), Dimension::percent(16.0), "what pages use stays a percentage");
        assert!(storage.borrow().is_empty());

        for (percent, of_300_px) in [(2_000.0, 6_000.0), (1e20, MAX_LENGTH_PX), (-1e20, -MAX_LENGTH_PX)] {
            let raw = of(percent).into_raw();
            assert!(raw.is_calc(), "{percent} %");
            // SAFETY: the Box is still owned by `storage`, exactly as during a layout pass.
            let ctx = unsafe { &*raw.calc_value().cast::<CalcResolveContext>() };
            assert_eq!(crate::solver3::calc::evaluate_calc(ctx, 300.0), of_300_px, "{percent} %");
            // the grid asks again with the row that the first answer made: the same limit
            assert!(crate::solver3::calc::evaluate_calc(ctx, of_300_px).abs() <= MAX_LENGTH_PX, "{percent} %");
        }
    }

    #[test]
    fn from_layout_width_resolves_em_and_rem_against_the_nodes_font_sizes() {
        // Chrome resolves `em` against the element's own font size and `rem`
        // against the root's, not against a 16px default.
        let storage = empty_calc_storage();
        assert_eq!(
            from_layout_width(LayoutWidth::Px(PixelValue::em(2.0)), &storage, 11.0, 20.0),
            Dimension::length(22.0)
        );
        assert_eq!(
            from_layout_width(LayoutWidth::Px(PixelValue::rem(2.0)), &storage, 11.0, 20.0),
            Dimension::length(40.0)
        );
        assert_eq!(
            from_layout_width(LayoutWidth::Px(PixelValue::px(30.0)), &storage, 11.0, 20.0),
            Dimension::length(30.0),
            "a px width does not depend on the font"
        );
    }

    #[test]
    fn from_layout_width_calc_produces_a_calc_dimension_and_pins_the_context() {
        let storage = empty_calc_storage();
        let items = CalcAstItemVec::from_vec(vec![
            CalcAstItem::Value(PixelValue::percent(100.0)),
            CalcAstItem::Sub,
            CalcAstItem::Value(PixelValue::px(20.0)),
        ]);
        let d = from_layout_width(LayoutWidth::Calc(items), &storage, 20.0, 10.0);
        let raw = d.into_raw();
        assert!(raw.is_calc(), "calc() must reach taffy as a calc Dimension");
        assert_eq!(storage.borrow().len(), 1);

        // SAFETY: the Box is still owned by `storage`, exactly as during a layout pass.
        let ctx = unsafe { &*raw.calc_value().cast::<CalcResolveContext>() };
        assert_eq!(ctx.em_size, 20.0);
        assert_eq!(ctx.rem_size, 10.0);
        assert_eq!(ctx.items.as_ref().len(), 3);
    }

    #[test]
    fn store_calc_and_make_dimension_keeps_every_pointer_valid_across_vec_growth() {
        // The whole reason for Box<CalcResolveContext>: the outer Vec reallocates
        // many times while taffy is still holding raw pointers into it.
        let storage = empty_calc_storage();
        let dims: Vec<Dimension> = (0..256usize)
            .map(|i| {
                let items =
                    CalcAstItemVec::from_vec(vec![CalcAstItem::Value(PixelValue::px(i as f32))]);
                store_calc_and_make_dimension(items, &storage, i as f32, 16.0)
            })
            .collect();

        assert_eq!(storage.borrow().len(), 256);
        for (i, d) in dims.iter().enumerate() {
            let raw = d.into_raw();
            assert!(raw.is_calc(), "#{i} is not a calc dimension");
            // SAFETY: every Box is still alive in `storage`.
            let ctx = unsafe { &*raw.calc_value().cast::<CalcResolveContext>() };
            assert_eq!(
                ctx.em_size, i as f32,
                "context #{i} moved when the Vec reallocated"
            );
            assert_eq!(ctx.rem_size, 16.0);
            assert_eq!(ctx.items.as_ref().len(), 1);
        }
    }

    #[test]
    fn store_calc_and_make_dimension_accepts_an_empty_ast_and_nan_font_sizes() {
        let storage = empty_calc_storage();
        let d = store_calc_and_make_dimension(
            CalcAstItemVec::from_vec(Vec::new()),
            &storage,
            f32::NAN,
            f32::INFINITY,
        );
        let raw = d.into_raw();
        assert!(raw.is_calc());
        assert_eq!(storage.borrow().len(), 1);
        // SAFETY: the Box is still owned by `storage`.
        let ctx = unsafe { &*raw.calc_value().cast::<CalcResolveContext>() };
        assert!(ctx.items.as_ref().is_empty());
        assert!(
            ctx.em_size.is_nan() && ctx.rem_size.is_infinite(),
            "the font sizes are stored verbatim — evaluate_calc has to cope"
        );
    }

    #[test]
    fn store_calc_and_make_dimension_hands_out_a_distinct_pointer_per_call() {
        let storage = empty_calc_storage();
        let a =
            store_calc_and_make_dimension(CalcAstItemVec::from_vec(Vec::new()), &storage, 1.0, 1.0);
        let b =
            store_calc_and_make_dimension(CalcAstItemVec::from_vec(Vec::new()), &storage, 2.0, 2.0);
        assert_ne!(
            a.into_raw().calc_value(),
            b.into_raw().calc_value(),
            "two calc() values must not alias the same context"
        );
        assert_ne!(a, b);
    }

    // ==================================================================
    // compute_taffy_scrollbar_info — needs a real StyledDom + LayoutTree
    // ==================================================================

    #[cfg(all(feature = "text_layout", feature = "font_loading"))]
    pub(super) mod with_layout_context {
        use azul_core::{
            dom::{Dom, DomId},
            selection::TextSelection,
        };
        use azul_css::{props::basic::FontRef, LayoutDebugMessage};

        use super::*;
        use crate::{
            font_traits::FontManager,
            solver3::{cache, layout_tree::generate_layout_tree},
        };

        /// Owns everything a `LayoutContext` borrows.
        pub(in crate::solver3::taffy_bridge) struct Env {
            styled_dom: StyledDom,
            font_manager: FontManager<FontRef>,
            text_selections: BTreeMap<DomId, TextSelection>,
            counters: HashMap<(usize, String), i32>,
            image_cache: azul_core::resources::ImageCache,
            debug_messages: Option<Vec<LayoutDebugMessage>>,
        }

        impl Env {
            fn new() -> Self {
                Self::of(Dom::create_body())
            }

            /// `body > div`, for the laws that are about an ORDINARY box:
            /// the root element's overflow belongs to the viewport (CSS
            /// Overflow 3 3.3), so a law tested on the root tests the
            /// viewport instead.
            fn with_a_child() -> Self {
                Self::of(Dom::create_body().with_child(Dom::create_div()))
            }

            pub(in crate::solver3::taffy_bridge) fn of(mut dom: Dom) -> Self {
                let (css, _warnings) = azul_css::parser2::new_from_str("");
                Self {
                    styled_dom: StyledDom::create(&mut dom, css),
                    font_manager: FontManager::new(rust_fontconfig::FcFontCache::default())
                        .expect("FontManager over an empty font cache"),
                    text_selections: BTreeMap::new(),
                    counters: HashMap::new(),
                    image_cache: azul_core::resources::ImageCache::default(),
                    debug_messages: None,
                }
            }

            pub(in crate::solver3::taffy_bridge) fn ctx(&mut self) -> LayoutContext<'_, FontRef> {
                LayoutContext {
                    seat_focus_rings: Vec::new(),
                    paint_selection_handles: false,
                    reflowed_ifcs: std::collections::BTreeSet::new(),
                    style_cache: Default::default(),
                    virtual_view_sizes: None,
                    scrollbar_style_cache: core::cell::RefCell::new(HashMap::new()),
                    pass_memo: Default::default(),
                    styled_dom: &self.styled_dom,
                    font_manager: &self.font_manager,
                    text_selections: &self.text_selections,
                    debug_messages: &mut self.debug_messages,
                    counters: &mut self.counters,
                    viewport_size: LogicalSize::new(800.0, 600.0),
                    canvas_rect: azul_core::geom::LogicalRect::new(azul_core::geom::LogicalPosition::zero(), LogicalSize::new(800.0, 600.0)),
                    fragmentation_context: None,
                    cursor_is_visible: true,
                    cursor_locations: Vec::new(),
                    preedit_text: None,
                    cache_map: cache::LayoutCacheMap::default(),
                    image_cache: &self.image_cache,
                    content_overlay: None,
                    system_style: None,
                    get_system_time_fn: azul_core::task::GetSystemTimeCallback {
                        cb: azul_core::task::get_system_time_libstd,
                    },
                }
            }
        }

        #[test]
        fn compute_taffy_scrollbar_info_returns_defaults_for_an_out_of_range_node() {
            let mut env = Env::new();
            let mut ctx = env.ctx();
            let tree = generate_layout_tree(&mut ctx).expect("a plain body dom builds");

            for idx in [usize::MAX, tree.nodes.len(), tree.nodes.len() + 1] {
                let (info, w, h) = compute_taffy_scrollbar_info(
                    &ctx,
                    &tree,
                    idx,
                    100.0,
                    100.0,
                    500.0,
                    500.0,
                    ContentSizeOrigin::BorderBox,
                );
                assert!(!info.needs_horizontal, "#{idx}");
                assert!(!info.needs_vertical, "#{idx}");
                assert_eq!(w, 0.0);
                assert_eq!(h, 0.0);
            }
        }

        #[test]
        fn compute_taffy_scrollbar_info_never_reports_a_negative_or_nan_content_size() {
            let mut env = Env::new();
            let mut ctx = env.ctx();
            let tree = generate_layout_tree(&mut ctx).expect("a plain body dom builds");
            let root = tree.root;

            let extremes = [
                0.0f32,
                -1.0,
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::MAX,
                f32::MIN,
            ];
            for v in extremes {
                for c in extremes {
                    let (_info, w, h) = compute_taffy_scrollbar_info(
                        &ctx,
                        &tree,
                        root,
                        v,
                        v,
                        c,
                        c,
                        ContentSizeOrigin::BorderBox,
                    );
                    assert!(
                        !w.is_nan() && w >= 0.0,
                        "result={v} content={c} → content width {w}"
                    );
                    assert!(
                        !h.is_nan() && h >= 0.0,
                        "result={v} content={c} → content height {h}"
                    );
                }
            }
        }

        #[test]
        fn compute_taffy_scrollbar_info_needs_no_scrollbars_for_an_overflow_visible_box() {
            let mut env = Env::with_a_child();
            let mut ctx = env.ctx();
            let tree = generate_layout_tree(&mut ctx).expect("a body with a div builds");
            let div = tree.children(tree.root)[0];

            // Content far larger than the box: `overflow: visible` still must not
            // ask for scrollbars (only `auto`/`scroll` do). An ORDINARY box -
            // the root's own `visible` belongs to the viewport, which scrolls.
            let (info, w, h) = compute_taffy_scrollbar_info(
                &ctx,
                &tree,
                div,
                100.0,
                100.0,
                10_000.0,
                10_000.0,
                ContentSizeOrigin::BorderBox,
            );
            assert!(!info.needs_horizontal);
            assert!(!info.needs_vertical);
            assert_eq!(info.scrollbar_width, 0.0);
            assert_eq!(info.scrollbar_height, 0.0);
            assert!(w > 0.0 && h > 0.0, "the taffy content size is passed back");
        }

        #[test]
        fn compute_taffy_scrollbar_info_scrolls_the_viewport_for_an_overflow_visible_root() {
            let mut env = Env::new();
            let mut ctx = env.ctx();
            let tree = generate_layout_tree(&mut ctx).expect("a plain body dom builds");
            let root = tree.root;

            // CSS Overflow 3 3.3: on the ROOT element `visible` is applied to
            // the viewport as `auto`, which is what scrolls a page taller than
            // the window. The bar is an overlay, so it reserves no gutter.
            let (info, _w, _h) = compute_taffy_scrollbar_info(
                &ctx,
                &tree,
                root,
                100.0,
                100.0,
                10_000.0,
                10_000.0,
                ContentSizeOrigin::BorderBox,
            );
            assert!(info.needs_vertical, "the page is taller than the window");
            assert!(info.needs_horizontal, "and wider than it");
            assert_eq!(
                (info.scrollbar_width, info.scrollbar_height),
                (0.0, 0.0),
                "the viewport's bar is an overlay: it takes no space from the page"
            );
        }

        // ==============================================================
        // The per-node cache of a block measured under min- and
        // max-content constraints
        // ==============================================================

        /// The width block `node` measures to in containing block `cb`,
        /// through the per-node cache `ctx` keeps.
        fn measured_width(
            ctx: &mut LayoutContext<'_, FontRef>,
            tree: &mut LayoutTree,
            node: usize,
            cb: &crate::solver3::geometry::ContainingBlock,
        ) -> f32 {
            let mut text_cache = crate::font_traits::TextLayoutCache::new();
            let mut positions = Vec::new();
            let mut scrollbar_reflow = false;
            let mut floats = HashMap::new();
            cache::calculate_layout_for_subtree(
                ctx,
                tree,
                &mut text_cache,
                node,
                azul_core::geom::LogicalPosition::zero(),
                cb,
                &mut positions,
                &mut scrollbar_reflow,
                &mut floats,
                cache::ComputeMode::ComputeSize,
            )
            .expect("the block is measured");
            tree.get(LayoutNodeId::new(node))
                .and_then(|n| n.used_size)
                .expect("the measure sizes the block")
                .width
        }

        /// A block's auto width is its min-content width under a
        /// min-content constraint and its max-content width under a
        /// max-content one. Both constraints leave the width indefinite, and
        /// the per-node cache must still tell the two measures apart: one
        /// answered with the other's width gives a shrink-to-fit box its
        /// widest line as its narrowest.
        #[test]
        fn a_min_content_and_a_max_content_measure_of_a_block_are_cached_apart() {
            use crate::{
                solver3::geometry::{ContainingBlock, IntrinsicSizes},
                text3::cache::AvailableSpace as Constraint,
            };
            let indefinite = LogicalSize::new(f32::INFINITY, f32::INFINITY);
            let min_content = ContainingBlock::from_axes(
                Constraint::MinContent,
                Constraint::MaxContent,
                indefinite,
            );
            let max_content = ContainingBlock::from_axes(
                Constraint::MaxContent,
                Constraint::MaxContent,
                indefinite,
            );

            let mut env = Env::with_a_child();
            let mut ctx = env.ctx();
            let mut tree = generate_layout_tree(&mut ctx).expect("a body with a div builds");
            let div = tree.children(tree.root)[0];
            // What the div holds is 120 px wide at its narrowest and 420 px
            // on one line.
            if let Some(warm) = tree.warm_mut(LayoutNodeId::new(div)) {
                warm.intrinsic_sizes = Some(IntrinsicSizes {
                    min_content_width: 120.0,
                    max_content_width: 420.0,
                    ..IntrinsicSizes::default()
                });
            }
            let nodes = tree.nodes.len();

            // Each measure on a cache of its own.
            ctx.cache_map = cache::LayoutCacheMap::default();
            ctx.cache_map.resize_to_tree(nodes);
            let min_alone = measured_width(&mut ctx, &mut tree, div, &min_content);
            ctx.cache_map = cache::LayoutCacheMap::default();
            ctx.cache_map.resize_to_tree(nodes);
            let max_alone = measured_width(&mut ctx, &mut tree, div, &max_content);
            assert!(
                min_alone < max_alone,
                "harness: the div is narrower at min-content ({min_alone} px) than at \
                 max-content ({max_alone} px)"
            );

            // Then in turn on the cache that holds the max-content measure.
            for (cb, alone, constraint) in [
                (&max_content, max_alone, "max-content"),
                (&min_content, min_alone, "min-content"),
                (&max_content, max_alone, "max-content again"),
                (&min_content, min_alone, "min-content again"),
            ] {
                let width = measured_width(&mut ctx, &mut tree, div, cb);
                assert!(
                    (width - alone).abs() < 0.01,
                    "measured at {constraint}, the div is {width} px wide; on a cache of its \
                     own, {alone} px"
                );
            }
        }
    }
}

/// How often a split pane's paragraphs are laid out. A width-only measure of
/// a block-level flex item is answered from the intrinsic widths
/// (`TaffyBridge::width_only_answer`); it used to lay the whole subtree out at
/// every probe of the pane - 47 visits per paragraph of AzContacts' list
/// (2026-10-06).
#[cfg(test)]
mod a_split_panes_paragraphs_are_laid_out_a_bounded_number_of_times_tests {
    use azul_core::{
        dom::{Dom, DomId},
        geom::LogicalSize,
        resources::RendererResources,
        styled_dom::StyledDom,
    };
    use rust_fontconfig::FcFontCache;

    use crate::{
        callbacks::ExternalSystemCallbacks,
        probe::{Event, Probe},
        window::LayoutWindow,
        window_state::FullWindowState,
    };

    const PARAGRAPHS: usize = 40;

    /// `body > row(flex) > [half(block, grow 1) > column of 40 paragraphs,
    /// half(block, grow 2) > column of 40 paragraphs]`: an Office-shell split.
    fn split_page() -> Dom {
        let column = |side: &str| {
            let mut col = Dom::create_div().with_css("display: flex; flex-direction: column;");
            for i in 0..PARAGRAPHS {
                col.add_child(
                    Dom::create_div().with_css("padding: 4px 8px;").with_child(
                        Dom::create_span_with_text(alloc::format!("{side} contact number {i}")),
                    ),
                );
            }
            col
        };
        let half = |grow: u32, side: &str| {
            Dom::create_div()
                .with_css(&alloc::format!(
                    "display: block; flex-grow: {grow}; min-width: 0px; overflow: hidden;"
                ))
                .with_child(column(side))
        };
        Dom::create_body()
            .with_css("display: flex; flex-direction: column; margin: 0px; height: 100%;")
            .with_child(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row; flex-grow: 1;")
                    .with_child(half(1, "left"))
                    .with_child(half(2, "right")),
            )
    }

    fn count(events: &[Event], name: &str) -> usize {
        events.iter().filter(|e| e.name == name).count()
    }

    #[test]
    fn a_split_panes_paragraphs_are_laid_out_a_bounded_number_of_times() {
        if !Probe::enabled() {
            return;
        }
        let mut dom = split_page();
        let styled = StyledDom::create(&mut dom, azul_css::css::Css::empty());
        let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(1000.0, 700.0);
        lw.current_window_state = ws.clone();

        let recording = Probe::record_on_this_thread(true);
        let _ = Probe::drain();
        lw.layout_and_generate_display_list(
            styled,
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the page lays out");
        let events = Probe::drain();
        drop(recording);

        assert!(lw.layout_results.contains_key(&DomId::ROOT_ID));
        let paragraphs = 2 * PARAGRAPHS;
        let flows = count(&events, "text_layout_flow");
        let visits = count(&events, "fc_inline");
        assert!(
            flows <= 4 * paragraphs && visits <= 8 * paragraphs,
            "{paragraphs} paragraphs: {flows} text layouts, {visits} inline-context visits - a \
             measure of a pane's width laid the pane's whole text out again"
        );
    }
}

/// The A3-solver guards that need the bridge's private items (the others are
/// in `audit_tests::a3_solver::taffy`). No layout is run here: a bridge is
/// made over a context and a tree and asked directly.
#[cfg(all(test, feature = "text_layout", feature = "font_loading"))]
mod audit_a3_solver_tests {
    use azul_core::dom::Dom;

    use super::{autotest_generated::with_layout_context::Env, *};
    use crate::solver3::layout_tree::generate_layout_tree;

    /// A3-solver-18. Every bridge held its own memo of taffy styles, so two
    /// bridges of one pass converted the style of every node they both
    /// reached twice (`translate_style_to_taffy`, some 36 cascade getters),
    /// and each made a cell per node of the document and per box of the tree.
    /// The memo is the pass's (`TaffyPassMemo`): the second bridge converts
    /// nothing and makes no cell.
    ///
    /// Mutation: a memo per bridge (`*memo = TaffyPassMemo::default()` in
    /// `TaffyBridge::new`) converts every style again in the second bridge.
    #[test]
    fn two_bridges_of_one_pass_convert_each_nodes_style_once() {
        // body > div > 3 x div.
        let mut env = Env::of(
            Dom::create_body().with_child(
                Dom::create_div()
                    .with_child(Dom::create_div())
                    .with_child(Dom::create_div())
                    .with_child(Dom::create_div()),
            ),
        );
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("the dom builds");
        let dom_nodes = ctx.styled_dom.node_data.len();
        let boxes = tree.nodes.len();
        // The DOM nodes that have a box: each one's style is asked for.
        let styled: std::collections::BTreeSet<usize> = tree
            .nodes
            .iter()
            .filter_map(|n| n.dom_node_id)
            .map(|id| id.index())
            .collect();
        assert!(
            styled.len() >= 5 && boxes >= 5,
            "harness: the body, the div and its three children have boxes ({boxes} boxes of {} \
             DOM nodes)",
            styled.len()
        );

        STYLE_CONVERSIONS.with(|n| n.set(0));
        STYLE_CELLS_MADE.with(|n| n.set(0));
        let mut first: Vec<Style> = Vec::new();
        {
            let bridge = TaffyBridge::new(&mut ctx, &mut tree, core::ptr::null_mut());
            for idx in 0..boxes {
                first.push(bridge.get_taffy_style(idx).clone());
            }
        }
        let converted_by_the_first = STYLE_CONVERSIONS.with(core::cell::Cell::get);
        {
            let bridge = TaffyBridge::new(&mut ctx, &mut tree, core::ptr::null_mut());
            for (idx, style) in first.iter().enumerate() {
                assert!(
                    bridge.get_taffy_style(idx) == style,
                    "box {idx} hands the second bridge another style than the first"
                );
            }
        }
        let converted = STYLE_CONVERSIONS.with(core::cell::Cell::get);
        let cells = STYLE_CELLS_MADE.with(core::cell::Cell::get);
        assert_eq!(
            converted_by_the_first,
            styled.len(),
            "the first bridge converts the style of each DOM node with a box once"
        );
        assert_eq!(
            converted, converted_by_the_first,
            "the second bridge of the pass converted styles again"
        );
        assert!(
            cells >= dom_nodes && cells <= 2 * dom_nodes,
            "two bridges over a document of {dom_nodes} nodes made {cells} memo cells: the \
             pass's, by DOM node, and the root's"
        );
    }

    /// A3-solver-18, the result: a box hands taffy the style of its DOM node,
    /// and the box at the root of the tree that style with its margin zeroed
    /// (the root's margin is taken off before taffy is asked) - what the
    /// bridge's per-box clones held.
    ///
    /// Mutation: `root_style` handing `style` back keeps the body's margin.
    #[test]
    fn a_box_hands_taffy_its_nodes_style_and_the_root_box_zeroes_the_margin() {
        let mut env = Env::of(
            Dom::create_body().with_css("margin: 20px;").with_child(
                Dom::create_div()
                    .with_css("display: flex; margin-left: 7px;")
                    .with_child(Dom::create_div().with_css("width: 30px; height: 10px;")),
            ),
        );
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("the dom builds");
        let root = tree.root;
        let boxes = tree.nodes.len();
        let bridge = TaffyBridge::new(&mut ctx, &mut tree, core::ptr::null_mut());
        for idx in 0..boxes {
            let node = bridge.tree.get(LayoutNodeId::new(idx)).expect("a box of the tree");
            let (dom_id, parentless) = (node.dom_node_id, node.parent.is_none());
            let mut expected = bridge.translate_style_to_taffy(dom_id);
            if parentless {
                expected.margin = Rect::zero();
            }
            assert!(
                *bridge.get_taffy_style(idx) == expected,
                "box {idx} (parentless: {parentless}) hands taffy another style than its DOM \
                 node's"
            );
        }
        assert!(
            bridge.get_taffy_style(root).margin == Rect::zero(),
            "the root box hands taffy a margin"
        );
    }

    /// A parent's width-only question to a flex row: how wide at this
    /// available width, nothing known, a max-content height.
    fn width_question(width: AvailableSpace) -> LayoutInput {
        LayoutInput {
            run_mode: RunMode::ComputeSize,
            sizing_mode: taffy::SizingMode::ContentSize,
            axis: taffy::RequestedAxis::Horizontal,
            known_dimensions: Size {
                width: None,
                height: None,
            },
            parent_size: Size {
                width: None,
                height: None,
            },
            available_space: Size {
                width,
                height: AvailableSpace::MaxContent,
            },
            vertical_margins_are_collapsible: Line {
                start: false,
                end: false,
            },
        }
    }

    /// The row's first measure on both axes: how tall at 60 px wide.
    fn height_question() -> LayoutInput {
        LayoutInput {
            axis: taffy::RequestedAxis::Vertical,
            known_dimensions: Size {
                width: Some(60.0),
                height: None,
            },
            ..width_question(AvailableSpace::MaxContent)
        }
    }

    /// `body > row > row > item`.
    fn rows() -> Env {
        Env::of(
            Dom::create_body().with_child(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row;")
                    .with_child(
                        Dom::create_div()
                            .with_css("display: flex; flex-direction: row;")
                            .with_child(Dom::create_div().with_css("width: 30px; height: 10px;")),
                    ),
            ),
        )
    }

    /// A3-solver-17. While a row's taffy cache is empty - a first layout, a
    /// dirty subtree - the widths it answered were not found again: the
    /// answers a `NodeCache` keeps may be older than the clear, and nothing
    /// told the ones just given apart. A bridge now finds the answers it gave
    /// itself, and they stay when the row's first measure fills its cache.
    ///
    /// Mutation: `width_only_answer_kept` refusing every node whose taffy
    /// cache is empty finds nothing after the two answers; `cache_store`
    /// dropping the answers at the first store finds nothing after it.
    #[test]
    fn a_bridge_finds_the_width_only_answers_it_gave_a_row_with_an_empty_taffy_cache() {
        let mut env = rows();
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("the dom builds");
        ctx.cache_map.resize_to_tree(tree.nodes.len());
        let row = tree.children(tree.root)[0];
        let max = width_question(AvailableSpace::MaxContent);
        let min = width_question(AvailableSpace::MinContent);
        {
            let mut bridge = TaffyBridge::new(&mut ctx, &mut tree, core::ptr::null_mut());
            assert_eq!(
                bridge.width_only_answer_kept(row, &max),
                None,
                "harness: nothing is kept for a row nobody asked"
            );
            bridge.keep_width_only_answer(row, &max, 60.0);
            bridge.keep_width_only_answer(row, &min, 50.0);
            assert_eq!(
                (
                    bridge.width_only_answer_kept(row, &max),
                    bridge.width_only_answer_kept(row, &min)
                ),
                (Some(60.0), Some(50.0)),
                "the bridge does not find the two widths it just kept for the row"
            );
            bridge.cache_store(
                row.into(),
                &height_question(),
                LayoutOutput::from_outer_size(Size {
                    width: 60.0,
                    height: 10.0,
                }),
            );
            assert_eq!(
                (
                    bridge.width_only_answer_kept(row, &max),
                    bridge.width_only_answer_kept(row, &min)
                ),
                (Some(60.0), Some(50.0)),
                "the row's first measure dropped the widths the bridge had kept for it"
            );
        }
        // The next bridge finds them as it always did: the taffy cache holds
        // a measurement.
        let mut bridge = TaffyBridge::new(&mut ctx, &mut tree, core::ptr::null_mut());
        assert_eq!(bridge.width_only_answer_kept(row, &max), Some(60.0));
    }

    /// A3-solver-17, what must not change: an answer kept for a row whose
    /// taffy cache is empty is served by the bridge that gave it only. For
    /// every other bridge it may be older than whatever emptied the cache (a
    /// dirty subtree, a restyle): it is not served, the bridge's first
    /// answer drops it, and so does the first store into the taffy cache.
    ///
    /// Mutation: `width_only_answer_kept` serving what is kept whatever the
    /// taffy cache holds answers 70 in the second bridge; `cache_store`
    /// keeping the answers at the first store whoever gave them answers 40
    /// in the third.
    #[test]
    fn a_width_only_answer_from_before_a_bridge_is_not_served_while_the_taffy_cache_is_empty() {
        let mut env = rows();
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("the dom builds");
        ctx.cache_map.resize_to_tree(tree.nodes.len());
        let row = tree.children(tree.root)[0];
        let max = width_question(AvailableSpace::MaxContent);
        let min = width_question(AvailableSpace::MinContent);
        {
            let mut bridge = TaffyBridge::new(&mut ctx, &mut tree, core::ptr::null_mut());
            bridge.keep_width_only_answer(row, &max, 70.0);
            assert_eq!(
                bridge.width_only_answer_kept(row, &max),
                Some(70.0),
                "harness: the first bridge finds its own answer"
            );
        }
        {
            let mut bridge = TaffyBridge::new(&mut ctx, &mut tree, core::ptr::null_mut());
            assert_eq!(
                bridge.width_only_answer_kept(row, &max),
                None,
                "a bridge served an answer it did not give, the row's taffy cache being empty"
            );
            bridge.keep_width_only_answer(row, &min, 40.0);
            assert_eq!(
                (
                    bridge.width_only_answer_kept(row, &max),
                    bridge.width_only_answer_kept(row, &min)
                ),
                (None, Some(40.0)),
                "the bridge's first answer keeps company with one from before it"
            );
        }
        let mut bridge = TaffyBridge::new(&mut ctx, &mut tree, core::ptr::null_mut());
        bridge.cache_store(
            row.into(),
            &height_question(),
            LayoutOutput::from_outer_size(Size {
                width: 60.0,
                height: 10.0,
            }),
        );
        assert_eq!(
            bridge.width_only_answer_kept(row, &min),
            None,
            "the first store into an empty taffy cache kept an answer from before the bridge"
        );
    }

    /// A3-solver-17b. taffy's cache keeps one measurement per slot class, and
    /// a node's second way (`TaffyMeasureSpill`) was made by the second store
    /// into a class - after that store had overwritten the first measurement
    /// of the class, and holding the second alone. The first key was in
    /// neither cache: its next ask (a flex item measured for its container's
    /// max-content run, its min-content run, and again at the first width)
    /// computed it once more. The second way now begins with both.
    ///
    /// Mutation: the second way made without the evicted measurement
    /// (`cache_store` not taking it from `TaffyPassMemo::last_measures`) does
    /// not find the first width again.
    #[test]
    fn the_measurement_a_second_store_evicts_is_found_in_the_second_way() {
        let mut env = rows();
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("the dom builds");
        ctx.cache_map.resize_to_tree(tree.nodes.len());
        let item = tree.children(tree.root)[0];
        // Two keys of one slot class: how tall at 100 px wide, how tall at 200.
        let how_tall_at = |width: f32| LayoutInput {
            axis: taffy::RequestedAxis::Vertical,
            known_dimensions: Size {
                width: Some(width),
                height: None,
            },
            ..width_question(AvailableSpace::MaxContent)
        };
        let answer = |width: f32, height: f32| LayoutOutput::from_outer_size(Size { width, height });
        let mut bridge = TaffyBridge::new(&mut ctx, &mut tree, core::ptr::null_mut());

        bridge.cache_store(item.into(), &how_tall_at(100.0), answer(100.0, 30.0));
        assert_eq!(
            bridge
                .cache_get(item.into(), &how_tall_at(100.0))
                .map(|o| o.size),
            Some(Size {
                width: 100.0,
                height: 30.0
            }),
            "harness: taffy's cache holds the first measurement"
        );
        bridge.cache_store(item.into(), &how_tall_at(200.0), answer(200.0, 20.0));
        assert_eq!(
            bridge
                .cache_get(item.into(), &how_tall_at(200.0))
                .map(|o| o.size),
            Some(Size {
                width: 200.0,
                height: 20.0
            }),
            "harness: taffy's cache holds the second measurement"
        );
        assert_eq!(
            bridge
                .cache_get(item.into(), &how_tall_at(100.0))
                .map(|o| o.size),
            Some(Size {
                width: 100.0,
                height: 30.0
            }),
            "the first measurement of the class is in neither cache once the second evicted it"
        );
    }

    /// The final layout of a flex item: `width` px wide, in a row 400 px wide.
    fn final_layout_at(width: f32) -> LayoutInput {
        LayoutInput {
            run_mode: RunMode::PerformLayout,
            sizing_mode: taffy::SizingMode::InherentSize,
            axis: taffy::RequestedAxis::Both,
            known_dimensions: Size {
                width: Some(width),
                height: None,
            },
            parent_size: Size {
                width: Some(400.0),
                height: None,
            },
            available_space: Size {
                width: AvailableSpace::Definite(400.0),
                height: AvailableSpace::MaxContent,
            },
            vertical_margins_are_collapsible: Line {
                start: false,
                end: false,
            },
        }
    }

    /// A measure of a flex item: how tall at `width` px wide.
    fn how_tall_at(width: f32) -> LayoutInput {
        LayoutInput {
            run_mode: RunMode::ComputeSize,
            axis: taffy::RequestedAxis::Vertical,
            ..final_layout_at(width)
        }
    }

    /// A3-solver-17c, the count. A flex item that is a block - `body > row >
    /// item > inner`, the inner box half as wide as the item - is laid out,
    /// asked how tall it is at another width, and laid out again as before.
    /// The measure lays the item's content out at its own width; it used to
    /// leave that behind and mark the final layout stale, so the second
    /// final layout was computed although taffy's cache held it. Now the
    /// measure is journaled: the subtree holds afterwards what the final
    /// layout wrote, the final layout is found, and the same measure asked
    /// again computes nothing.
    ///
    /// Mutations: `begin_measure_journal` answering `None` (no journal) ->
    /// the final layout is computed a second time (2 computed, not 1), and
    /// the inner box keeps the width of the measure; `end_measure_journal`
    /// not moving the hot nodes back -> the inner box keeps the measure's
    /// width; not moving the `NodeCache`s back -> the final layout is not
    /// current and is computed again.
    #[test]
    fn a_measure_of_a_block_item_leaves_its_subtree_as_the_final_layout_wrote_it() {
        let mut env = Env::of(
            Dom::create_body().with_child(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row;")
                    .with_child(
                        Dom::create_div()
                            .with_child(Dom::create_div().with_css("width: 50%; height: 20px;")),
                    ),
            ),
        );
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("the dom builds");
        ctx.cache_map.resize_to_tree(tree.nodes.len());
        let row = tree.children(tree.root)[0];
        let item = tree.children(row)[0];
        let inner = tree.children(item)[0];
        let mut text_cache = crate::font_traits::TextLayoutCache::new();
        let text_cache = core::ptr::from_mut(&mut text_cache);
        let held = |tree: &LayoutTree, ctx: &LayoutContext<'_, _>, node: usize| {
            format!(
                "{:?} {:?} {:?}",
                tree.nodes[node], tree.warm[node], ctx.cache_map.entries[node]
            )
        };
        MEASURES_JOURNALED.with(|n| n.set(0));
        FINAL_LAYOUTS_COMPUTED.with(|n| n.set(0));

        let laid_out = TaffyBridge::new(&mut ctx, &mut tree, text_cache)
            .compute_child_layout(item.into(), final_layout_at(200.0));
        assert_eq!(
            FINAL_LAYOUTS_COMPUTED.with(core::cell::Cell::get),
            1,
            "harness: the item's first final layout is computed"
        );
        assert!(
            tree.nodes[inner].used_size.is_some(),
            "harness: the final layout sized the inner box"
        );
        let inner_as_laid_out = held(&tree, &ctx, inner);
        let item_size = tree.nodes[item].used_size;

        let measured = TaffyBridge::new(&mut ctx, &mut tree, text_cache)
            .compute_child_layout(item.into(), how_tall_at(120.0));
        assert_eq!(
            MEASURES_JOURNALED.with(core::cell::Cell::get),
            1,
            "the measure of an item whose final layout is current is journaled"
        );
        assert_eq!(measured.size.width, 120.0, "the measure answers for its own width");
        assert_eq!(
            held(&tree, &ctx, inner),
            inner_as_laid_out,
            "the measure left something behind on the inner box"
        );
        assert_eq!(tree.nodes[item].used_size, item_size);
        assert_eq!(
            FINAL_LAYOUTS_COMPUTED.with(core::cell::Cell::get),
            1,
            "harness: a measure is no final layout"
        );

        let again = TaffyBridge::new(&mut ctx, &mut tree, text_cache)
            .compute_child_layout(item.into(), final_layout_at(200.0));
        assert_eq!(
            FINAL_LAYOUTS_COMPUTED.with(core::cell::Cell::get),
            1,
            "the final layout taffy's cache holds was computed a second time after a measure"
        );
        assert_eq!(again.size, laid_out.size);
        assert_eq!(held(&tree, &ctx, inner), inner_as_laid_out);

        // The same question again: found, nothing computed and nothing copied.
        let measured_again = TaffyBridge::new(&mut ctx, &mut tree, text_cache)
            .compute_child_layout(item.into(), how_tall_at(120.0));
        assert_eq!(measured_again.size, measured.size);
        assert_eq!(
            MEASURES_JOURNALED.with(core::cell::Cell::get),
            1,
            "a measure repeated at the same constraints was computed again"
        );
    }

    /// A3-solver-17c for a flex CONTAINER (`body > row > row > item`, the
    /// inner row asked): its measure writes nothing itself, its items'
    /// answers do. When every one of those is found or journaled the
    /// container holds what its final layout wrote, and that layout is found
    /// again after the measure.
    ///
    /// Mutation: the container's flag left cleared after its measure (the
    /// `was_current && .. unrestored_writes() == writes_before` arm removed)
    /// -> the inner row's final layout is computed again: 3 computed, not 2.
    #[test]
    fn a_measure_of_a_flex_container_whose_items_leave_no_write_keeps_its_final_layout() {
        let mut env = rows();
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("the dom builds");
        ctx.cache_map.resize_to_tree(tree.nodes.len());
        let outer = tree.children(tree.root)[0];
        let inner_row = tree.children(outer)[0];
        let mut text_cache = crate::font_traits::TextLayoutCache::new();
        let text_cache = core::ptr::from_mut(&mut text_cache);
        FINAL_LAYOUTS_COMPUTED.with(|n| n.set(0));

        let laid_out = TaffyBridge::new(&mut ctx, &mut tree, text_cache)
            .compute_child_layout(inner_row.into(), final_layout_at(200.0));
        let computed_first = FINAL_LAYOUTS_COMPUTED.with(core::cell::Cell::get);
        assert!(
            computed_first >= 1,
            "harness: the inner row's first final layout is computed"
        );

        let _ = TaffyBridge::new(&mut ctx, &mut tree, text_cache)
            .compute_child_layout(inner_row.into(), how_tall_at(120.0));
        assert_eq!(
            FINAL_LAYOUTS_COMPUTED.with(core::cell::Cell::get),
            computed_first,
            "harness: the measure of the row computed no final layout"
        );

        let again = TaffyBridge::new(&mut ctx, &mut tree, text_cache)
            .compute_child_layout(inner_row.into(), final_layout_at(200.0));
        assert_eq!(again.size, laid_out.size);
        assert_eq!(
            FINAL_LAYOUTS_COMPUTED.with(core::cell::Cell::get),
            computed_first,
            "the row's final layout was computed again after a measure that left no write"
        );
    }

    /// A kept inline layout of no items: at `width`, of the content `hash`,
    /// told apart from another of the same slot by `has_floats`.
    fn lines_at(
        width: crate::text3::cache::AvailableSpace,
        hash: u64,
        has_floats: bool,
    ) -> crate::solver3::layout_tree::CachedInlineLayout {
        let mut lines = crate::solver3::layout_tree::CachedInlineLayout::new(
            std::sync::Arc::new(crate::font_traits::UnifiedLayout {
                items: Vec::new(),
                overflow: Default::default(),
            }),
            width,
            has_floats,
        );
        lines.inline_content_hash = hash;
        lines
    }

    /// A node's warm data: its final layout (at 200 px, of the content
    /// `final_of`) and its kept measures.
    fn node_holding(
        final_of: Option<u64>,
        measures: Vec<crate::solver3::layout_tree::CachedInlineLayout>,
    ) -> crate::solver3::layout_tree::LayoutNodeWarm {
        use crate::{
            solver3::layout_tree::{InlineMeasureLayouts, LayoutNodeWarm},
            text3::cache::AvailableSpace as Width,
        };
        let mut kept = InlineMeasureLayouts::default();
        for measure in measures {
            kept.keep(measure);
        }
        LayoutNodeWarm {
            inline_layout_result: final_of
                .map(|hash| Box::new(lines_at(Width::Definite(200.0), hash, false))),
            inline_measure_layouts: (!kept.is_empty()).then(|| Box::new(kept)),
            ..LayoutNodeWarm::default()
        }
    }

    /// The measures a node keeps: per slot (min-content, max-content) the
    /// content its lines are of and their `has_floats` mark.
    fn measures_of(
        node: &crate::solver3::layout_tree::LayoutNodeWarm,
    ) -> [Option<(u64, bool)>; 2] {
        let slot = |width| {
            node.inline_measure_layouts
                .as_deref()
                .and_then(|kept| kept.get(width))
                .map(|lines| (lines.inline_content_hash, lines.has_floats))
        };
        [
            slot(crate::text3::cache::AvailableSpace::MinContent),
            slot(crate::text3::cache::AvailableSpace::MaxContent),
        ]
    }

    /// A3-solver-17c, the text a journaled measure flowed. The journal puts a
    /// node back as it was before the measure; the lines the measure flowed at
    /// the min- or max-content width are an answer, kept in the node
    /// (`inline_measure_layouts`), and went with the rest: every later measure
    /// of the node flowed its text again
    /// (`a_hovered_label_flows_its_text_once_however_often_it_is_measured`:
    /// 3 flows for 1). They stay.
    ///
    /// Four nodes, each as the journal restores it and as the measure left it:
    /// 1. a final layout of content 7, no measure; the measure flowed the
    ///    min-content lines of content 7: kept, the final layout untouched;
    /// 2. the same node, the measure's lines of content 9 (not what the final
    ///    layout shows): not kept;
    /// 3. the node held min-content lines of content 7 already (marked), the
    ///    measure made its own of content 7 and max-content ones: the node's
    ///    own min stays, the max is kept;
    /// 4. no final layout, max-content lines of content 5 held; the measure
    ///    flowed min-content lines of content 9: kept, and the lines of the
    ///    other content go (a node keeps the layouts of one content).
    ///
    /// Mutations: `keep_inline_answers` keeping nothing (returning at once)
    /// leaves case 1 without its measure; its call taken out of
    /// `end_measure_journal` fails the hover test named above (`layout/tests`).
    #[test]
    fn a_journaled_measure_leaves_the_lines_it_flowed_in_their_node() {
        use crate::text3::cache::AvailableSpace as Width;

        // 1.
        let mut restored = node_holding(Some(7), Vec::new());
        let measured = node_holding(Some(7), vec![lines_at(Width::MinContent, 7, false)]);
        keep_inline_answers(&mut restored, measured);
        assert_eq!(measures_of(&restored), [Some((7, false)), None]);
        let final_layout = restored.inline_layout_result.as_deref().expect("the final layout");
        assert!(
            matches!(final_layout.available_width, Width::Definite(w) if w == 200.0)
                && final_layout.inline_content_hash == 7,
            "the final layout is the one the node held"
        );

        // 2.
        let mut restored = node_holding(Some(7), Vec::new());
        let measured = node_holding(Some(9), vec![lines_at(Width::MinContent, 9, false)]);
        keep_inline_answers(&mut restored, measured);
        assert_eq!(measures_of(&restored), [None, None]);
        assert!(restored.inline_measure_layouts.is_none(), "no empty box is left behind");

        // 3.
        let mut restored = node_holding(Some(7), vec![lines_at(Width::MinContent, 7, true)]);
        let measured = node_holding(
            Some(7),
            vec![
                lines_at(Width::MinContent, 7, false),
                lines_at(Width::MaxContent, 7, false),
            ],
        );
        keep_inline_answers(&mut restored, measured);
        assert_eq!(measures_of(&restored), [Some((7, true)), Some((7, false))]);

        // 4.
        let mut restored = node_holding(None, vec![lines_at(Width::MaxContent, 5, false)]);
        let measured = node_holding(None, vec![lines_at(Width::MinContent, 9, false)]);
        keep_inline_answers(&mut restored, measured);
        assert_eq!(measures_of(&restored), [Some((9, false)), None]);
    }

    /// The width of the lines a node keeps from a journaled measure at a
    /// definite width, and the content they are of.
    fn definite_of(node: &crate::solver3::layout_tree::LayoutNodeWarm) -> Option<(f32, u64)> {
        let lines = node.inline_measure_layouts.as_deref()?.definite.as_ref()?;
        match lines.available_width {
            crate::text3::cache::AvailableSpace::Definite(width) => {
                Some((width, lines.inline_content_hash))
            }
            _ => None,
        }
    }

    /// A node as a measure at `width` px left it: its lines at that width, of
    /// the content `hash`, where its final layout was.
    fn node_measured_at(width: f32, hash: u64) -> crate::solver3::layout_tree::LayoutNodeWarm {
        crate::solver3::layout_tree::LayoutNodeWarm {
            inline_layout_result: Some(Box::new(lines_at(
                crate::text3::cache::AvailableSpace::Definite(width),
                hash,
                false,
            ))),
            ..Default::default()
        }
    }

    /// A3-solver-17c, a journaled measure at a definite width. A flex
    /// container asks an item "how tall at 188 px?" before it lays it out at
    /// 188 px; the item's final layout, current, is at 200 px. The measure
    /// flows the text at 188 px, the journal puts the layout at 200 px back -
    /// and the lines at 188 px were lost: the next question at 188 px and the
    /// final layout at 188 px each flowed the text again (3 flows for 1).
    /// They are kept beside the final layout.
    ///
    /// 1. final at 200 px of content 7; the measure left lines at 188 px of
    ///    content 7: kept as (188, 7), the final layout still at 200 px;
    /// 2. the measure was at 200 px (it found the final layout): nothing kept;
    /// 3. the measure's lines are of content 9: nothing kept;
    /// 4. the node keeps (188, 7) already and the measure left lines at 150 px:
    ///    the last ones are kept, (150, 7); at 188 px again: its own stay.
    ///
    /// Mutation: the definite arm of `keep_inline_answers` removed keeps
    /// nothing in case 1 (and the hover test of `layout/tests` flows 3 times).
    #[test]
    fn a_journaled_measure_at_a_definite_width_keeps_its_lines_beside_the_final_layout() {
        use crate::text3::cache::AvailableSpace as Width;

        // 1.
        let mut restored = node_holding(Some(7), Vec::new());
        keep_inline_answers(&mut restored, node_measured_at(188.0, 7));
        assert_eq!(definite_of(&restored), Some((188.0, 7)));
        let final_layout = restored.inline_layout_result.as_deref().expect("the final layout");
        assert!(
            matches!(final_layout.available_width, Width::Definite(w) if w == 200.0),
            "the final layout is the one the node held, at 200 px"
        );

        // 2.
        let mut restored = node_holding(Some(7), Vec::new());
        keep_inline_answers(&mut restored, node_measured_at(200.0, 7));
        assert_eq!(definite_of(&restored), None);
        assert!(restored.inline_measure_layouts.is_none(), "no empty box is left behind");

        // 3.
        let mut restored = node_holding(Some(7), Vec::new());
        keep_inline_answers(&mut restored, node_measured_at(188.0, 9));
        assert_eq!(definite_of(&restored), None);

        // 4.
        let mut restored = node_holding(Some(7), Vec::new());
        keep_inline_answers(&mut restored, node_measured_at(188.0, 7));
        keep_inline_answers(&mut restored, node_measured_at(150.0, 7));
        assert_eq!(definite_of(&restored), Some((150.0, 7)));
        let kept_lines = |node: &crate::solver3::layout_tree::LayoutNodeWarm| {
            node.inline_measure_layouts
                .as_deref()
                .and_then(|kept| kept.definite.as_ref())
                .map(|lines| lines.layout.clone())
                .expect("the kept lines")
        };
        let own = kept_lines(&restored);
        keep_inline_answers(&mut restored, node_measured_at(150.0, 7));
        assert!(
            std::sync::Arc::ptr_eq(&kept_lines(&restored), &own),
            "the node's own lines at that width stay"
        );
    }
}
