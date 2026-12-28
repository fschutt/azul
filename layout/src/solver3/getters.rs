// +spec:box-model:b3a79e - box assigned same styles as generating element; getters read from styled
// DOM per node
//! Centralized CSS property getters for the layout solver pipeline

use azul_core::{
    dom::{NodeId, NodeType},
    geom::LogicalSize,
    id::NodeId as CoreNodeId,
    styled_dom::{StyledDom, StyledNodeState},
};
use azul_css::{
    css::CssPropertyValue,
    dynamic_selector::ResolveSystemColors,
    props::{
        basic::{
            font::{StyleFontFamily, StyleFontFamilyVec, StyleFontStyle, StyleFontWeight},
            pixel::{DEFAULT_FONT_SIZE, PT_TO_PX},
            time::CssDuration,
            ColorU, PhysicalSize, PixelValue, PropertyContext, ResolutionContext,
        },
        layout::{
            grid::GridTemplateAreas, BoxDecorationBreak, BreakInside, LayoutAlignContent,
            LayoutAlignItems, LayoutBoxSizing, LayoutClear, LayoutDisplay, LayoutFlexDirection,
            LayoutFlexWrap, LayoutFloat, LayoutHeight, LayoutJustifyContent, LayoutOverflow,
            LayoutPosition, LayoutWidth, LayoutWritingMode, Orphans, PageBreak,
            StyleOverflowClipMargin, StyleScrollbarGutter, Widows,
        },
        property::{
            CssProperty, CssPropertyType, LayoutAlignContentValue, LayoutAlignItemsValue,
            LayoutAlignSelfValue, LayoutFlexBasisValue, LayoutFlexDirectionValue,
            LayoutFlexGrowValue, LayoutFlexShrinkValue, LayoutFlexWrapValue, LayoutGapValue,
            LayoutGridAutoColumnsValue, LayoutGridAutoFlowValue, LayoutGridAutoRowsValue,
            LayoutGridColumnValue, LayoutGridRowValue, LayoutGridTemplateColumnsValue,
            LayoutGridTemplateRowsValue, LayoutJustifyContentValue, LayoutJustifyItemsValue,
            LayoutJustifySelfValue,
        },
        style::{
            border_radius::StyleBorderRadius,
            lists::{StyleListStylePosition, StyleListStyleType},
            StyleAlignmentBaseline, StyleBaselineSource, StyleDirection, StyleDominantBaseline,
            StyleInitialLetterAlign, StyleInitialLetterWrap, StyleLineFitEdge, StyleTextAlign,
            StyleTextBoxEdge, StyleTextBoxTrim, StyleUnicodeBidi, StyleUserSelect,
            StyleVerticalAlign, StyleVisibility, StyleWhiteSpace,
        },
    },
    system::WindowActivation,
};

use crate::{
    font_traits::{ParsedFontTrait, StyleProperties},
    solver3::{
        display_list::{BorderRadius, PhysicalSizeImport},
        layout_tree::LayoutNode,
        scrollbar::ScrollbarRequirements,
    },
};

const DEFAULT_EM_SIZE: f32 = 16.0;
// The web model: the caret is a HAIRLINE — 1 CSS px in every browser (there
// is no standard property for its width; azul's `caret-width` can still
// thicken it). 2px read as a block next to 1px glyph stems.
const DEFAULT_CARET_WIDTH_PX: f32 = 1.0;
// ONE authority for the default blink period: the manager's constant.
// This and CURSOR_BLINK_INTERVAL_MS disagreeing (500 vs 530) is what made
// the "which default wins" question unanswerable — do not fork it again.
#[allow(clippy::cast_possible_truncation)]
const DEFAULT_CARET_BLINK_MS: u32 = crate::managers::text_edit::CURSOR_BLINK_INTERVAL_MS as u32;
const DEFAULT_TAB_SIZE: f32 = 8.0;
const SCROLLBAR_WIDTH_THIN: f32 = 8.0;
const SCROLLBAR_WIDTH_AUTO: f32 = 12.0;
const SCROLLBAR_HOVER_EXPAND_PX: f32 = 4.0;
const THUMB_HOVER_LIGHTEN: u8 = 30;
const THUMB_HOVER_ALPHA_ADD: u8 = 40;
const THUMB_ACTIVE_DARKEN: u8 = 15;

// Font-size resolution helper functions

/// Helper function to get element's computed font-size.
///
/// **Memoised** for the common `Normal` pseudo-state: the first
/// call on a given `StyledDom` populates
/// `css_property_cache.ptr.resolved_font_sizes_px` via a single
/// bottom-up DOM walk (N cascade walks total, stored as
/// `Vec<f32>`); every subsequent call is a single Vec index.
/// Non-normal state falls through to [`resolve_font_size_slow`].
///
/// Motivation: `AZ_PROP_COUNT=1` measured 329 629 `font-size`
/// cascade walks per cold layout on excel.html (~730 per node).
/// With this cache that collapses to ~500 total (one per node,
/// once), and subsequent layouts hit the Vec directly.
///
/// The semantics of the slow path are preserved exactly: the
/// `compute_all_font_sizes_px` walker mirrors the original's
/// `computed_values` → cascade → `DEFAULT_FONT_SIZE` ordering,
/// so rendered pixels are byte-identical.
#[must_use]
pub fn get_element_font_size(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
) -> f32 {
    // The memo first (`memoised_font_size`; not in the web-lift build, where
    // its OnceLock mis-lifts - M12.7), else the walk up the ancestor chain.
    // CSS `zoom` scales the font size by the node's effective zoom (the
    // cascade's value is unzoomed: an inherited size is the parent's
    // UNZOOMED one, so the product never applies a zoom twice); em lengths
    // follow it (LAYOUT7). The user's TEXT SCALE (the system's text size
    // setting) multiplies it the same way, once, here: every size a widget or
    // an app wrote in px, pt, em or rem follows it, and nothing scales twice.
    memoised_font_size(styled_dom, dom_id, node_state)
        .unwrap_or_else(|| resolve_font_size_slow(styled_dom, dom_id, node_state))
        * get_effective_text_zoom(styled_dom, dom_id)
}

/// The memoised font size of `dom_id` (`resolved_font_sizes_px`: every node's,
/// computed top-down in one pass on first use), where it is the answer: the
/// `Normal` state of a document whose font sizes use no viewport unit (the
/// memo is resolved once, not per viewport). `None` sends the caller up the
/// ancestor chain instead.
///
/// The web-lift build keeps the walk (M12.7: the memo's `OnceLock` mis-lifts
/// to wasm). Native builds had lost the memo with it: every lookup - each
/// inline formatting context asks, at every visit - walked to the root and
/// allocated the chain, a tenth of a 300-contact list's layout (`AzContacts`,
/// 2026-10-06).
#[cfg(not(feature = "web_lift"))]
fn memoised_font_size(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<f32> {
    // The memo holds every node's size resolved in the state the node IS in
    // (`compute_all_font_sizes_px` reads each node's own `styled_node_state`,
    // and takes the cascade's path for one that is not normal, as the walk
    // does): it answers for the normal state and for a node asked about in
    // its own state. Only another state - a caller trying one out - walks.
    //
    // The normal state alone was answered: the root and every ancestor of a
    // focused node are `:focus-within`, a box under the pointer and its
    // ancestors `:hover`, so `get_root_font_size` (asked for every node, for
    // its rem lengths) and `get_parent_font_size` of every child of such a
    // box walked to the root and allocated the chain on each call - for each
    // of the 12,000 labels of a map under the pointer, several times a pass.
    if !node_state.is_normal()
        && styled_dom
            .styled_nodes
            .as_container()
            .get(dom_id)
            .map(|styled| &styled.styled_node_state)
            != Some(node_state)
    {
        return None;
    }
    let cache = &styled_dom.css_property_cache.ptr;
    // A size in `vw` is in pixels as soon as the document knows what it is laid out in
    // (`StyledDom::set_document_size`). A caller who lays out one that was not told walks: the
    // walk resolves it against the viewport the reader names.
    if cache
        .compact_cache
        .as_ref()
        .is_none_or(|cc| cc.viewport_font_sizes && cache.document_size.is_none())
    {
        return None;
    }
    cache
        .resolved_font_sizes_px
        .get_or_init(|| compute_all_font_sizes_px(styled_dom))
        .get(dom_id.index())
        .copied()
}

#[cfg(feature = "web_lift")]
fn memoised_font_size(
    _styled_dom: &StyledDom,
    _dom_id: NodeId,
    _node_state: &StyledNodeState,
) -> Option<f32> {
    let _ = compute_all_font_sizes_px;
    None
}

/// [`get_element_font_size`] with the viewport units (`vw` / `vh` / `vmin` /
/// `vmax`) of the node's and its ancestors' `font-size` resolved against
/// `viewport`, for a document that was not told the size it is laid out in
/// (`StyledDom::set_document_size`; the plain getter resolves them to 0 there). One that was
/// has them in pixels already, and both getters agree.
#[must_use]
pub fn get_element_font_size_in_viewport(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
    viewport: PhysicalSize,
) -> f32 {
    memoised_font_size(styled_dom, dom_id, node_state)
        .unwrap_or_else(|| {
            resolve_font_size_slow_in_viewport(styled_dom, dom_id, node_state, viewport)
        })
        * get_effective_text_zoom(styled_dom, dom_id)
}

/// Whether the DOM's compact cache says that NO node declares the property
/// (or properties) of `flag`, a `DOM_HAS_*` bit: the cascade then answers
/// "nothing declared" for every node, in every state, and need not be asked.
/// `false` without a compact cache (nothing is known).
#[must_use]
pub(crate) fn dom_declares_nothing_of(styled_dom: &StyledDom, flag: u64) -> bool {
    styled_dom
        .css_property_cache
        .ptr
        .compact_cache
        .as_ref()
        .is_some_and(|cc| !cc.dom_declared(flag))
}

// ==== CSS zoom (LAYOUT7) ====

/// A node's own `zoom` factor in the `Normal` state, 1.0 without one.
fn own_zoom(styled_dom: &StyledDom, dom_id: NodeId) -> f32 {
    let node_data_container = styled_dom.node_data.as_container();
    let styled_container = styled_dom.styled_nodes.as_container();
    let (Some(node_data), Some(styled)) = (
        node_data_container.get(dom_id),
        styled_container.get(dom_id),
    ) else {
        return 1.0;
    };
    styled_dom
        .css_property_cache
        .ptr
        .get_zoom(node_data, &dom_id, &styled.styled_node_state)
        .and_then(|v| v.get_property().copied())
        .map_or(1.0, |zoom| zoom.factor())
}

/// Every node's effective zoom in one top-down walk (the arena is
/// pre-order: a parent precedes its children). EMPTY when no node zooms.
#[cfg_attr(feature = "web_lift", allow(dead_code))]
fn compute_all_zooms(styled_dom: &StyledDom) -> Vec<f32> {
    // A DOM in which nothing declares `zoom` (no sheet, inline style, UA
    // rule or override, in any state: `DOM_HAS_ZOOM_OR_ASPECT_RATIO` clear)
    // has no zoom: each of the lookups below, one per node, would answer 1.
    if dom_declares_nothing_of(styled_dom, azul_css::compact_cache::DOM_HAS_ZOOM_OR_ASPECT_RATIO) {
        return Vec::new();
    }
    let n = styled_dom.node_data.len();
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let mut zooms = vec![1.0f32; n];
    let mut any = false;
    for idx in 0..n {
        let id = NodeId::new(idx);
        let own = own_zoom(styled_dom, id);
        any |= (own - 1.0).abs() > f32::EPSILON;
        let parent = hierarchy
            .get(id)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
            .filter(|p| p.index() < idx)
            .map_or(1.0, |p| zooms[p.index()]);
        zooms[idx] = parent * own;
    }
    if any {
        zooms
    } else {
        Vec::new()
    }
}

/// Whether any node of the document declares a `zoom` other than 1 (the
/// zoom memo is not empty).
#[must_use]
pub fn document_has_zoom(styled_dom: &StyledDom) -> bool {
    #[cfg(feature = "web_lift")]
    {
        (0..styled_dom.node_data.len())
            .any(|i| (own_zoom(styled_dom, NodeId::new(i)) - 1.0).abs() > f32::EPSILON)
    }
    #[cfg(not(feature = "web_lift"))]
    {
        !styled_dom
            .css_property_cache
            .ptr
            .resolved_zooms
            .get_or_init(|| compute_all_zooms(styled_dom))
            .is_empty()
    }
}

/// The text scale of the window this document is laid out for: what the user chose in the
/// system's text size setting (`SystemStyle::preferences`, carried by the dynamic-selector
/// context of the cascade), 1.0 without one - a document no window has adopted yet (headless
/// styling, PDF export, a test) is not scaled.
///
/// THE one reader of the setting in the layout. It scales TEXT: font sizes, and the absolute
/// line heights and spacings of text ([`get_effective_text_zoom`]); a box that is sized in px
/// keeps its size, and a box sized in em / rem or by its content follows the text.
#[must_use]
pub fn get_text_scale(styled_dom: &StyledDom) -> f32 {
    styled_dom
        .css_property_cache
        .ptr
        .dynamic_context
        .as_deref()
        .map_or(1.0, |context| context.preferences.effective_text_scale())
}

/// The custom property (written `--azul-text-scale-max`) that caps the user's text scale for the
/// subtree it is declared on, and for everything below it (custom properties inherit).
///
/// The text scale is for CONTENT. Chrome that must not grow with it - a collapsed rail of icon glyphs,
/// a status-bar band, a tab strip's pill - declares `--azul-text-scale-max: 1.3` and its text takes
/// `min(scale, 1.3)`. A cap below 1.0 is read as 1.0 (it limits GROWTH: smaller text is the
/// user's choice and stays), and a value that is not a number caps nothing.
pub const TEXT_SCALE_MAX_PROPERTY: &str = "azul-text-scale-max";

/// Every node's cap of the text scale ([`TEXT_SCALE_MAX_PROPERTY`]) in one pass; `f32::INFINITY`
/// for a node with none. EMPTY when no node has one (the common document: it has no variables or
/// none of this name).
#[cfg_attr(feature = "web_lift", allow(dead_code))]
fn compute_all_text_scale_caps(styled_dom: &StyledDom) -> Vec<f32> {
    let envs = &styled_dom.css_property_cache.ptr.custom_property_envs;
    if envs.is_empty() {
        return Vec::new();
    }
    let n = styled_dom.node_data.len();
    let mut caps: Vec<f32> = Vec::new();
    for idx in 0..n {
        let cap = envs
            .get(
                idx,
                azul_css::dynamic_selector::PseudoStateType::Normal,
                TEXT_SCALE_MAX_PROPERTY,
            )
            .and_then(|value| value.trim().parse::<f32>().ok())
            .filter(|cap| cap.is_finite() && *cap > 0.0);
        if let Some(cap) = cap {
            if caps.is_empty() {
                caps = vec![f32::INFINITY; n];
            }
            caps[idx] = cap;
        }
    }
    caps
}

/// The text scale of ONE node: the window's ([`get_text_scale`]) under the cap of its subtree
/// ([`TEXT_SCALE_MAX_PROPERTY`]). The cap limits growth only.
#[must_use]
pub fn get_node_text_scale(styled_dom: &StyledDom, dom_id: NodeId) -> f32 {
    let scale = get_text_scale(styled_dom);
    if scale <= 1.0 {
        return scale;
    }
    // The memo's `OnceLock` mis-lifts on the web lift (see `get_element_font_size`): no caps there.
    #[cfg(feature = "web_lift")]
    {
        let _ = dom_id;
        scale
    }
    #[cfg(not(feature = "web_lift"))]
    {
        styled_dom
            .css_property_cache
            .ptr
            .resolved_text_scale_caps
            .get_or_init(|| compute_all_text_scale_caps(styled_dom))
            .get(dom_id.index())
            .map_or(scale, |cap| scale.min(cap.max(1.0)))
    }
}

/// The cap of the user's text scale ([`TEXT_SCALE_MAX_PROPERTY`]) that applies at ONE node as it is declared - on the node or on an
/// ancestor, a custom property inherits - and `None` where no cap applies. A `VirtualView`'s content is a document of its own that
/// sees no ancestor of its host, so what its host sees has to be handed to it (`LayoutWindow::carry_text_scale_cap`).
#[must_use]
pub fn get_node_text_scale_cap(styled_dom: &StyledDom, dom_id: NodeId) -> Option<f32> {
    // no caps on the web lift, as in `get_node_text_scale`
    #[cfg(feature = "web_lift")]
    {
        let _ = (styled_dom, dom_id);
        None
    }
    #[cfg(not(feature = "web_lift"))]
    {
        styled_dom
            .css_property_cache
            .ptr
            .resolved_text_scale_caps
            .get_or_init(|| compute_all_text_scale_caps(styled_dom))
            .get(dom_id.index())
            .copied()
            .filter(|cap| cap.is_finite())
    }
}

/// Whether the document is laid out under a text scale other than 1.0 (the font-size memo then
/// answers through the scale, and the style of a node is resolved by [`get_element_font_size`]).
#[must_use]
pub fn document_has_text_scale(styled_dom: &StyledDom) -> bool {
    styled_dom
        .css_property_cache
        .ptr
        .dynamic_context
        .as_deref()
        .is_some_and(|context| context.preferences.text_scale_is_active())
}

/// The factor every length OF TEXT takes on a node: its effective CSS `zoom` times the window's
/// text scale ([`get_text_scale`]).
#[must_use]
pub fn get_effective_text_zoom(styled_dom: &StyledDom, dom_id: NodeId) -> f32 {
    get_effective_zoom(styled_dom, dom_id) * get_node_text_scale(styled_dom, dom_id)
}

/// [`zoomed_length`] for a length of TEXT (a line height, a letter or word spacing): an absolute
/// length also takes the window's text scale. An `em` follows the font size, which carries it
/// already; a `rem` follows the root's, which carries it too.
#[must_use]
pub fn text_zoomed_length(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    metric: azul_css::props::basic::SizeMetric,
    resolved: f32,
) -> f32 {
    use azul_css::props::basic::SizeMetric;

    let zoomed = zoomed_length(styled_dom, dom_id, metric, resolved);
    match metric {
        SizeMetric::Px | SizeMetric::Pt | SizeMetric::In | SizeMetric::Cm | SizeMetric::Mm => {
            zoomed * get_node_text_scale(styled_dom, dom_id)
        }
        _ => zoomed,
    }
}

/// The EFFECTIVE `zoom` of a node (CSS Viewport 1 `zoom`, as Chrome
/// implements it): the product of `zoom` on the node and on every ancestor.
/// 1.0 in an unzoomed document - the memo is empty then, no index is read.
#[must_use]
pub fn get_effective_zoom(styled_dom: &StyledDom, dom_id: NodeId) -> f32 {
    // The OnceLock memo mis-lifts on the web lift (see `get_element_font_size`):
    // walk the ancestors there.
    #[cfg(feature = "web_lift")]
    {
        let hierarchy = styled_dom.node_hierarchy.as_container();
        let mut zoom = 1.0f32;
        let mut cur = Some(dom_id);
        let mut guard = styled_dom.node_data.len();
        while let Some(id) = cur {
            if guard == 0 {
                break;
            }
            guard -= 1;
            zoom *= own_zoom(styled_dom, id);
            cur = hierarchy
                .get(id)
                .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
        }
        zoom
    }
    #[cfg(not(feature = "web_lift"))]
    {
        styled_dom
            .css_property_cache
            .ptr
            .resolved_zooms
            .get_or_init(|| compute_all_zooms(styled_dom))
            .get(dom_id.index())
            .copied()
            .unwrap_or(1.0)
    }
}

/// A length of node `dom_id` resolved to `resolved` px, under its effective
/// zoom ([`scale_length_for_zoom`]).
#[must_use]
pub fn zoomed_length(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    metric: azul_css::props::basic::SizeMetric,
    resolved: f32,
) -> f32 {
    let zoom = get_effective_zoom(styled_dom, dom_id);
    if (zoom - 1.0).abs() <= f32::EPSILON {
        return resolved;
    }
    scale_length_for_zoom(
        metric,
        resolved,
        zoom,
        get_effective_zoom(styled_dom, NodeId::new(0)),
    )
}

/// THE zoom rule of every length the solver resolves: a length resolved to
/// `resolved` px on a box of effective zoom `zoom` (the root's `root_zoom`).
/// An absolute length (px, pt, in, cm, mm) scales by the zoom, a rem by it
/// relative to the root's (the root font size already carries the root's
/// zoom); em, percentages and viewport units come back as they are - em
/// follows the zoomed font size, a percentage the zoomed containing block.
#[must_use]
pub fn scale_length_for_zoom(
    metric: azul_css::props::basic::SizeMetric,
    resolved: f32,
    zoom: f32,
    root_zoom: f32,
) -> f32 {
    use azul_css::props::basic::SizeMetric;
    match metric {
        SizeMetric::Px | SizeMetric::Pt | SizeMetric::In | SizeMetric::Cm | SizeMetric::Mm => {
            resolved * zoom
        }
        SizeMetric::Rem if root_zoom > 0.0 => resolved * zoom / root_zoom,
        SizeMetric::Rem
        | SizeMetric::Em
        | SizeMetric::Percent
        | SizeMetric::Vw
        | SizeMetric::Vh
        | SizeMetric::Vmin
        | SizeMetric::Vmax => resolved,
    }
}

/// CSS `zoom` for the lengths the RENDERER resolves by itself: a display-list
/// item carries a border width, a corner radius or a shadow length as
/// declared, and the painters resolve them with no font size and no zoom.
/// In a zoomed subtree such a length is resolved here instead - an em against
/// the node's (zoomed) font size, a rem against the root's - and scaled by
/// [`scale_length_for_zoom`]; a percentage or a viewport length stays as it
/// is (the painter resolves it against the already zoomed box).
#[derive(Debug, Clone, Copy)]
pub struct PaintZoom {
    zoom: f32,
    root_zoom: f32,
    em: f32,
    rem: f32,
}

impl PaintZoom {
    /// The zoom of node `node_id`, `None` when it is 1 (its paint lengths
    /// stay as declared; no font size is resolved then).
    #[must_use]
    pub fn of(styled_dom: &StyledDom, node_id: NodeId, node_state: &StyledNodeState) -> Option<Self> {
        let zoom = get_effective_zoom(styled_dom, node_id);
        if (zoom - 1.0).abs() <= f32::EPSILON {
            return None;
        }
        Some(Self {
            zoom,
            root_zoom: get_effective_zoom(styled_dom, NodeId::new(0)),
            em: get_element_font_size(styled_dom, node_id, node_state),
            rem: get_root_font_size(styled_dom, node_state),
        })
    }

    /// `v` under this zoom, in px (a percentage / viewport length as it is).
    #[must_use]
    pub fn length(
        &self,
        v: PixelValue,
    ) -> PixelValue {
        use azul_css::props::basic::{pixel::PixelValue, SizeMetric};
        match v.metric {
            SizeMetric::Percent
            | SizeMetric::Vw
            | SizeMetric::Vh
            | SizeMetric::Vmin
            | SizeMetric::Vmax => v,
            metric => PixelValue::px(scale_length_for_zoom(
                metric,
                v.to_pixels_internal(0.0, self.em, self.rem),
                self.zoom,
                self.root_zoom,
            )),
        }
    }

    /// Four corner radii under this zoom.
    #[must_use]
    pub fn border_radius(&self, r: StyleBorderRadius) -> StyleBorderRadius {
        StyleBorderRadius {
            top_left: self.length(r.top_left),
            top_right: self.length(r.top_right),
            bottom_right: self.length(r.bottom_right),
            bottom_left: self.length(r.bottom_left),
        }
    }

    /// The four border widths under this zoom (a side without a width keeps
    /// none).
    #[must_use]
    pub fn border_widths(
        &self,
        w: crate::solver3::display_list::StyleBorderWidths,
    ) -> crate::solver3::display_list::StyleBorderWidths {
        use azul_css::{
            css::CssPropertyValue,
            props::style::{
                LayoutBorderBottomWidth, LayoutBorderLeftWidth, LayoutBorderRightWidth,
                LayoutBorderTopWidth,
            },
        };
        macro_rules! side {
            ($v:expr, $Width:ident) => {
                $v.map(|v| match v {
                    CssPropertyValue::Exact(x) => CssPropertyValue::Exact($Width {
                        inner: self.length(x.inner),
                    }),
                    other => other,
                })
            };
        }
        crate::solver3::display_list::StyleBorderWidths {
            top: side!(w.top, LayoutBorderTopWidth),
            right: side!(w.right, LayoutBorderRightWidth),
            bottom: side!(w.bottom, LayoutBorderBottomWidth),
            left: side!(w.left, LayoutBorderLeftWidth),
        }
    }

    /// A box shadow's lengths under this zoom.
    #[must_use]
    pub fn box_shadow(
        &self,
        s: azul_css::props::style::box_shadow::StyleBoxShadow,
    ) -> azul_css::props::style::box_shadow::StyleBoxShadow {
        use azul_css::props::basic::pixel::PixelValueNoPercent;
        let z = |v: PixelValueNoPercent| PixelValueNoPercent::from(self.length(v.inner));
        azul_css::props::style::box_shadow::StyleBoxShadow {
            offset_x: z(s.offset_x),
            offset_y: z(s.offset_y),
            blur_radius: z(s.blur_radius),
            spread_radius: z(s.spread_radius),
            ..s
        }
    }
}

/// Bottom-up single-pass resolve of every node's font-size.
/// Parents are computed before children (DFS pre-order invariant
/// on `NodeId::index()`), so `em` inherits via the parent's
/// already-stored pixel value. `rem` reads from `sizes[0]` once
/// the root is populated (the root's own size resolves via the
/// `computed_values` short-circuit if set, otherwise DEFAULT).
///
/// Preserves the original resolution order exactly:
///
/// 1. `computed_values` binary search → if `FontSize` is pre- resolved to a px value, use that.
/// 2. Full cascade via `cache.get_font_size(...)`; if an explicit value is present, resolve with
///    context.
/// 3. `DEFAULT_FONT_SIZE` fallback — NOT `parent_font_size`, because the `computed_values`
///    short-circuit at step 1 is the cascade's inheritance channel (pre-populated for every
///    inheriting node).
fn compute_all_font_sizes_px(styled_dom: &StyledDom) -> Vec<f32> {
    use azul_css::props::{
        basic::length::SizeMetric,
        property::{CssProperty, CssPropertyType},
    };

    let n = styled_dom.node_data.len();
    let mut sizes = alloc::vec![DEFAULT_FONT_SIZE; n];
    if n == 0 {
        return sizes;
    }

    let data_container = styled_dom.node_data.as_container();
    let state_container = styled_dom.styled_nodes.as_container();
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let cache = &styled_dom.css_property_cache.ptr;

    for idx in 0..n {
        let dom_id = NodeId::new(idx);

        // Step 1: computed_values short-circuit (matches original).
        // Keyed lookup straight into the transposed store — no per-node vec to
        // materialise, and the bucket scan is over a handful of entries.
        if let Some(cv) = cache.computed_values.get(idx, CssPropertyType::FontSize) {
            {
                if let CssProperty::FontSize(css_val) = &cv.property {
                    if let Some(fs) = css_val.get_property() {
                        if fs.inner.metric == SizeMetric::Px {
                            sizes[idx] = fs.inner.number.get();
                            continue;
                        }
                    }
                }
            }
        }

        // Step 2: full cascade walk.
        let parent_font_size = hierarchy
            .get(dom_id)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
            .map_or(DEFAULT_FONT_SIZE, |p| sizes[p.index()]);
        let root_font_size = sizes[0];

        let Some(node_data) = data_container.internal.get(idx) else {
            sizes[idx] = DEFAULT_FONT_SIZE;
            continue;
        };
        let Some(styled) = state_container.internal.get(idx) else {
            sizes[idx] = DEFAULT_FONT_SIZE;
            continue;
        };
        let node_state = &styled.styled_node_state;

        // Step 2.5: compact cache fast path — avoids a full cascade walk
        // per node. The build-time pass has already resolved em/% to px,
        // so the raw u32 here is the final pixel value when set.
        let mut fast_fs: Option<f32> = None;
        let mut compact_said_inherit = false;
        if node_state.is_normal() {
            if let Some(ref cc) = cache.compact_cache {
                let raw = cc.get_font_size_raw(idx);
                if raw == azul_css::compact_cache::U32_SENTINEL
                    || raw == azul_css::compact_cache::U32_INHERIT
                    || raw == azul_css::compact_cache::U32_INITIAL
                {
                    compact_said_inherit = true;
                } else if let Some(pv) = azul_css::compact_cache::decode_pixel_value_u32(raw) {
                    // Already-resolved pixel value (em/% eliminated during build).
                    if pv.metric == SizeMetric::Px {
                        fast_fs = Some(pv.number.get());
                    } else {
                        // Shouldn't normally happen post-resolve, but fall through safely.
                        let context = ResolutionContext {
                            vertical_writing_mode: false,
                            element_font_size: DEFAULT_FONT_SIZE,
                            parent_font_size,
                            root_font_size,
                            containing_block_size: PhysicalSize::new(0.0, 0.0),
                            element_size: None,
                            viewport_size: document_size_of(styled_dom),
                        };
                        fast_fs =
                            Some(pv.resolve_with_context(&context, PropertyContext::FontSize));
                    }
                }
            }
        }
        if let Some(fs) = fast_fs {
            sizes[idx] = fs;
            continue;
        }
        if compact_said_inherit {
            sizes[idx] = parent_font_size;
            continue;
        }

        let resolved = cache
            .get_font_size(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
            .map(|v| {
                let context = ResolutionContext {
                    vertical_writing_mode: false,
                    element_font_size: DEFAULT_FONT_SIZE,
                    parent_font_size,
                    root_font_size,
                    containing_block_size: PhysicalSize::new(0.0, 0.0),
                    element_size: None,
                    viewport_size: document_size_of(styled_dom),
                };
                v.inner
                    .resolve_with_context(&context, PropertyContext::FontSize)
            });

        // Step 3: fallback to DEFAULT (matches original .unwrap_or).
        sizes[idx] = resolved.unwrap_or(DEFAULT_FONT_SIZE);
    }
    sizes
}

/// Un-memoised recursive resolution, used as the fallback for
/// non-normal pseudo-states in [`get_element_font_size`] and
/// directly by tests that bypass the StyledDom-scoped cache.
/// Keeps the original semantics verbatim.
fn resolve_font_size_slow(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
) -> f32 {
    resolve_font_size_slow_in_viewport(styled_dom, dom_id, node_state, document_size_of(styled_dom))
}

/// The size `styled_dom` is laid out in (`StyledDom::set_document_size`), zero for a document that
/// was not told: what a `font-size` in `vw` is resolved against where the cascade did not (one a
/// pseudo-state gives).
fn document_size_of(styled_dom: &StyledDom) -> PhysicalSize {
    styled_dom
        .css_property_cache
        .ptr
        .document_size
        .map_or(PhysicalSize::new(0.0, 0.0), |size| PhysicalSize::new(size.width, size.height))
}

/// How often a font size was resolved by the walk up the ancestor chain on
/// this thread ([`resolve_font_size_slow_in_viewport`]), which the memo is
/// there to spare (`audit_tests::a3_solver`).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static FONT_SIZE_WALKS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// [`resolve_font_size_slow`] with viewport units resolved against `viewport`.
fn resolve_font_size_slow_in_viewport(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
    viewport: PhysicalSize,
) -> f32 {
    #[cfg(test)]
    FONT_SIZE_WALKS.with(|n| n.set(n.get() + 1));
    // ITERATIVE resolution (was unbounded self-recursion up the parent chain, which
    // stack-overflowed on deeply nested DOMs and was O(N*depth)). We walk `parent_id`
    // in a loop to collect the ancestor chain, then resolve top-down so each node's
    // `em` inherits from its already-resolved parent. Result is identical to the old
    // recursive version for a well-formed tree, but bounded by the tree depth in
    // stack usage (a single Vec of ancestors instead of nested frames).
    //
    // Each ancestor is resolved against its OWN `styled_node_state` (previously the
    // recursion incorrectly threaded the *child's* state into parent/root resolution),
    // matching the sibling `get_parent_font_size` / `get_root_font_size` helpers.
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let states = styled_dom.styled_nodes.as_container();
    let root_id = NodeId::new(0);

    // Root font-size, resolved from NodeId(0) with no parent and root == DEFAULT
    // (mirrors the original: for node 0 the root branch returned DEFAULT directly).
    let root_font_size = if dom_id == root_id {
        DEFAULT_FONT_SIZE
    } else {
        let root_state = &states[root_id].styled_node_state;
        resolve_font_size_one(
            styled_dom,
            root_id,
            root_state,
            DEFAULT_FONT_SIZE,
            DEFAULT_FONT_SIZE,
            viewport,
        )
    };

    // Collect the ancestor chain: chain[0] == dom_id, chain.last() == topmost ancestor.
    let mut chain = Vec::new();
    let mut cur = Some(dom_id);
    while let Some(id) = cur {
        chain.push(id);
        cur = hierarchy
            .get(id)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
    }

    // Resolve top-down. The topmost ancestor has parent_font_size == DEFAULT; each
    // subsequent node inherits the previously-resolved value as its parent size.
    let mut parent_font_size = DEFAULT_FONT_SIZE;
    let mut resolved = DEFAULT_FONT_SIZE;
    for &id in chain.iter().rev() {
        // The target node keeps the caller-provided state (its own state, per the
        // public contract); ancestors use their own stored state.
        let this_state = if id == dom_id {
            node_state
        } else {
            &states[id].styled_node_state
        };
        let this_root_fs = if id == root_id {
            DEFAULT_FONT_SIZE
        } else {
            root_font_size
        };
        resolved = resolve_font_size_one(
            styled_dom,
            id,
            this_state,
            parent_font_size,
            this_root_fs,
            viewport,
        );
        parent_font_size = resolved;
    }
    resolved
}

/// Resolves a single node's font-size given its already-resolved `parent_font_size`
/// and `root_font_size`. Contains the per-node logic that the old recursive
/// `resolve_font_size_slow` applied at each frame (computed-values px short-circuit,
/// then a full cascade walk), with no recursion of its own. Viewport units
/// resolve against `viewport`.
fn resolve_font_size_one(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
    parent_font_size: f32,
    root_font_size: f32,
    viewport: PhysicalSize,
) -> f32 {
    let node_data = &styled_dom.node_data.as_container()[dom_id];
    let cache = &styled_dom.css_property_cache.ptr;

    if let Some(cv) = cache
        .computed_values
        .get(dom_id.index(), CssPropertyType::FontSize)
    {
        if let CssProperty::FontSize(css_val) = &cv.property {
            if let Some(fs) = css_val.get_property() {
                if fs.inner.metric == azul_css::props::basic::length::SizeMetric::Px {
                    return fs.inner.number.get();
                }
            }
        }
    }

    cache
        .get_font_size(node_data, &dom_id, node_state)
        .and_then(|v| v.get_property().copied())
        .map_or(DEFAULT_FONT_SIZE, |v| {
            let context = ResolutionContext {
                vertical_writing_mode: false,
                element_font_size: DEFAULT_FONT_SIZE,
                parent_font_size,
                root_font_size,
                containing_block_size: PhysicalSize::new(0.0, 0.0),
                element_size: None,
                viewport_size: viewport,
            };
            v.inner
                .resolve_with_context(&context, PropertyContext::FontSize)
        })
}

/// Helper function to get parent's computed font-size.
///
/// Retrieves the parent's own `StyledNodeState` so that pseudo-class-specific
/// font-size rules (e.g. `div:hover { font-size: 32px }`) are resolved
/// against the parent's actual state, not the child's.
#[must_use]
pub fn get_parent_font_size(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    _node_state: &StyledNodeState, // child's state — intentionally unused
) -> f32 {
    styled_dom
        .node_hierarchy
        .as_container()
        .get(dom_id)
        .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
        .map_or(DEFAULT_FONT_SIZE, |parent_id| {
            let parent_state = &styled_dom.styled_nodes.as_container()[parent_id].styled_node_state;
            get_element_font_size(styled_dom, parent_id, parent_state)
        })
}

/// Helper function to get root element's font-size.
///
/// Uses the root element's own `StyledNodeState` so that pseudo-class-specific
/// rules are resolved correctly regardless of which node triggered the call.
#[must_use]
pub fn get_root_font_size(styled_dom: &StyledDom, _node_state: &StyledNodeState) -> f32 {
    let root_id = NodeId::new(0);
    let root_state = &styled_dom.styled_nodes.as_container()[root_id].styled_node_state;
    get_element_font_size(styled_dom, root_id, root_state)
}

/// A value that can be Auto, Initial, Inherit, or an explicit value.
/// This preserves CSS cascade semantics better than Option<T>.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum MultiValue<T> {
    /// CSS 'auto' keyword
    #[default]
    Auto,
    /// CSS 'initial' keyword - use initial value
    Initial,
    /// CSS 'inherit' keyword - inherit from parent
    Inherit,
    /// Explicit value (e.g., "10px", "50%")
    Exact(T),
}

impl<T> MultiValue<T> {
    /// Returns true if this is an Auto value
    pub const fn is_auto(&self) -> bool {
        matches!(self, Self::Auto)
    }

    /// Returns true if this is an explicit value
    pub const fn is_exact(&self) -> bool {
        matches!(self, Self::Exact(_))
    }

    /// Gets the exact value if present
    pub fn exact(self) -> Option<T> {
        match self {
            Self::Exact(v) => Some(v),
            _ => None,
        }
    }

    /// Borrows the exact value if present
    pub const fn as_exact(&self) -> Option<&T> {
        match self {
            Self::Exact(v) => Some(v),
            _ => None,
        }
    }

    /// Gets the exact value or returns the provided default
    pub fn unwrap_or(self, default: T) -> T {
        match self {
            Self::Exact(v) => v,
            _ => default,
        }
    }

    /// Gets the exact value or returns `T::default()`
    pub fn unwrap_or_default(self) -> T
    where
        T: Default,
    {
        match self {
            Self::Exact(v) => v,
            _ => T::default(),
        }
    }

    /// Maps the inner value if Exact, otherwise returns self unchanged
    pub fn map<U, F>(self, f: F) -> MultiValue<U>
    where
        F: FnOnce(T) -> U,
    {
        match self {
            Self::Exact(v) => MultiValue::Exact(f(v)),
            Self::Auto => MultiValue::Auto,
            Self::Initial => MultiValue::Initial,
            Self::Inherit => MultiValue::Inherit,
        }
    }
}

// Implement helper methods for LayoutOverflow specifically
impl MultiValue<LayoutOverflow> {
    /// Returns true if this overflow value causes content to be clipped.
    /// This includes Hidden, Clip, Auto, and Scroll (all values except Visible).
    #[must_use]
    pub const fn is_clipped(&self) -> bool {
        matches!(
            self,
            Self::Exact(
                LayoutOverflow::Hidden
                    | LayoutOverflow::Clip
                    | LayoutOverflow::Auto
                    | LayoutOverflow::Scroll
            )
        )
    }

    #[must_use]
    pub const fn is_scroll(&self) -> bool {
        matches!(
            self,
            Self::Exact(LayoutOverflow::Scroll | LayoutOverflow::Auto)
        )
    }

    // +spec:overflow:3be57c - overflow:hidden disables user scrolling but programmatic scrolling
    // still works
    /// Does this value establish a SCROLL CONTAINER (css-overflow-3 §3.1)?
    /// `hidden | scroll | auto` — an `overflow: hidden` box is
    /// programmatically scrollable even though its user scrolling is
    /// disabled. The unset sentinel (initial = visible) does not.
    #[must_use]
    pub const fn is_scroll_container(&self) -> bool {
        matches!(
            self,
            Self::Exact(LayoutOverflow::Hidden | LayoutOverflow::Scroll | LayoutOverflow::Auto)
        )
    }

    /// Does this value allow scrolling DIRECTLY TRIGGERED BY THE USER
    /// (wheel, scrollbar, keyboard)? `hidden` does not.
    #[must_use]
    pub const fn allows_user_scrolling(&self) -> bool {
        matches!(
            self,
            Self::Exact(LayoutOverflow::Scroll | LayoutOverflow::Auto)
        )
    }

    #[must_use]
    pub const fn is_auto_overflow(&self) -> bool {
        matches!(self, Self::Exact(LayoutOverflow::Auto))
    }

    #[must_use]
    pub const fn is_hidden(&self) -> bool {
        matches!(self, Self::Exact(LayoutOverflow::Hidden))
    }

    #[must_use]
    pub const fn is_hidden_or_clip(&self) -> bool {
        matches!(
            self,
            Self::Exact(LayoutOverflow::Hidden | LayoutOverflow::Clip)
        )
    }

    #[must_use]
    pub const fn is_scroll_explicit(&self) -> bool {
        matches!(self, Self::Exact(LayoutOverflow::Scroll))
    }

    #[must_use]
    pub const fn is_clip(&self) -> bool {
        matches!(self, Self::Exact(LayoutOverflow::Clip))
    }

    #[must_use]
    pub const fn is_visible_or_clip(&self) -> bool {
        matches!(
            self,
            Self::Exact(LayoutOverflow::Visible | LayoutOverflow::Clip)
        )
    }

    /// True iff `overflow` is EXPLICITLY set to a value that establishes a block
    /// formatting context (CSS 2.2 §9.4.1: `hidden`/`scroll`/`auto`). `visible`,
    /// `clip`, and the unset/initial/inherit sentinel do NOT — the initial value
    /// is `visible`, so an unset overflow must not establish a BFC. Using
    /// `!is_visible_or_clip()` for this was wrong: the "not set" `MultiValue::Auto`
    /// sentinel is not visible/clip, so every plain block spuriously got a BFC on
    /// the slow cascade path (the fast path returns `Exact(Visible)` and did not).
    #[must_use]
    pub const fn establishes_bfc(&self) -> bool {
        matches!(
            self,
            Self::Exact(LayoutOverflow::Hidden | LayoutOverflow::Scroll | LayoutOverflow::Auto)
        )
    }

    // +spec:overflow:833078 - visible/clip compute to auto/hidden if other axis is scrollable
    /// Resolves the computed value per CSS Overflow 3 § 3.1:
    /// visible/clip values compute to auto/hidden (respectively)
    /// if the other axis is neither visible nor clip.
    ///
    /// The UNSET sentinel means the initial value `visible`, and the rule
    /// applies to it the same way: an unset axis computes to `auto` when the
    /// other axis is scrollable. The old catch-all left it unresolved, so on
    /// the slow path (pseudo-states / no compact cache) callers treated the
    /// axis as visible instead of a scroll container - the compact fast path
    /// (which always materializes `Exact`) disagreed.
    #[must_use]
    pub const fn resolve_computed(&self, other_axis: &Self) -> Self {
        let this = match self {
            Self::Exact(v) => *v,
            _ => LayoutOverflow::Visible,
        };
        let other = match other_axis {
            Self::Exact(v) => *v,
            _ => LayoutOverflow::Visible,
        };
        let resolved = this.resolve_computed(other);
        // Keep the sentinel when nothing changed (an unset axis stays unset
        // unless the rule upgrades it), so downstream unset-vs-explicit
        // distinctions (BFC establishment) are preserved.
        match self {
            Self::Exact(_) => Self::Exact(resolved),
            _ if !matches!(resolved, LayoutOverflow::Visible) => Self::Exact(resolved),
            _ => *self,
        }
    }
}

// Implement helper methods for LayoutPosition
impl MultiValue<LayoutPosition> {
    #[must_use]
    pub const fn is_absolute_or_fixed(&self) -> bool {
        matches!(
            self,
            Self::Exact(LayoutPosition::Absolute | LayoutPosition::Fixed)
        )
    }
}

// Implement helper methods for LayoutFloat
impl MultiValue<LayoutFloat> {
    #[must_use]
    pub const fn is_none(&self) -> bool {
        matches!(
            self,
            Self::Auto | Self::Initial | Self::Inherit | Self::Exact(LayoutFloat::None)
        )
    }
}

/// Helper macro to reduce boilerplate for simple CSS property getters
/// Returns the inner `PixelValue` wrapped in `MultiValue`
macro_rules! get_css_property_pixel {
    // Variant WITH compact cache fast path for the box length slots (`PxSlot`:
    // thousandths of a px, so the slot gives the declared number exactly)
    (
        $fn_name:ident, $cache_method:ident, $ua_property:expr,compact_i16 = $compact_method:ident
    ) => {
        #[must_use]
        pub fn $fn_name(
            styled_dom: &StyledDom,
            node_id: NodeId,
            node_state: &StyledNodeState,
        ) -> MultiValue<PixelValue> {
            // FAST PATH: compact cache for normal state (O(1) array lookup)
            if node_state.is_normal() {
                if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
                    let raw = cc.$compact_method(node_id.index());
                    if raw == azul_css::compact_cache::PX_SLOT_AUTO {
                        return MultiValue::Auto;
                    }
                    if raw == azul_css::compact_cache::PX_SLOT_INITIAL {
                        return MultiValue::Initial;
                    }
                    // A px length: the declared one, to the thousandth.
                    if let Some(length) = azul_css::compact_cache::px_slot_length(raw) {
                        return MultiValue::Exact(length);
                    }
                    // PX_SLOT_SENTINEL: a length the slot cannot hold (not
                    // px, or beyond 2 million px). The builder kept it beside
                    // the slots (A3-core-12): no cascade lookup per read.
                    if raw == azul_css::compact_cache::PX_SLOT_SENTINEL {
                        if let Some(length) = cc.px_overflow_of(node_id.index(), $ua_property) {
                            return MultiValue::Exact(length);
                        }
                    }
                    // PX_SLOT_INHERIT, or a sentinel without a kept length → slow path
                }
            }

            let node_data = &styled_dom.node_data.as_container()[node_id];

            let author_css = styled_dom
                .css_property_cache
                .ptr
                .$cache_method(node_data, &node_id, node_state);

            if let Some(ref val) = author_css {
                if val.is_auto() {
                    return MultiValue::Auto;
                }
                // The declared length: the number the compact slot gives
                // for it at rest too (it holds thousandths of a pixel, what
                // a declared length has), so a node reads one number in
                // every state: A3-core-12.
                if let Some(exact) = val.get_property().copied() {
                    return MultiValue::Exact(exact.inner);
                }
            }

            let ua_css = azul_core::ua_css::get_ua_property(&node_data.node_type, $ua_property);

            if let Some(ua_prop) = ua_css {
                if let Some(inner) = ua_prop.get_pixel_inner() {
                    return MultiValue::Exact(inner);
                }
            }

            MultiValue::Initial
        }
    };
}

/// Helper trait to extract `PixelValue` from any `CssProperty` variant
trait CssPropertyPixelInner {
    fn get_pixel_inner(&self) -> Option<PixelValue>;
}

impl CssPropertyPixelInner for CssProperty {
    fn get_pixel_inner(&self) -> Option<PixelValue> {
        match self {
            Self::Left(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::Right(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::Top(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::Bottom(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::MarginLeft(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::MarginRight(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::MarginTop(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::MarginBottom(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::PaddingLeft(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::PaddingRight(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::PaddingTop(CssPropertyValue::Exact(v)) => Some(v.inner),
            Self::PaddingBottom(CssPropertyValue::Exact(v)) => Some(v.inner),
            _ => None,
        }
    }
}

/// Generic macro for CSS properties with UA CSS fallback - returns `MultiValue`<T>
macro_rules! get_css_property {
    // Variant WITH compact cache fast path (for enum properties in Tier 1)
    ($fn_name:ident, $cache_method:ident, $return_type:ty, $ua_property:expr, compact = $compact_method:ident) => {
        #[must_use] pub fn $fn_name(
            styled_dom: &StyledDom,
            node_id: NodeId,
            node_state: &StyledNodeState,
        ) -> MultiValue<$return_type> {
            // FAST PATH: compact cache for normal state (O(1) array + bitshift)
            // NOTE (M12.7): skipping this fast path does NOT fix get_display_type's
            // divergence — the slow path / the `match get_display_type(...)` on the
            // LayoutDisplay enum (a niche-discriminant) mis-lifts too. So this isn't the
            // cache (unlike the font-size fix); it's the deeper niche/enum decode. Kept.
            if node_state.is_normal() {
                if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
                    return MultiValue::Exact(cc.$compact_method(node_id.index()));
                }
            }

            // SLOW PATH: full cascade resolution
            let node_data = &styled_dom.node_data.as_container()[node_id];

            // 1. Check author CSS first
            let author_css = styled_dom
                .css_property_cache
                .ptr
                .$cache_method(node_data, &node_id, node_state);

            if let Some(val) = author_css.and_then(|v| v.get_property().cloned()) {
                return MultiValue::Exact(val);
            }

            // 2. Check User Agent CSS
            let ua_css = azul_core::ua_css::get_ua_property(&node_data.node_type, $ua_property);

            if let Some(ua_prop) = ua_css {
                if let Some(val) = extract_property_value::<$return_type>(ua_prop) {
                    return MultiValue::Exact(val);
                }
            }

            // 3. Fallback to Auto (not set)
            MultiValue::Auto
        }
    };
    // Variant WITH compact cache for u32-encoded dimension enums (LayoutWidth/LayoutHeight)
    // These types have Auto, Px(PixelValue), MinContent, MaxContent, Calc variants
    ($fn_name:ident, $cache_method:ident, $return_type:ty, $ua_property:expr, compact_u32_dim = $compact_raw_method:ident, $px_variant:path, $auto_variant:path, $min_content_variant:path, $max_content_variant:path) => {
        #[must_use] pub fn $fn_name(
            styled_dom: &StyledDom,
            node_id: NodeId,
            node_state: &StyledNodeState,
        ) -> MultiValue<$return_type> {
            // FAST PATH: compact cache for normal state
            if node_state.is_normal() {
                if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
                    let raw = cc.$compact_raw_method(node_id.index());
                    match raw {
                        azul_css::compact_cache::U32_AUTO => return MultiValue::Auto,
                        azul_css::compact_cache::U32_INITIAL => return MultiValue::Initial,
                        azul_css::compact_cache::U32_NONE => return MultiValue::Auto,
                        azul_css::compact_cache::U32_MIN_CONTENT => return MultiValue::Exact($min_content_variant),
                        azul_css::compact_cache::U32_MAX_CONTENT => return MultiValue::Exact($max_content_variant),
                        azul_css::compact_cache::U32_SENTINEL | azul_css::compact_cache::U32_INHERIT => {
                            // fall through to slow path
                        }
                        _ => {
                            // Valid encoded pixel value
                            if let Some(pv) = azul_css::compact_cache::decode_pixel_value_u32(raw) {
                                return MultiValue::Exact($px_variant(pv));
                            }
                            // decode failed → slow path
                        }
                    }
                }
            }

            // SLOW PATH: full cascade resolution
            let node_data = &styled_dom.node_data.as_container()[node_id];

            let author_css = styled_dom
                .css_property_cache
                .ptr
                .$cache_method(node_data, &node_id, node_state);

            if let Some(val) = author_css.and_then(|v| v.get_property().cloned()) {
                return MultiValue::Exact(val);
            }

            let ua_css = azul_core::ua_css::get_ua_property(&node_data.node_type, $ua_property);

            if let Some(ua_prop) = ua_css {
                if let Some(val) = extract_property_value::<$return_type>(ua_prop) {
                    return MultiValue::Exact(val);
                }
            }

            MultiValue::Auto
        }
    };
    // Variant WITH compact cache for u32-encoded dimension structs (LayoutMinWidth etc.)
    // These types are struct { inner: PixelValue }
    ($fn_name:ident, $cache_method:ident, $return_type:ty, $ua_property:expr, compact_u32_struct = $compact_raw_method:ident) => {
        #[must_use] pub fn $fn_name(
            styled_dom: &StyledDom,
            node_id: NodeId,
            node_state: &StyledNodeState,
        ) -> MultiValue<$return_type> {
            // FAST PATH: compact cache for normal state
            if node_state.is_normal() {
                if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
                    let raw = cc.$compact_raw_method(node_id.index());
                    match raw {
                        azul_css::compact_cache::U32_AUTO | azul_css::compact_cache::U32_NONE => return MultiValue::Auto,
                        azul_css::compact_cache::U32_INITIAL => return MultiValue::Initial,
                        azul_css::compact_cache::U32_SENTINEL | azul_css::compact_cache::U32_INHERIT => {
                            // fall through to slow path
                        }
                        _ => {
                            if let Some(pv) = azul_css::compact_cache::decode_pixel_value_u32(raw) {
                                return MultiValue::Exact(
                                    <$return_type as azul_css::props::PixelValueTaker>::from_pixel_value(pv)
                                );
                            }
                        }
                    }
                }
            }

            // SLOW PATH
            let node_data = &styled_dom.node_data.as_container()[node_id];

            let author_css = styled_dom
                .css_property_cache
                .ptr
                .$cache_method(node_data, &node_id, node_state);

            if let Some(val) = author_css.and_then(|v| v.get_property().cloned()) {
                return MultiValue::Exact(val);
            }

            let ua_css = azul_core::ua_css::get_ua_property(&node_data.node_type, $ua_property);

            if let Some(ua_prop) = ua_css {
                if let Some(val) = extract_property_value::<$return_type>(ua_prop) {
                    return MultiValue::Exact(val);
                }
            }

            MultiValue::Auto
        }
    };
    // Variant WITHOUT compact cache (original behavior)
    ($fn_name:ident, $cache_method:ident, $return_type:ty, $ua_property:expr) => {
        #[must_use] pub fn $fn_name(
            styled_dom: &StyledDom,
            node_id: NodeId,
            node_state: &StyledNodeState,
        ) -> MultiValue<$return_type> {
            let node_data = &styled_dom.node_data.as_container()[node_id];

            // 1. Check author CSS first
            let author_css = styled_dom
                .css_property_cache
                .ptr
                .$cache_method(node_data, &node_id, node_state);

            if let Some(val) = author_css.and_then(|v| v.get_property().cloned()) {
                return MultiValue::Exact(val);
            }

            // 2. Check User Agent CSS
            let ua_css = azul_core::ua_css::get_ua_property(&node_data.node_type, $ua_property);

            if let Some(ua_prop) = ua_css {
                if let Some(val) = extract_property_value::<$return_type>(ua_prop) {
                    return MultiValue::Exact(val);
                }
            }

            // 3. Fallback to Auto (not set)
            MultiValue::Auto
        }
    };
}

/// Helper trait to extract typed values from UA CSS properties
trait ExtractPropertyValue<T> {
    fn extract(&self) -> Option<T>;
}

fn extract_property_value<T>(prop: &CssProperty) -> Option<T>
where
    CssProperty: ExtractPropertyValue<T>,
{
    prop.extract()
}

// Implement extraction for all layout types

impl ExtractPropertyValue<azul_css::props::style::transform::StyleAppRegion> for CssProperty {
    fn extract(&self) -> Option<azul_css::props::style::transform::StyleAppRegion> {
        match self {
            Self::AppRegion(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<azul_css::props::style::spatial_nav::StyleSpatialNavigationAction>
    for CssProperty
{
    fn extract(&self) -> Option<azul_css::props::style::spatial_nav::StyleSpatialNavigationAction> {
        match self {
            Self::SpatialNavigationAction(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<azul_css::props::style::spatial_nav::StyleSpatialNavigationFunction>
    for CssProperty
{
    fn extract(
        &self,
    ) -> Option<azul_css::props::style::spatial_nav::StyleSpatialNavigationFunction> {
        match self {
            Self::SpatialNavigationFunction(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<azul_css::props::style::spatial_nav::StyleSpatialNavigationContain>
    for CssProperty
{
    fn extract(
        &self,
    ) -> Option<azul_css::props::style::spatial_nav::StyleSpatialNavigationContain> {
        match self {
            Self::SpatialNavigationContain(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutWidth> for CssProperty {
    fn extract(&self) -> Option<LayoutWidth> {
        match self {
            Self::Width(CssPropertyValue::Exact(v)) => Some(v.clone()),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutHeight> for CssProperty {
    fn extract(&self) -> Option<LayoutHeight> {
        match self {
            Self::Height(CssPropertyValue::Exact(v)) => Some(v.clone()),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutMinWidth> for CssProperty {
    fn extract(&self) -> Option<LayoutMinWidth> {
        match self {
            Self::MinWidth(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutMinHeight> for CssProperty {
    fn extract(&self) -> Option<LayoutMinHeight> {
        match self {
            Self::MinHeight(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutMaxWidth> for CssProperty {
    fn extract(&self) -> Option<LayoutMaxWidth> {
        match self {
            Self::MaxWidth(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutMaxHeight> for CssProperty {
    fn extract(&self) -> Option<LayoutMaxHeight> {
        match self {
            Self::MaxHeight(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutDisplay> for CssProperty {
    fn extract(&self) -> Option<LayoutDisplay> {
        match self {
            Self::Display(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutWritingMode> for CssProperty {
    fn extract(&self) -> Option<LayoutWritingMode> {
        match self {
            Self::WritingMode(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutFlexWrap> for CssProperty {
    fn extract(&self) -> Option<LayoutFlexWrap> {
        match self {
            Self::FlexWrap(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutJustifyContent> for CssProperty {
    fn extract(&self) -> Option<LayoutJustifyContent> {
        match self {
            Self::JustifyContent(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleTextAlign> for CssProperty {
    fn extract(&self) -> Option<StyleTextAlign> {
        match self {
            Self::TextAlign(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutFloat> for CssProperty {
    fn extract(&self) -> Option<LayoutFloat> {
        match self {
            Self::Float(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutClear> for CssProperty {
    fn extract(&self) -> Option<LayoutClear> {
        match self {
            Self::Clear(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutOverflow> for CssProperty {
    fn extract(&self) -> Option<LayoutOverflow> {
        match self {
            Self::OverflowX(CssPropertyValue::Exact(v))
            | Self::OverflowY(CssPropertyValue::Exact(v))
            | Self::OverflowBlock(CssPropertyValue::Exact(v))
            | Self::OverflowInline(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutPosition> for CssProperty {
    fn extract(&self) -> Option<LayoutPosition> {
        match self {
            Self::Position(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutBoxSizing> for CssProperty {
    fn extract(&self) -> Option<LayoutBoxSizing> {
        match self {
            Self::BoxSizing(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<PixelValue> for CssProperty {
    fn extract(&self) -> Option<PixelValue> {
        self.get_pixel_inner()
    }
}

impl ExtractPropertyValue<LayoutFlexDirection> for CssProperty {
    fn extract(&self) -> Option<LayoutFlexDirection> {
        match self {
            Self::FlexDirection(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutAlignItems> for CssProperty {
    fn extract(&self) -> Option<LayoutAlignItems> {
        match self {
            Self::AlignItems(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutAlignContent> for CssProperty {
    fn extract(&self) -> Option<LayoutAlignContent> {
        match self {
            Self::AlignContent(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleFontWeight> for CssProperty {
    fn extract(&self) -> Option<StyleFontWeight> {
        match self {
            Self::FontWeight(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleFontStyle> for CssProperty {
    fn extract(&self) -> Option<StyleFontStyle> {
        match self {
            Self::FontStyle(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleVisibility> for CssProperty {
    fn extract(&self) -> Option<StyleVisibility> {
        match self {
            Self::Visibility(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleWhiteSpace> for CssProperty {
    fn extract(&self) -> Option<StyleWhiteSpace> {
        match self {
            Self::WhiteSpace(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleDirection> for CssProperty {
    fn extract(&self) -> Option<StyleDirection> {
        match self {
            Self::Direction(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleUnicodeBidi> for CssProperty {
    fn extract(&self) -> Option<StyleUnicodeBidi> {
        match self {
            Self::UnicodeBidi(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleTextBoxTrim> for CssProperty {
    fn extract(&self) -> Option<StyleTextBoxTrim> {
        match self {
            Self::TextBoxTrim(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleTextBoxEdge> for CssProperty {
    fn extract(&self) -> Option<StyleTextBoxEdge> {
        match self {
            Self::TextBoxEdge(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleDominantBaseline> for CssProperty {
    fn extract(&self) -> Option<StyleDominantBaseline> {
        match self {
            Self::DominantBaseline(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleAlignmentBaseline> for CssProperty {
    fn extract(&self) -> Option<StyleAlignmentBaseline> {
        match self {
            Self::AlignmentBaseline(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleBaselineSource> for CssProperty {
    fn extract(&self) -> Option<StyleBaselineSource> {
        match self {
            Self::BaselineSource(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleLineFitEdge> for CssProperty {
    fn extract(&self) -> Option<StyleLineFitEdge> {
        match self {
            Self::LineFitEdge(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleInitialLetterAlign> for CssProperty {
    fn extract(&self) -> Option<StyleInitialLetterAlign> {
        match self {
            Self::InitialLetterAlign(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleInitialLetterWrap> for CssProperty {
    fn extract(&self) -> Option<StyleInitialLetterWrap> {
        match self {
            Self::InitialLetterWrap(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleScrollbarGutter> for CssProperty {
    fn extract(&self) -> Option<StyleScrollbarGutter> {
        match self {
            Self::ScrollbarGutter(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleOverflowClipMargin> for CssProperty {
    fn extract(&self) -> Option<StyleOverflowClipMargin> {
        match self {
            Self::OverflowClipMargin(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleVerticalAlign> for CssProperty {
    fn extract(&self) -> Option<StyleVerticalAlign> {
        match self {
            Self::VerticalAlign(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

get_css_property!(
    get_writing_mode,
    get_writing_mode,
    LayoutWritingMode,
    CssPropertyType::WritingMode,
    compact = get_writing_mode
);

get_css_property!(
    get_css_width,
    get_width,
    LayoutWidth,
    CssPropertyType::Width,
    compact_u32_dim = get_width_raw,
    LayoutWidth::Px,
    LayoutWidth::Auto,
    LayoutWidth::MinContent,
    LayoutWidth::MaxContent
);

get_css_property!(
    get_css_height,
    get_height,
    LayoutHeight,
    CssPropertyType::Height,
    compact_u32_dim = get_height_raw,
    LayoutHeight::Px,
    LayoutHeight::Auto,
    LayoutHeight::MinContent,
    LayoutHeight::MaxContent
);

get_css_property!(
    get_wrap,
    get_flex_wrap,
    LayoutFlexWrap,
    CssPropertyType::FlexWrap,
    compact = get_flex_wrap
);

get_css_property!(
    get_justify_content,
    get_justify_content,
    LayoutJustifyContent,
    CssPropertyType::JustifyContent,
    compact = get_justify_content
);

get_css_property!(
    get_text_align,
    get_text_align,
    StyleTextAlign,
    CssPropertyType::TextAlign,
    compact = get_text_align
);

get_css_property!(
    get_float_declared,
    get_float,
    LayoutFloat,
    CssPropertyType::Float,
    compact = get_float
);

/// `float` as the float layout of CSS 2.1 9.5 reads it: `left`, `right` or
/// `none`. `float: footnote` (CSS Generated Content for Paged Media) is none
/// of its floats - nothing flows around a footnote - so it reads as `none`
/// here; [`is_footnote`] is the reader of that value.
#[must_use]
pub fn get_float(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<LayoutFloat> {
    match get_float_declared(styled_dom, node_id, node_state) {
        MultiValue::Exact(LayoutFloat::Footnote) => MultiValue::Exact(LayoutFloat::None),
        other => other,
    }
}

/// Whether `node_id` is a FOOTNOTE: an element with `float: footnote` in a
/// document that is being laid out on paged media.
///
/// CSS Generated Content for Paged Media, "Footnotes": "An element becomes
/// a footnote by applying `float: footnote` to that element. [...] The
/// footnote element is removed from the flow". The engine lays such an
/// element out as an out-of-flow box (see [`get_position`]) that the page
/// slicer draws at the bottom of the page its place in the flow lands on
/// (`solver3::footnotes`).
///
/// Choices of this implementation, the draft says nothing on them:
/// - in continuous media (a window) the value behaves as `float: none` and
///   the element stays in the flow where it is written - that module is for
///   paged media only;
/// - an element that is `position: absolute` or `fixed` is positioned by
///   its insets and is no footnote, and neither is the root element.
#[must_use]
pub fn is_footnote(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    if !styled_dom.css_property_cache.ptr.paged_footnotes.get() {
        return false;
    }
    declares_footnote(styled_dom, node_id)
}

/// [`is_footnote`] without the question whether the media is paged: the
/// element has `float: footnote`, a parent, and no `position: absolute` or
/// `fixed` of its own.
#[must_use]
pub fn declares_footnote(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    let styled_nodes = styled_dom.styled_nodes.as_container();
    let Some(styled) = styled_nodes.get(node_id) else {
        return false;
    };
    let state = &styled.styled_node_state;
    matches!(
        get_float_declared(styled_dom, node_id, state),
        MultiValue::Exact(LayoutFloat::Footnote)
    ) && !get_position_declared(styled_dom, node_id, state).is_absolute_or_fixed()
        && styled_dom
            .node_hierarchy
            .as_container()
            .get(node_id)
            .is_some_and(|n| n.parent_id().is_some())
}

get_css_property!(
    get_clear,
    get_clear,
    LayoutClear,
    CssPropertyType::Clear,
    compact = get_clear
);

get_css_property!(
    get_overflow_x_declared,
    get_overflow_x,
    LayoutOverflow,
    CssPropertyType::OverflowX,
    compact = get_overflow_x
);

get_css_property!(
    get_overflow_y_declared,
    get_overflow_y,
    LayoutOverflow,
    CssPropertyType::OverflowY,
    compact = get_overflow_y
);

/// The COMPUTED `overflow-x` (CSS Overflow 3 §3.1): a `visible` or `clip`
/// computes to `auto` or `hidden` when `overflow-y` is neither of those, so
/// `overflow-y: auto` alone makes a box a scroll container on both axes.
///
/// Every reader wants this value - taffy's per-axis overflow, the clip, the
/// scroll-container and BFC checks - and handing out the specified one made
/// each of them decide the axis the author left unset differently. A row
/// wider than an `overflow-y: auto` flex item went to taffy as horizontally
/// VISIBLE, so its width leaked into the flex container's content size and
/// the viewport scrolled it (177px of sideways travel on the `AzWidgets` page).
#[must_use]
pub fn get_overflow_x(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<LayoutOverflow> {
    specified_overflow_x(styled_dom, node_id, node_state)
        .resolve_computed(&specified_overflow_y(styled_dom, node_id, node_state))
}

/// The COMPUTED `overflow-y`; see [`get_overflow_x`].
#[must_use]
pub fn get_overflow_y(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<LayoutOverflow> {
    specified_overflow_y(styled_dom, node_id, node_state)
        .resolve_computed(&specified_overflow_x(styled_dom, node_id, node_state))
}

// +spec:overflow:17654b - overflow-block and overflow-inline logical properties resolve to physical
// overflow based on writing mode
/// Specified physical `overflow-x`, with the css-overflow-3 logical fallback:
/// when the physical property is unset, a declared `overflow-inline`
/// (horizontal writing modes) or `overflow-block` (vertical) supplies the
/// value. On the compact fast path the mapping already happened at build
/// time, in declaration order (equal-specificity last-wins); this slow-path
/// fallback uses "physical if declared, else logical" as the cascade
/// approximation.
fn specified_overflow_x(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<LayoutOverflow> {
    let phys = get_overflow_x_declared(styled_dom, node_id, node_state);
    if matches!(phys, MultiValue::Exact(_)) {
        return phys;
    }
    let vertical = matches!(
        get_writing_mode(styled_dom, node_id, node_state),
        MultiValue::Exact(LayoutWritingMode::VerticalRl | LayoutWritingMode::VerticalLr)
    );
    let logical = if vertical {
        get_overflow_block(styled_dom, node_id, node_state)
    } else {
        get_overflow_inline(styled_dom, node_id, node_state)
    };
    if matches!(logical, MultiValue::Exact(_)) {
        logical
    } else {
        phys
    }
}

/// CSS Overflow 3 §3.3: the ROOT element's overflow is applied to the
/// VIEWPORT, and there `visible` must be read as `auto` and `clip` as
/// `hidden` - the viewport is what scrolls a page that is taller than the
/// window. The root element is node 0 of its DOM.
///
/// It is applied ONLY where the scrollport is decided
/// ([`crate::solver3::cache::compute_scrollbar_info_core`]). The root's own
/// clip, hit testing and pagination keep reading the declared value: applied
/// to every reader, the rule turned every page into a clipping box and
/// reddened pagination, hit testing and margin escape alike.
pub(crate) const fn apply_viewport_overflow_rule(
    node_id: NodeId,
    value: MultiValue<LayoutOverflow>,
) -> MultiValue<LayoutOverflow> {
    if node_id.index() != 0 {
        return value;
    }
    match value {
        MultiValue::Exact(LayoutOverflow::Visible) => MultiValue::Exact(LayoutOverflow::Auto),
        MultiValue::Exact(LayoutOverflow::Clip) => MultiValue::Exact(LayoutOverflow::Hidden),
        // Nothing declared: the initial value IS `visible`, so the viewport
        // rule applies to it too.
        MultiValue::Auto | MultiValue::Initial => MultiValue::Exact(LayoutOverflow::Auto),
        other => other,
    }
}

/// Specified physical `overflow-y`; see [`specified_overflow_x`] for the
/// logical fallback.
fn specified_overflow_y(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<LayoutOverflow> {
    let phys = get_overflow_y_declared(styled_dom, node_id, node_state);
    if matches!(phys, MultiValue::Exact(_)) {
        return phys;
    }
    let vertical = matches!(
        get_writing_mode(styled_dom, node_id, node_state),
        MultiValue::Exact(LayoutWritingMode::VerticalRl | LayoutWritingMode::VerticalLr)
    );
    let logical = if vertical {
        get_overflow_inline(styled_dom, node_id, node_state)
    } else {
        get_overflow_block(styled_dom, node_id, node_state)
    };
    if matches!(logical, MultiValue::Exact(_)) {
        logical
    } else {
        phys
    }
}

// +spec:overflow:17654b - overflow-block and overflow-inline logical properties resolve to physical
// overflow based on writing mode
get_css_property!(
    get_overflow_block,
    get_overflow_block,
    LayoutOverflow,
    CssPropertyType::OverflowBlock
);

get_css_property!(
    get_overflow_inline,
    get_overflow_inline,
    LayoutOverflow,
    CssPropertyType::OverflowInline
);

get_css_property!(
    get_position_declared,
    get_position,
    LayoutPosition,
    CssPropertyType::Position,
    compact = get_position
);

/// `position` as the layout reads it: the declared value - and `absolute`
/// for a footnote of paged media ([`is_footnote`]).
///
/// A footnote "is removed from the flow" (CSS Generated Content for Paged
/// Media, "Footnotes") and placed by where it would have stood in it, which
/// is what an absolutely positioned box with `auto` insets is (CSS 2.1
/// 10.6.4, the static position). Reading it as one here makes every part of
/// the layout that takes absolute boxes out of the flow - the tree's
/// blockification, the block and inline formatting contexts, the intrinsic
/// sizes, the paint order - take the footnote out the same way;
/// `positioning::position_out_of_flow_elements` then sizes and places it as
/// a footnote, not by its insets.
#[must_use]
pub fn get_position(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<LayoutPosition> {
    let declared = get_position_declared(styled_dom, node_id, node_state);
    if styled_dom.css_property_cache.ptr.paged_footnotes.get()
        && declares_footnote(styled_dom, node_id)
    {
        return MultiValue::Exact(LayoutPosition::Absolute);
    }
    declared
}

get_css_property!(
    get_css_box_sizing,
    get_box_sizing,
    LayoutBoxSizing,
    CssPropertyType::BoxSizing,
    compact = get_box_sizing
);

get_css_property!(
    get_flex_direction,
    get_flex_direction,
    LayoutFlexDirection,
    CssPropertyType::FlexDirection,
    compact = get_flex_direction
);

get_css_property!(
    get_align_items,
    get_align_items,
    LayoutAlignItems,
    CssPropertyType::AlignItems,
    compact = get_align_items
);

get_css_property!(
    get_align_content,
    get_align_content,
    LayoutAlignContent,
    CssPropertyType::AlignContent,
    compact = get_align_content
);

get_css_property!(
    get_font_weight_property,
    get_font_weight,
    StyleFontWeight,
    CssPropertyType::FontWeight,
    compact = get_font_weight
);

/// The COMPUTED `font-weight` of a node: `bolder` / `lighter` resolved
/// against the parent's computed weight (CSS Fonts 4 section 2.2,
/// `StyleFontWeight::computed`). The ONE weight reader of the layout: the font
/// stack of a run, the chain collection and its dedup key.
///
/// The compact cache (resting state) holds the computed number already; the
/// cascade (any other state) answers with the node's OWN keyword - a
/// descendant never inherits the keyword (it reads the number through
/// `computed_values`), so the keyword is resolved here against the parent.
#[must_use]
pub fn get_computed_font_weight(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> StyleFontWeight {
    let own = match get_font_weight_property(styled_dom, node_id, node_state) {
        MultiValue::Exact(weight) => weight,
        _ => StyleFontWeight::NORMAL,
    };
    if !own.is_relative() {
        return own;
    }
    let parent_weight = styled_dom
        .node_hierarchy
        .as_container()
        .get(node_id)
        .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
        .map_or(StyleFontWeight::NORMAL, |parent_id| {
            let parent_state = &styled_dom.styled_nodes.as_container()[parent_id].styled_node_state;
            get_computed_font_weight(styled_dom, parent_id, parent_state)
        });
    own.computed(parent_weight)
}

get_css_property!(
    get_font_style_property,
    get_font_style,
    StyleFontStyle,
    CssPropertyType::FontStyle,
    compact = get_font_style
);

/// The `font-stretch` of a node in percent (100 is `normal`): the compact
/// slot in the normal state, the cascade in any other (as the weight and the
/// style are read), inherited, the initial value 100.
#[must_use]
pub fn get_font_stretch_percent(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> f32 {
    let cache = &styled_dom.css_property_cache.ptr;
    if node_state.is_normal() {
        if let Some(cc) = cache.compact_cache.as_ref() {
            return cc.get_font_stretch(node_id.index()).percent();
        }
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    cache
        .get_font_stretch(node_data, &node_id, node_state)
        .and_then(|v| v.get_property().copied())
        .map_or(100.0, |stretch| stretch.percent())
}

/// Whether the node draws a variable face at its used font size
/// (`font-optical-sizing: auto`, the initial value) and not at the face's
/// own optical size (`none`). Rare to declare: a DOM that declares no
/// `font-optical-sizing` anywhere (`DOM_HAS_FONT_OPTICAL_SIZING` clear) skips
/// the cascade walk.
#[must_use]
pub fn font_optical_sizing_is_auto(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> bool {
    let cache = &styled_dom.css_property_cache.ptr;
    if cache.compact_cache.as_ref().is_some_and(|cc| {
        !cc.dom_declared(azul_css::compact_cache::DOM_HAS_FONT_OPTICAL_SIZING)
    }) {
        return true;
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    cache
        .get_font_optical_sizing(node_data, &node_id, node_state)
        .and_then(|v| v.get_property().copied())
        .is_none_or(|sizing| {
            sizing == azul_css::props::basic::font_variation::StyleFontOpticalSizing::Auto
        })
}

/// The explicit `font-variation-settings` of a node, `(tag, value)` in the
/// order written (a tag written twice keeps its last value, which the request
/// applies); empty for `normal`. Rare to declare: a DOM that declares none
/// anywhere (`DOM_HAS_FONT_VARIATION_SETTINGS` clear) skips the cascade walk.
#[must_use]
pub fn get_font_variation_settings_list(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Vec<([u8; 4], f32)> {
    let cache = &styled_dom.css_property_cache.ptr;
    if cache.compact_cache.as_ref().is_some_and(|cc| {
        !cc.dom_declared(azul_css::compact_cache::DOM_HAS_FONT_VARIATION_SETTINGS)
    }) {
        return Vec::new();
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    cache
        .get_font_variation_settings(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map_or_default(azul_css::props::basic::font_variation::StyleFontVariationSettings::variations)
}

/// The weight `weight` becomes under the user's "Bold text" setting (`SystemStyle::preferences`):
/// the platform's own adjustment added (Android's `fontWeightAdjustment`, 300), capped at 1000;
/// unchanged without the setting, and in a document no window adopted.
#[must_use]
pub fn weight_under_bold_text(styled_dom: &StyledDom, weight: f32) -> f32 {
    let step = styled_dom
        .css_property_cache
        .ptr
        .dynamic_context
        .as_deref()
        .map_or(0, |context| context.preferences.bold_weight_step());
    if step <= 0 {
        weight
    } else {
        (weight + f32::from(step)).min(1000.0)
    }
}

/// What the node asks of its faces - the exact weight (`bolder` and
/// `lighter` resolved against the parent's, the "Bold text" step added), the stretch, the style with the
/// angle of an `oblique`, and the explicit `font-variation-settings` - and
/// nothing of its font size: the optical size is added where the size is
/// known ([`font_optical_sizing_is_auto`], [`FontRequest::at_font_size`]).
///
/// THE one place a node's request is read: the style a run shapes with
/// ([`get_style_properties_for_state_with`]) and the font-stack collector
/// ([`collect_font_stacks_from_styled_dom_in_viewport`]) both go through it, so
/// the key a run shapes with is the key the collector resolved.
#[must_use]
pub fn font_request_of_node(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> FontRequest {
    let weight = get_computed_font_weight(styled_dom, node_id, node_state);
    let request = FontRequest::default()
        .with_weight(weight_under_bold_text(styled_dom, weight.number()))
        .with_stretch(get_font_stretch_percent(styled_dom, node_id, node_state));
    let request = match get_font_style_property(styled_dom, node_id, node_state) {
        MultiValue::Exact(StyleFontStyle::Italic) => request.with_style(FontStyle::Italic),
        MultiValue::Exact(StyleFontStyle::Oblique(degrees)) => request.with_oblique(degrees.get()),
        _ => request,
    };
    let settings = get_font_variation_settings_list(styled_dom, node_id, node_state);
    if settings.is_empty() {
        request
    } else {
        request.with_settings(&settings)
    }
}

/// A hash of what a node asks through the two font properties that have no compact slot: its
/// `font-variation-settings` and whether it draws a variable face at its font size
/// (`font-optical-sizing`). The caches that decide from the compact cache alone (the font
/// requirements of a layout pass, the collected inline content of a formatting context) fold it in
/// for a document that declares one of them (the compact flags), so that a restyle that moves only
/// a setting is a change to them; a document that declares neither never asks.
#[must_use]
pub(crate) fn font_variation_inputs_hash(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> u64 {
    use core::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (tag, value) in get_font_variation_settings_list(styled_dom, node_id, node_state) {
        tag.hash(&mut hasher);
        value.to_bits().hash(&mut hasher);
    }
    font_optical_sizing_is_auto(styled_dom, node_id, node_state).hash(&mut hasher);
    hasher.finish()
}

/// Every flag of a text property that has no compact slot and that only some documents declare
/// (the `DOM_HAS_*` flags): when a document declares one of them anywhere, what its nodes ask
/// through them is read from the cascade ([`rare_text_inputs_hash`]).
pub(crate) const RARE_TEXT_FLAGS: u64 = azul_css::compact_cache::DOM_HAS_FONT_VARIATION_SETTINGS
    | azul_css::compact_cache::DOM_HAS_FONT_OPTICAL_SIZING
    | azul_css::compact_cache::DOM_HAS_FONT_KERNING
    | azul_css::compact_cache::DOM_HAS_FONT_VARIANT_LIGATURES
    | azul_css::compact_cache::DOM_HAS_FONT_VARIANT_EAST_ASIAN
    | azul_css::compact_cache::DOM_HAS_FONT_VARIANT_NUMERIC
    | azul_css::compact_cache::DOM_HAS_FONT_VARIANT_CAPS
    | azul_css::compact_cache::DOM_HAS_FONT_FEATURE_SETTINGS
    | azul_css::compact_cache::DOM_HAS_FONT_SYNTHESIS
    | azul_css::compact_cache::DOM_HAS_FONT_VARIANT_POSITION
    | azul_css::compact_cache::DOM_HAS_TEXT_RENDERING
    | azul_css::compact_cache::DOM_HAS_TEXT_DECORATION_COLOR
    | azul_css::compact_cache::DOM_HAS_TEXT_DECORATION_THICKNESS
    | azul_css::compact_cache::DOM_HAS_TEXT_DECORATION_STYLE
    | azul_css::compact_cache::DOM_HAS_TEXT_UNDERLINE_OFFSET
    | azul_css::compact_cache::DOM_HAS_TEXT_UNDERLINE_POSITION
    | azul_css::compact_cache::DOM_HAS_HANGING_PUNCTUATION
    | azul_css::compact_cache::DOM_HAS_TEXT_COMBINE_UPRIGHT;

/// A hash of what a node asks through the text properties that have no compact slot (the
/// [`RARE_TEXT_FLAGS`]): the variation settings and the optical sizing
/// ([`font_variation_inputs_hash`]), the kerning, the ligatures, the East Asian forms, the
/// numeric and caps variants, the feature settings, the synthesis switches, the position forms,
/// the rendering hint, the colour, the thickness and the place of the decoration lines, the
/// hanging of punctuation and the combining of digits. The cache of the collected inline content
/// of a formatting
/// context folds it in for a document that declares one of them (it keys on the nodes and on the
/// compact cache, which holds none of these), so that a restyle that moves only one - another
/// stylesheet over the same nodes - collects the text in its new style. A property the document
/// does not declare is not asked for.
#[must_use]
pub(crate) fn rare_text_inputs_hash(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> u64 {
    use core::hash::{Hash, Hasher};

    use azul_css::compact_cache as flags;

    let cache = &styled_dom.css_property_cache.ptr;
    let declared = |flag: u64| {
        cache
            .compact_cache
            .as_ref()
            .is_none_or(|cc| cc.dom_declared(flag))
    };
    let node_data = &styled_dom.node_data.as_container()[node_id];
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    font_variation_inputs_hash(styled_dom, node_id, node_state).hash(&mut hasher);
    if declared(flags::DOM_HAS_FONT_KERNING) {
        cache
            .get_font_kerning(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_FONT_VARIANT_LIGATURES) {
        cache
            .get_font_variant_ligatures(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_FONT_VARIANT_EAST_ASIAN) {
        cache
            .get_font_variant_east_asian(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_FONT_VARIANT_NUMERIC) {
        cache
            .get_font_variant_numeric(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_FONT_VARIANT_CAPS) {
        cache
            .get_font_variant_caps(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_FONT_FEATURE_SETTINGS) {
        cache
            .get_font_feature_settings(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_FONT_SYNTHESIS) {
        cache
            .get_font_synthesis_weight(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
        cache
            .get_font_synthesis_style(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
        cache
            .get_font_synthesis_small_caps(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
        cache
            .get_font_synthesis_position(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_FONT_VARIANT_POSITION) {
        cache
            .get_font_variant_position(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_TEXT_RENDERING) {
        cache
            .get_text_rendering(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_TEXT_DECORATION_COLOR) {
        cache
            .get_text_decoration_color(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_TEXT_DECORATION_THICKNESS) {
        cache
            .get_text_decoration_thickness(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_TEXT_DECORATION_STYLE) {
        cache
            .get_text_decoration_style(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_TEXT_UNDERLINE_OFFSET) {
        cache
            .get_text_underline_offset(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_TEXT_UNDERLINE_POSITION) {
        cache
            .get_text_underline_position(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_HANGING_PUNCTUATION) {
        cache
            .get_hanging_punctuation(node_data, &node_id, node_state)
            .and_then(|v| v.get_property())
            .hash(&mut hasher);
    }
    if declared(flags::DOM_HAS_TEXT_COMBINE_UPRIGHT) {
        get_text_combine_upright(styled_dom, node_id, node_state).hash(&mut hasher);
    }
    hasher.finish()
}

/// [`font_request_of_node`] at the node's used font size `font_size_px`:
/// the optical size is the size in whole CSS px unless the node says
/// `font-optical-sizing: none`.
#[must_use]
pub fn font_request_of_node_at_size(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    font_size_px: f32,
) -> FontRequest {
    let request = font_request_of_node(styled_dom, node_id, node_state);
    if font_optical_sizing_is_auto(styled_dom, node_id, node_state) {
        request.at_font_size(font_size_px)
    } else {
        request
    }
}

get_css_property!(
    get_visibility,
    get_visibility,
    StyleVisibility,
    CssPropertyType::Visibility,
    compact = get_visibility
);

get_css_property!(
    get_white_space_property,
    get_white_space,
    StyleWhiteSpace,
    CssPropertyType::WhiteSpace,
    compact = get_white_space
);

// +spec:writing-modes:3af12f - unicode-bidi does not affect direction for layout; we use direction
// property directly
get_css_property!(
    get_direction_property,
    get_direction,
    StyleDirection,
    CssPropertyType::Direction,
    compact = get_direction
);

// +spec:display-property:346799 - inline-level elements with unicode-bidi:normal have no effect on
// text ordering +spec:writing-modes:3e2632 - unicode-bidi property resolves embedding level for
// bidi algorithm (LRE/RLE/PDF) +spec:writing-modes:d2c94f - direction+unicode-bidi properties map
// to UAX#9 bidirectional algorithm
get_css_property!(
    get_unicode_bidi_property,
    get_unicode_bidi,
    StyleUnicodeBidi,
    CssPropertyType::UnicodeBidi
);

// +spec:display-property:db5125 - text-box-trim on inline boxes trims content box to text-box-edge
// metric +spec:display-property:dceb24 - text-box-trim on inline boxes: content edges coincide with
// text baselines
get_css_property!(
    get_text_box_trim_property,
    get_text_box_trim,
    StyleTextBoxTrim,
    CssPropertyType::TextBoxTrim
);

get_css_property!(
    get_text_box_edge_property,
    get_text_box_edge,
    StyleTextBoxEdge,
    CssPropertyType::TextBoxEdge
);

get_css_property!(
    get_dominant_baseline_property,
    get_dominant_baseline,
    StyleDominantBaseline,
    CssPropertyType::DominantBaseline
);

get_css_property!(
    get_alignment_baseline_property,
    get_alignment_baseline,
    StyleAlignmentBaseline,
    CssPropertyType::AlignmentBaseline
);

get_css_property!(
    get_baseline_source_property,
    get_baseline_source,
    StyleBaselineSource,
    CssPropertyType::BaselineSource
);

get_css_property!(
    get_line_fit_edge_property,
    get_line_fit_edge,
    StyleLineFitEdge,
    CssPropertyType::LineFitEdge
);

get_css_property!(
    get_initial_letter_align_property,
    get_initial_letter_align,
    StyleInitialLetterAlign,
    CssPropertyType::InitialLetterAlign
);

get_css_property!(
    get_initial_letter_wrap_property,
    get_initial_letter_wrap,
    StyleInitialLetterWrap,
    CssPropertyType::InitialLetterWrap
);

// +spec:overflow:5d15e2 - block-start/block-end scrollbar gutter follows same rules as inline
// gutters when auto
//
// Hand-rolled fast path: 99% of nodes don't set scrollbar-gutter, and the
// default is `auto`. The compact cache stores the enum in 2 bits of
// tier2_cold.hot_flags, so we can return the answer without a cascade walk.
#[allow(clippy::match_same_arms)]
// enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that can't
// merge)
#[must_use]
pub fn get_scrollbar_gutter_property(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<StyleScrollbarGutter> {
    // FAST PATH: 2-bit enum in hot_flags
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            let bits = cc.get_scrollbar_gutter_bits(node_id.index());
            let val = match bits {
                azul_css::compact_cache::SCROLLBAR_GUTTER_AUTO => StyleScrollbarGutter::Auto,
                azul_css::compact_cache::SCROLLBAR_GUTTER_STABLE => StyleScrollbarGutter::Stable,
                azul_css::compact_cache::SCROLLBAR_GUTTER_BOTH_EDGES => {
                    StyleScrollbarGutter::StableBothEdges
                }
                _ => StyleScrollbarGutter::Auto,
            };
            return MultiValue::Exact(val);
        }
    }

    // SLOW PATH: cascade resolution for pseudo-states or missing cache
    let node_data = &styled_dom.node_data.as_container()[node_id];
    let author_css = styled_dom
        .css_property_cache
        .ptr
        .get_scrollbar_gutter(node_data, &node_id, node_state);
    if let Some(val) = author_css.and_then(|v| v.get_property().copied()) {
        return MultiValue::Exact(val);
    }
    MultiValue::Auto
}

get_css_property!(
    get_overflow_clip_margin_property,
    get_overflow_clip_margin,
    StyleOverflowClipMargin,
    CssPropertyType::OverflowClipMargin
);

get_css_property!(
    get_object_fit_property,
    get_object_fit,
    StyleObjectFit,
    CssPropertyType::ObjectFit
);

get_css_property!(
    get_text_overflow_property,
    get_text_overflow,
    StyleTextOverflow,
    CssPropertyType::TextOverflow
);

// +spec:writing-modes:257296 - text-orientation getter for vertical typesetting (upright/sideways)
//
// Hand-rolled (not macro-generated) to attach a negative fast-path: most
// nodes have no text-orientation declared (default = Mixed), so we avoid a
// cascade walk per fc.rs call (which is called ~2× per node).
#[must_use]
pub fn get_text_orientation_property(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<StyleTextOrientation> {
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            if !cc.has_text_orientation(node_id.index()) {
                return MultiValue::Auto;
            }
        }
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    if let Some(val) = styled_dom
        .css_property_cache
        .ptr
        .get_text_orientation(node_data, &node_id, node_state)
        .and_then(|v| v.get_property().copied())
    {
        return MultiValue::Exact(val);
    }
    let ua =
        azul_core::ua_css::get_ua_property(&node_data.node_type, CssPropertyType::TextOrientation);
    if let Some(ua_prop) = ua {
        if let Some(val) = extract_property_value::<StyleTextOrientation>(ua_prop) {
            return MultiValue::Exact(val);
        }
    }
    MultiValue::Auto
}

get_css_property!(
    get_object_position_property,
    get_object_position,
    StyleObjectPosition,
    CssPropertyType::ObjectPosition
);

get_css_property!(
    aspect_ratio_from_the_cascade,
    get_aspect_ratio,
    StyleAspectRatio,
    CssPropertyType::AspectRatio
);

/// `aspect-ratio`, asked in every used-size computation. A DOM in which
/// nothing declares it (`DOM_HAS_ZOOM_OR_ASPECT_RATIO` clear; the UA sheet
/// has no rule for it) answers what the cascade would: not set.
#[must_use]
pub fn get_aspect_ratio_property(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<StyleAspectRatio> {
    if dom_declares_nothing_of(styled_dom, azul_css::compact_cache::DOM_HAS_ZOOM_OR_ASPECT_RATIO) {
        return MultiValue::Auto;
    }
    aspect_ratio_from_the_cascade(styled_dom, node_id, node_state)
}

// NOTE: vertical-align does NOT use the compact cache because the compact cache
// only stores keyword variants (3 bits = 8 values) and silently drops
// Percentage/Length values by mapping them to Baseline. Always use the slow path.
#[must_use]
pub fn get_vertical_align_property(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<StyleVerticalAlign> {
    // Nothing in the DOM declares it, the UA sheet's table parts, `sub` and
    // `sup` included (`DOM_HAS_VERTICAL_ALIGN` clear): not set.
    if dom_declares_nothing_of(styled_dom, azul_css::compact_cache::DOM_HAS_VERTICAL_ALIGN) {
        return MultiValue::Auto;
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];

    let author_css = styled_dom
        .css_property_cache
        .ptr
        .get_vertical_align(node_data, &node_id, node_state);

    if let Some(val) = author_css.and_then(|v| v.get_property().copied()) {
        return MultiValue::Exact(val);
    }

    let ua_css =
        azul_core::ua_css::get_ua_property(&node_data.node_type, CssPropertyType::VerticalAlign);

    if let Some(ua_prop) = ua_css {
        if let Some(val) = extract_property_value::<StyleVerticalAlign>(ua_prop) {
            return MultiValue::Exact(val);
        }
    }

    MultiValue::Auto
}
// Complex Property Getters

/// Get border radius for all four corners (raw CSS property values)
#[must_use]
pub fn get_style_border_radius(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> StyleBorderRadius {
    use azul_css::props::basic::pixel::PixelValue;
    // FAST PATH: all four corners live in tier2_cold as i16 px × 10. The
    // common case (no rounded corners anywhere) reads four bytes and bails.
    // The radii are paint lengths (the Border item carries them to the
    // renderer): authored px, scaled by the node's CSS `zoom`.
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            let idx = node_id.index();
            let zoom = get_effective_zoom(styled_dom, node_id);
            let decode = |raw: i16| -> PixelValue {
                if raw >= azul_css::compact_cache::I16_SENTINEL_THRESHOLD {
                    PixelValue::px(0.0)
                } else {
                    PixelValue::px(f32::from(raw) / 10.0 * zoom)
                }
            };
            let raw = [
                cc.get_border_top_left_radius_raw(idx),
                cc.get_border_top_right_radius_raw(idx),
                cc.get_border_bottom_right_radius_raw(idx),
                cc.get_border_bottom_left_radius_raw(idx),
            ];
            // A corner the slot cannot hold (`50%`, `1em`, `9999px`:
            // `I16_AUTO`, `encode_radius_i16`) is asked of the cascade
            // below; read as "unset" it was no radius at all at rest.
            if !raw.contains(&azul_css::compact_cache::I16_AUTO) {
                return StyleBorderRadius {
                    top_left: decode(raw[0]),
                    top_right: decode(raw[1]),
                    bottom_right: decode(raw[2]),
                    bottom_left: decode(raw[3]),
                };
            }
        }
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];

    let top_left = styled_dom
        .css_property_cache
        .ptr
        .get_border_top_left_radius(node_data, &node_id, node_state)
        .and_then(|br| br.get_property_or_default())
        .map_or_default(|v| azul_css::compact_cache::px_as_a_tenths_slot_reads_it(v.inner));

    let top_right = styled_dom
        .css_property_cache
        .ptr
        .get_border_top_right_radius(node_data, &node_id, node_state)
        .and_then(|br| br.get_property_or_default())
        .map_or_default(|v| azul_css::compact_cache::px_as_a_tenths_slot_reads_it(v.inner));

    let bottom_right = styled_dom
        .css_property_cache
        .ptr
        .get_border_bottom_right_radius(node_data, &node_id, node_state)
        .and_then(|br| br.get_property_or_default())
        .map_or_default(|v| azul_css::compact_cache::px_as_a_tenths_slot_reads_it(v.inner));

    let bottom_left = styled_dom
        .css_property_cache
        .ptr
        .get_border_bottom_left_radius(node_data, &node_id, node_state)
        .and_then(|br| br.get_property_or_default())
        .map_or_default(|v| azul_css::compact_cache::px_as_a_tenths_slot_reads_it(v.inner));

    let radius = StyleBorderRadius {
        top_left,
        top_right,
        bottom_right,
        bottom_left,
    };
    match PaintZoom::of(styled_dom, node_id, node_state) {
        Some(zoom) => zoom.border_radius(radius),
        None => radius,
    }
}

/// Get border radius for all four corners (resolved to pixels)
///
/// # Arguments
/// * `element_size` - The element's own size (width × height) for % resolution. According to CSS
///   spec, border-radius % uses element's own dimensions.
#[must_use]
pub fn get_border_radius(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    element_size: PhysicalSizeImport,
    viewport_size: LogicalSize,
) -> BorderRadius {
    use azul_css::props::basic::{PhysicalSize, PropertyContext, ResolutionContext};

    // FAST PATH: all four corners as i16 px × 10 in tier2_cold. The
    // overwhelmingly common case (no rounded corners) reads four bytes and
    // returns zeros without a cascade walk.
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            let idx = node_id.index();
            let tl = cc.get_border_top_left_radius_raw(idx);
            let tr = cc.get_border_top_right_radius_raw(idx);
            let br = cc.get_border_bottom_right_radius_raw(idx);
            let bl = cc.get_border_bottom_left_radius_raw(idx);
            // sentinel = "unset" = 0 px (no corner radius). The cache holds
            // authored px, an absolute length: CSS `zoom` scales it (1.0 and
            // no memo read in an unzoomed document).
            let thresh = azul_css::compact_cache::I16_SENTINEL_THRESHOLD;
            let zoom = get_effective_zoom(styled_dom, node_id);
            let decode = |raw: i16| -> f32 {
                if raw >= thresh {
                    0.0
                } else {
                    f32::from(raw) / 10.0 * zoom
                }
            };
            // A corner the slot cannot hold (`I16_AUTO`: a percentage, an
            // em, beyond its range) is resolved from the cascade below.
            if ![tl, tr, br, bl].contains(&azul_css::compact_cache::I16_AUTO) {
                return BorderRadius {
                    top_left: decode(tl),
                    top_right: decode(tr),
                    bottom_right: decode(br),
                    bottom_left: decode(bl),
                };
            }
        }
    }

    let node_data = &styled_dom.node_data.as_container()[node_id];

    // Get font sizes for em/rem resolution
    let element_font_size = get_element_font_size(styled_dom, node_id, node_state);
    let parent_font_size = styled_dom
        .node_hierarchy
        .as_container()
        .get(node_id)
        .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
        .map_or(DEFAULT_FONT_SIZE, |p| {
            get_element_font_size(styled_dom, p, node_state)
        });
    let root_font_size = get_root_font_size(styled_dom, node_state);

    // Create resolution context
    let context = ResolutionContext {
        vertical_writing_mode: false,
        element_font_size,
        parent_font_size,
        root_font_size,
        containing_block_size: PhysicalSize::new(0.0, 0.0), // Not used for border-radius
        element_size: Some(PhysicalSize::new(element_size.width, element_size.height)),
        viewport_size: PhysicalSize::new(viewport_size.width, viewport_size.height),
    };

    let top_left = styled_dom
        .css_property_cache
        .ptr
        .get_border_top_left_radius(node_data, &node_id, node_state)
        .and_then(|br| br.get_property().copied())
        .unwrap_or_default();

    let top_right = styled_dom
        .css_property_cache
        .ptr
        .get_border_top_right_radius(node_data, &node_id, node_state)
        .and_then(|br| br.get_property().copied())
        .unwrap_or_default();

    let bottom_right = styled_dom
        .css_property_cache
        .ptr
        .get_border_bottom_right_radius(node_data, &node_id, node_state)
        .and_then(|br| br.get_property().copied())
        .unwrap_or_default();

    let bottom_left = styled_dom
        .css_property_cache
        .ptr
        .get_border_bottom_left_radius(node_data, &node_id, node_state)
        .and_then(|br| br.get_property().copied())
        .unwrap_or_default();

    // CSS `zoom`: an absolute radius scales by the effective zoom, an em or a
    // percentage already follows the zoomed font size / box (`zoomed_length`).
    // (A px radius as its slot gives it at rest, tenths of a pixel: one
    // number in every state.)
    let resolve = |v: PixelValue| -> f32 {
        let v = azul_css::compact_cache::px_as_a_tenths_slot_reads_it(v);
        zoomed_length(
            styled_dom,
            node_id,
            v.metric,
            v.resolve_with_context(&context, PropertyContext::BorderRadius),
        )
    };
    BorderRadius {
        top_left: resolve(top_left.inner),
        top_right: resolve(top_right.inner),
        bottom_right: resolve(bottom_right.inner),
        bottom_left: resolve(bottom_left.inner),
    }
}

// +spec:stacking-contexts:a93e62 - stack level from z-index for stacking context ordering
// +spec:stacking-contexts:ae50ae - z-index specifies stack level; auto resolves to 0 (inherited
// from parent stacking context)
/// Get z-index for stacking context ordering.
///
/// Returns the resolved integer z-index value:
/// - `z-index: auto` → 0 (participates in parent's stacking context)
/// - `z-index: <integer>` → that integer value
#[must_use]
pub fn get_z_index(styled_dom: &StyledDom, node_id: Option<NodeId>) -> i32 {
    use azul_css::props::layout::position::LayoutZIndex;

    let Some(node_id) = node_id else {
        return 0;
    };

    let node_state = &styled_dom.styled_nodes.as_container()[node_id].styled_node_state;

    // FAST PATH: compact cache for normal state
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            let raw = cc.get_z_index(node_id.index());
            if raw == azul_css::compact_cache::I16_AUTO {
                return 0;
            }
            if raw < azul_css::compact_cache::I16_SENTINEL_THRESHOLD {
                return i32::from(raw);
            }
            // I16_SENTINEL → fall through to slow path
        }
    }

    // SLOW PATH
    let node_data = &styled_dom.node_data.as_container()[node_id];

    styled_dom
        .css_property_cache
        .ptr
        .get_z_index(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map_or(0, |z| match z {
            LayoutZIndex::Auto => 0,
            LayoutZIndex::Integer(i) => *i,
        })
}

// +spec:positioning:c041c4 - positioned elements with z-index != auto establish stacking contexts
// z-index:<integer> ALWAYS establishes new stacking context on positioned elements
/// Returns true if z-index is `auto` (the initial value), false if it's an explicit `<integer>`.
/// This distinction matters for stacking context creation per §9.9.1.
#[must_use]
pub fn is_z_index_auto(styled_dom: &StyledDom, node_id: Option<NodeId>) -> bool {
    use azul_css::props::layout::position::LayoutZIndex;

    let Some(node_id) = node_id else {
        return true;
    };

    let node_state = &styled_dom.styled_nodes.as_container()[node_id].styled_node_state;

    // FAST PATH: compact cache for normal state
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            let raw = cc.get_z_index(node_id.index());
            if raw == azul_css::compact_cache::I16_AUTO {
                return true;
            }
            if raw < azul_css::compact_cache::I16_SENTINEL_THRESHOLD {
                return false; // explicit integer
            }
            // I16_SENTINEL → fall through to slow path
        }
    }

    // SLOW PATH
    let node_data = &styled_dom.node_data.as_container()[node_id];

    styled_dom
        .css_property_cache
        .ptr
        .get_z_index(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .is_none_or(|z| matches!(z, LayoutZIndex::Auto)) // no value = auto
}

// Rendering Property Getters

/// Information about background color for a node
///
/// # CSS Background Propagation (Special Case for HTML Root)
///
/// According to CSS Backgrounds and Borders Module Level 3, Section "The Canvas Background
/// and the HTML `<body>` Element":
///
/// For HTML documents where the root element is `<html>`, if the computed value of
/// `background-image` on the root element is `none` AND its `background-color` is `transparent`,
/// user agents **must propagate** the computed values of the background properties from the
/// first `<body>` child element to the root element.
///
/// This behavior exists for backwards compatibility with older HTML where backgrounds were
/// typically set on `<body>` using `bgcolor` attributes, and ensures that the `<body>`
/// background covers the entire viewport/canvas even when `<body>` itself has constrained
/// dimensions.
///
/// Implementation: [`body_background_propagated_to`] names the `<body>` an
/// `<html>` takes its background from; this reads the first layer of the
/// background that node paints (its own, or the propagated one) when that
/// layer is a solid colour, and transparent otherwise.
#[must_use]
pub fn get_background_color(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> ColorU {
    // A `system:` colour is a solid colour too, once resolved against the theme the cascade
    // evaluated; the layers are the ones that are painted (the user's settings applied).
    get_background_contents(styled_dom, node_id, node_state)
        .into_iter()
        .next()
        .and_then(|bottom| match bottom {
            azul_css::props::style::StyleBackgroundContent::Color(color) => Some(color),
            _ => None, // an image or a gradient: no solid colour
        })
        .unwrap_or(ColorU::TRANSPARENT)
}

/// CSS Backgrounds 3 s2.11.2, "The Canvas Background and the HTML `<body>`
/// Element": the `<body>` whose background an `<html>` element takes.
///
/// When the `<html>` element's own background paints nothing - no image and
/// a transparent colour; an EXPLICIT `background-color: transparent` is
/// that too, it is the initial value - the background properties of its
/// first `<body>` child are propagated to it (and from the root to the
/// canvas), and that body's own used background is the initial one: it
/// paints none of it again.
///
/// `None` for every other node, for an `<html>` with a background of its
/// own, and for one without a `<body>` child. One node-type test for any
/// node that is not an `<html>`.
#[must_use]
pub fn body_background_propagated_to(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<NodeId> {
    let node_data = styled_dom.node_data.as_container();
    if !matches!(node_data[node_id].node_type, NodeType::Html) {
        return None;
    }
    if !background_layers_paint_nothing(&own_background_layers(styled_dom, node_id, node_state)) {
        return None;
    }
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let mut child = hierarchy.get(node_id)?.first_child_id(node_id);
    while let Some(c) = child {
        if matches!(node_data[c].node_type, NodeType::Body) {
            return Some(c);
        }
        child = hierarchy.get(c)?.next_sibling_id();
    }
    None
}

/// Whether background `layers` paint nothing: no layer at all
/// (`background-image: none` is no layer) or only fully transparent colours.
fn background_layers_paint_nothing(
    layers: &[azul_css::props::style::StyleBackgroundContent],
) -> bool {
    layers.iter().all(|layer| {
        matches!(layer, azul_css::props::style::StyleBackgroundContent::Color(c) if c.a == 0)
    })
}

/// The background layers declared on `nid` itself, its `background-color`
/// the bottom one - no propagation, the `system:` colours unresolved.
fn own_background_layers(
    styled_dom: &StyledDom,
    nid: NodeId,
    state: &StyledNodeState,
) -> Vec<azul_css::props::style::StyleBackgroundContent> {
    own_background(styled_dom, nid, state).0
}

/// [`own_background_layers`], and whether its `background-color` was added
/// under the declared layers (the layer lists then have one entry less).
fn own_background(
    styled_dom: &StyledDom,
    nid: NodeId,
    state: &StyledNodeState,
) -> (Vec<azul_css::props::style::StyleBackgroundContent>, bool) {
    let cache = &styled_dom.css_property_cache.ptr;
    // Negative fast path: if compact cache says `has_background == 0` on a
    // normal pseudo-state node, return empty without walking the cascade.
    if state.is_normal() {
        if let Some(ref cc) = cache.compact_cache {
            if !cc.has_background(nid.index()) {
                return (Vec::new(), false);
            }
        }
    }
    let ndata = &styled_dom.node_data.as_container()[nid];
    let content = cache.get_ranked_property(ndata, &nid, state, &CssPropertyType::BackgroundContent);
    let content_rank = content.map(|(rank, _)| rank);
    let mut layers: Vec<_> = content
        .and_then(|(_, p)| p.as_background_content())
        .and_then(|bg| bg.get_property())
        .map_or_default(|bg_vec| bg_vec.iter().cloned().collect());
    let colour = cache
        .get_ranked_property(ndata, &nid, state, &CssPropertyType::BackgroundColor)
        .and_then(|(rank, p)| Some((rank, p.as_background_color()?.get_property()?.clone())));
    let added = colour.is_some_and(|(rank, colour)| {
        // At an equal rank the colour wins: the two came from one shorthand.
        let colour_wins = content_rank.is_none_or(|content| rank >= content);
        put_background_colour(&mut layers, colour, colour_wins)
    });
    (layers, added)
}

/// Puts `background-color` under `layers` (paint order, the bottom first).
///
/// A bottom layer that is a colour - a theme's layer list, or a `background`
/// declared with one value - paints the same thing: the one the cascade
/// ranks higher stays (`colour_wins`). A transparent bottom layer under other
/// layers is a `none` image, which the colour replaces. Otherwise the colour
/// goes under every layer, unless it is transparent and adds nothing.
/// Returns whether it was added as a layer of its own.
fn put_background_colour(
    layers: &mut Vec<azul_css::props::style::StyleBackgroundContent>,
    colour: azul_css::props::style::StyleBackgroundContent,
    colour_wins: bool,
) -> bool {
    use azul_css::props::style::StyleBackgroundContent as B;
    // The token of `currentcolor` has no alpha: it is not transparent, it is the text colour.
    let transparent = |colour: &ColorU| {
        colour.a == 0 && !azul_css::props::basic::color::is_current_color_token(*colour)
    };
    let several = layers.len() > 1;
    match layers.first_mut() {
        Some(bottom) if several && matches!(&*bottom, B::Color(c) if transparent(c)) => {
            *bottom = colour;
            false
        }
        Some(bottom @ (B::Color(_) | B::SystemColor(_))) => {
            if colour_wins {
                *bottom = colour;
            }
            false
        }
        _ if matches!(&colour, B::Color(c) if transparent(c)) => false,
        _ => {
            layers.insert(0, colour);
            true
        }
    }
}

/// THE layout-side resolution point for `system:` colour keywords.
///
/// Every getter that hands a colour-valued property to a renderer - the
/// display list, the opaque-cover checks, the text pipeline, the probes -
/// passes the value through here (or, where it already holds the context,
/// through [`ResolveSystemColors`] directly), against the context the
/// cascade evaluated. A keyword therefore follows the same theme as the
/// rest of the cascade - resolving against the DESKTOP's style instead used
/// to leave a keyword light on a dark card - and no colour property can
/// reach a painter as the transparent token (a `SystemColor` background
/// used to paint nothing, a `system:` gradient stop grey on the GPU path).
#[must_use]
pub fn system_colors_resolved<T: ResolveSystemColors>(styled_dom: &StyledDom, value: T) -> T {
    value.resolve_system_colors(styled_dom.css_property_cache.ptr.dynamic_context.as_deref())
}

/// Returns all background content layers for a node (colors, gradients, images).
/// This is used for rendering backgrounds that may include linear/radial/conic gradients.
///
/// Every `system:` colour is already resolved against the cascade's context
/// (see [`system_colors_resolved`]): the layers handed back are concrete.
///
/// CSS Background Propagation (CSS Backgrounds 3, Section 2.11.2):
/// For HTML documents, if the root `<html>` element has no background (transparent with no image),
/// propagate the background from the first `<body>` child element.
#[must_use]
pub fn get_background_contents(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Vec<azul_css::props::style::StyleBackgroundContent> {
    let layers: Vec<_> = background_contents_as_declared(styled_dom, node_id, node_state)
        .into_iter()
        .map(|layer| system_colors_resolved(styled_dom, layer))
        .collect();
    // The user's contrast and transparency settings (`solver3::presentation`): free when none is on.
    let presentation = super::presentation::Presentation::of(styled_dom);
    if !presentation.is_active() {
        return layers;
    }
    let frosted = presentation.opaque
        && super::presentation::is_frosted(styled_dom, node_id, node_state);
    super::presentation::present_layers(styled_dom, node_id, frosted, layers)
}

/// The `background-clip` boxes of `node_id` (CSS Backgrounds 3 s3.7), one per
/// background layer in the layers' paint order - a shorter list repeats from
/// the top layer (`display_list::layer_value`). Empty when none is declared:
/// every layer then fills the border box, the initial value.
#[must_use]
pub fn get_background_clips(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Vec<azul_css::props::style::StyleBackgroundClip> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    let clips: Vec<_> = styled_dom
        .css_property_cache
        .ptr
        .get_background_clip(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map_or_default(|v| v.iter().copied().collect());
    // A `background-color` added under the layers is clipped like the
    // bottom layer (CSS Backgrounds 3 s3.2): one clip per layer, that one
    // first.
    let (layers, colour_added) = background_as_declared(styled_dom, node_id, node_state);
    if !colour_added || clips.is_empty() {
        return clips;
    }
    let declared = (layers.len() - 1).max(1);
    let per_layer = (0..declared).filter_map(|i| super::display_list::layer_value(&clips, declared, i));
    let bottom = super::display_list::layer_value(&clips, declared, 0);
    bottom.into_iter().chain(per_layer).collect()
}

/// The `background-origin` boxes declared on `node_id` (CSS Backgrounds 3
/// s3.8), one per background layer in paint order - a shorter list repeats
/// to cover every layer. Empty when none is declared: every layer is then
/// positioned in its padding box (the initial value).
#[must_use]
pub fn get_background_origins(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Vec<azul_css::props::style::StyleBackgroundOrigin> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_background_origin(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map_or_default(|v| v.iter().copied().collect())
}

/// The `background-repeat` values declared on `node_id` (CSS Backgrounds 3
/// s3.4), one per background layer in layer order - a shorter list repeats
/// to cover every layer. Empty when none is declared: every layer then
/// repeats in both directions (`repeat`, the initial value).
#[must_use]
pub fn get_background_repeats(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Vec<azul_css::props::style::StyleBackgroundRepeat> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_background_repeat(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map_or_default(|v| v.iter().copied().collect())
}

/// The `background-size` values declared on `node_id` (CSS Backgrounds 3
/// s3.9), one per layer in layer order like [`get_background_repeats`].
/// Empty when none is declared: every image then takes its own size.
#[must_use]
pub fn get_background_sizes(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Vec<azul_css::props::style::StyleBackgroundSize> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_background_size(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map_or_default(|v| v.iter().copied().collect())
}

/// The `background-position` values declared on `node_id` (CSS Backgrounds
/// 3 s3.6), one per layer in layer order like [`get_background_repeats`].
/// Empty when none is declared: every image then sits in the top left
/// corner of its positioning area.
#[must_use]
pub fn get_background_positions(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Vec<azul_css::props::style::StyleBackgroundPosition> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_background_position(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map_or_default(|v| v.iter().copied().collect())
}

/// [`get_background_contents`] before its `system:` colours are resolved:
/// the node's own layers, or - for an `<html>` whose own paint nothing - its
/// `<body>`'s ([`body_background_propagated_to`]).
fn background_contents_as_declared(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Vec<azul_css::props::style::StyleBackgroundContent> {
    background_as_declared(styled_dom, node_id, node_state).0
}

/// [`background_contents_as_declared`] with [`own_background`]'s flag.
fn background_as_declared(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> (Vec<azul_css::props::style::StyleBackgroundContent>, bool) {
    let (owner, owner_state) = match body_background_propagated_to(styled_dom, node_id, node_state)
    {
        Some(body) => (
            body,
            styled_dom.styled_nodes.as_container()[body].styled_node_state,
        ),
        None => (node_id, *node_state),
    };
    let (mut layers, flag) = own_background(styled_dom, owner, &owner_state);
    // `background-color: currentcolor` is the token of the stylesheet; the colour is the text colour
    // of the box the background belongs to (the body, for a background it hands to the root), as it
    // is when painted.
    let mut text_color = None;
    for layer in &mut layers {
        if let azul_css::props::style::StyleBackgroundContent::Color(color) = layer {
            if azul_css::props::basic::color::is_current_color_token(*color) {
                *color = *text_color.get_or_insert_with(|| {
                    get_used_text_color(styled_dom, owner, &owner_state)
                });
            }
        }
    }
    (layers, flag)
}

/// How many nodes [`inherited_color_override`] looked at on this thread.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static COLOR_OVERRIDE_WALK_STEPS: core::cell::Cell<usize> =
        const { core::cell::Cell::new(0) };
}

/// The colour an ancestor's runtime USER OVERRIDE hands down to `dom_id`.
///
/// User overrides participate in inheritance: a colour transition writes its
/// per-tick value as an override on the animated CONTAINER
/// (`set_user_property_override_fast`), and the precomputed inherited tables
/// (the compact cache, `computed_values`) cannot see it. Walk self -> root:
/// the nearest override wins unless a closer node declares its OWN colour,
/// which re-roots inheritance below it. Free when no node has an override.
fn inherited_color_override(styled_dom: &StyledDom, dom_id: NodeId) -> Option<ColorU> {
    let cache = &styled_dom.css_property_cache.ptr;
    // No override at all, or (the table is never shrunk, and a view whose
    // transform is bound has one from its first frame on) none of `color`:
    // nothing to find on the way up.
    if cache.user_overridden_properties.is_empty() || !cache.text_color_override_seen {
        return None;
    }
    let node_data = styled_dom.node_data.as_container();
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let ty = CssPropertyType::TextColor;
    let mut cur = Some(dom_id);
    while let Some(n) = cur {
        #[cfg(test)]
        COLOR_OVERRIDE_WALK_STEPS.with(|steps| steps.set(steps.get() + 1));
        if let Some(CssProperty::TextColor(v)) =
            cache.get_user_override(&n, &ty)
        {
            return v.get_property().map(|c| c.inner);
        }
        if n.index() < node_data.len() && cache.has_own_declaration(&node_data[n], &n, &ty) {
            return None;
        }
        cur = hierarchy
            .get(n)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
    }
    None
}

/// The used `color` of `dom_id` - what its text paints in and what
/// `currentcolor` means for it (a border without a colour of its own, CSS
/// Backgrounds 3 s4.2). The one resolution of the property, for the text
/// painter and the border alike: an ancestor's runtime override (a colour
/// transition, [`inherited_color_override`]), else the compact cache's
/// inherited value, else the cascade, else the themed UA default;
/// `system:` keywords resolved against the theme the cascade evaluated.
///
/// Under the user's increased contrast it is the colour the text can be read in on the surface
/// behind it ([`super::presentation::present_ink`]); the inherited value the cascade keeps is the
/// colour the page declared.
#[must_use]
pub fn get_used_text_color(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
) -> ColorU {
    super::presentation::present_ink(
        styled_dom,
        dom_id,
        used_text_color_as_declared(styled_dom, dom_id, node_state),
    )
}

/// [`get_used_text_color`] as the page declared it: no setting of the user applied.
#[allow(clippy::cast_possible_truncation)] // the packed 0xRRGGBBAA bytes
fn used_text_color_as_declared(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
) -> ColorU {
    let cache = &styled_dom.css_property_cache.ptr;
    let color_from_cache = inherited_color_override(styled_dom, dom_id).or_else(|| {
        // FAST PATH: compact cache for text color
        let mut fast_color = None;
        if node_state.is_normal() {
            if let Some(ref cc) = cache.compact_cache {
                let raw = cc.get_text_color_raw(dom_id.index());
                if raw != 0 {
                    // Decode 0xRRGGBBAA → ColorU
                    fast_color = Some(ColorU {
                        r: (raw >> 24) as u8,
                        g: (raw >> 16) as u8,
                        b: (raw >> 8) as u8,
                        a: raw as u8,
                    });
                }
            }
        }
        fast_color.or_else(|| {
            use azul_css::css::CssPropertyValue;
            let node_data = &styled_dom.node_data.as_container()[dom_id];
            match cache.get_text_color(node_data, &dom_id, node_state)? {
                CssPropertyValue::Exact(c) => Some(c.inner),
                // CSS-wide keywords, which the cascade keeps as written: `inherit`
                // is the parent's colour (the root has none to take: its initial
                // one) and `initial` the initial colour, CanvasText (below).
                CssPropertyValue::Inherit => styled_dom.node_hierarchy.as_container()[dom_id]
                    .parent_id()
                    .map(|parent| {
                        let state = &styled_dom.styled_nodes.as_container()[parent].styled_node_state;
                        used_text_color_as_declared(styled_dom, parent, state)
                    })
                    .or_else(|| Some(initial_text_color(cache))),
                CssPropertyValue::Initial => Some(initial_text_color(cache)),
                _ => None,
            }
        })
    });

    // The UA's `color` default is THEMED and CASCADED (the root's
    // `cascaded_props`, every descendant's `computed_values`, the compact
    // text tier — `ua_css::get_ua_root_property_themed`), so on a cascaded
    // DOM one of the two reads above always answers. The seed below exists
    // for a cache no UA pass has run on, and asserts that it is one.
    // Do NOT use system_style.colors.text here — that reflects the OS theme
    // (e.g. white on macOS dark mode) and would produce white text on
    // explicitly light-colored backgrounds.  System colors (CanvasText etc.)
    // should only be used when referenced through CSS system-color keywords.
    let color = color_from_cache.unwrap_or_else(|| {
        debug_assert!(
            !cache.ua_applied,
            "get_used_text_color: node {} has no `color` in its resolved style although the UA \
             pass ran — the themed root default did not reach it (theme-chain analysis \
             2026-09-12, R1)",
            dom_id.index()
        );
        initial_text_color(cache)
    });
    // `color: system:<slot>` arrives as a token (inherited like any colour);
    // this is where it becomes the colour of the theme the cascade evaluated.
    system_colors_resolved(styled_dom, color)
}

/// The initial `color`: the themed UA default of the SAME context the cascade
/// evaluated the DOM against (black is invisible on a dark window).
fn initial_text_color(cache: &azul_core::prop_cache::CssPropertyCache) -> ColorU {
    let ctx = cache.dynamic_context.as_deref().cloned().unwrap_or_default();
    azul_core::ua_css::evaluate_ua_root_text_color(&ctx).inner
}

/// Information about border rendering
#[derive(Copy, Clone, Debug)]
pub struct BorderInfo {
    pub widths: crate::solver3::display_list::StyleBorderWidths,
    pub colors: crate::solver3::display_list::StyleBorderColors,
    pub styles: crate::solver3::display_list::StyleBorderStyles,
}

/// The border of `node_id` as it is USED (CSS Backgrounds 3 s4.1-4.3): a
/// side whose style is `none` or `hidden` has no width; a side with a
/// visible style but no width of its own is `medium` (3px); and a side
/// without a colour of its own is `currentcolor`, the element's text colour.
/// Before, a side without a declared colour painted transparent - nothing -
/// and a style alone had no width, so `border-top-style: solid;
/// border-top-width: medium` drew nothing at all (WPT
/// border-top-width-medium).
///
/// SVG shapes store `stroke` and `stroke-width` in the border color and border width. They are
/// returned as declared, because a stroke has no border style that could change them (see
/// `svg_stroke_for`). Only `stroke: currentcolor` is replaced by the text color of the shape.
#[must_use]
pub fn get_border_info(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> BorderInfo {
    use azul_css::{
        css::CssPropertyValue,
        props::style::{
            border::{
                BorderStyle, StyleBorderBottomColor, StyleBorderLeftColor, StyleBorderRightColor,
                StyleBorderTopColor,
            },
            LayoutBorderBottomWidth, LayoutBorderLeftWidth, LayoutBorderRightWidth,
            LayoutBorderTopWidth,
        },
    };

    let mut info = declared_border_info(styled_dom, node_id, node_state);
    let node_data = &styled_dom.node_data.as_container()[node_id];
    let cache = &styled_dom.css_property_cache.ptr;
    if node_data.get_svg_data().is_some() {
        // The CSS parser stores `stroke: currentcolor` as `Initial`, because `currentcolor` is the
        // initial value of a border color. Replace it with the text color here. For a shape without
        // a `stroke`, `declared` is `None`, and the shape is drawn without an outline.
        let declared = cache.get_border_top_color(node_data, &node_id, node_state);
        if matches!(declared, Some(CssPropertyValue::Initial)) {
            info.colors.top = Some(CssPropertyValue::Exact(StyleBorderTopColor {
                inner: get_used_text_color(styled_dom, node_id, node_state),
            }));
        }
        return info;
    }
    let mut current_color: Option<ColorU> = None;

    macro_rules! used_side {
        ($side:ident, $Width:ident, $Color:ident, $declared_color:ident) => {{
            let style = info
                .styles
                .$side
                .as_ref()
                .and_then(|v| v.get_property())
                .map_or(BorderStyle::None, |s| s.inner);
            let declared_width = match info.widths.$side.as_ref().and_then(|v| v.get_property()) {
                Some(w) => MultiValue::Exact(w.inner),
                None => MultiValue::Initial,
            };
            info.widths.$side = Some(CssPropertyValue::Exact($Width {
                inner: used_border_width(declared_width, style),
            }));
            let has_no_colour = info
                .colors
                .$side
                .as_ref()
                .and_then(|v| v.get_property())
                .is_none();
            if has_no_colour && !matches!(style, BorderStyle::None | BorderStyle::Hidden) {
                // "No colour" from the compact cache is also an explicit
                // `transparent` (it packs both as 0): the cascade tells
                // which. Only a side with no colour at all is currentcolor.
                let declared = cache
                    .$declared_color(node_data, &node_id, node_state)
                    .and_then(|v| v.get_property())
                    .map(|c| c.inner);
                let color = match declared {
                    Some(c) => c,
                    None => *current_color.get_or_insert_with(|| {
                        get_used_text_color(styled_dom, node_id, node_state)
                    }),
                };
                info.colors.$side = Some(CssPropertyValue::Exact($Color { inner: color }));
            }
        }};
    }
    used_side!(top, LayoutBorderTopWidth, StyleBorderTopColor, get_border_top_color);
    used_side!(right, LayoutBorderRightWidth, StyleBorderRightColor, get_border_right_color);
    used_side!(bottom, LayoutBorderBottomWidth, StyleBorderBottomColor, get_border_bottom_color);
    used_side!(left, LayoutBorderLeftWidth, StyleBorderLeftColor, get_border_left_color);
    // Increased contrast: a border is seen at 4.5:1 on what lies behind the box.
    if super::presentation::Presentation::of(styled_dom).more_contrast {
        macro_rules! present_side {
            ($side:ident, $Color:ident) => {
                if let Some(CssPropertyValue::Exact(color)) = info.colors.$side {
                    info.colors.$side = Some(CssPropertyValue::Exact($Color {
                        inner: super::presentation::present_edge(styled_dom, node_id, color.inner),
                    }));
                }
            };
        }
        present_side!(top, StyleBorderTopColor);
        present_side!(right, StyleBorderRightColor);
        present_side!(bottom, StyleBorderBottomColor);
        present_side!(left, StyleBorderLeftColor);
    }
    info
}

/// What a node paints in the colour of its text ([`get_used_text_color`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InTheTextColour {
    /// Its text alone.
    ItsText,
    /// Its border, its background or its outline too: `currentcolor`.
    ItsBoxToo,
    /// What is drawn inside it too: an icon that is flooded with the text colour, an SVG shape.
    WhatIsInsideToo,
}

/// What `node_id` paints in the colour of its text, for a change of that colour alone. (A colour that is not declared
/// counts as the text's, also on a side that turns out to be transparent.)
#[must_use]
pub fn what_is_in_the_text_colour(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> InTheTextColour {
    use azul_css::props::{
        basic::color::is_current_color_token,
        style::{border::BorderStyle, filter::StyleFilter, StyleBackgroundContent},
    };

    let flooded = get_filter(styled_dom, node_id, node_state).is_some_and(|filters| {
        filters.as_ref().iter().any(|filter| matches!(filter, StyleFilter::Flood(color) if is_current_color_token(*color)))
    });
    if flooded || styled_dom.node_data.as_container()[node_id].get_svg_data().is_some() {
        return InTheTextColour::WhatIsInsideToo;
    }
    let info = declared_border_info(styled_dom, node_id, node_state);
    macro_rules! in_the_text_colour {
        ($side:ident) => {{
            let style = info.styles.$side.as_ref().and_then(|v| v.get_property()).map_or(BorderStyle::None, |s| s.inner);
            !matches!(style, BorderStyle::None | BorderStyle::Hidden)
                && info.colors.$side.as_ref().and_then(|v| v.get_property()).is_none()
        }};
    }
    let border = in_the_text_colour!(top)
        || in_the_text_colour!(right)
        || in_the_text_colour!(bottom)
        || in_the_text_colour!(left);
    let background = own_background(styled_dom, node_id, node_state)
        .0
        .iter()
        .any(|layer| matches!(layer, StyleBackgroundContent::Color(color) if is_current_color_token(*color)));
    let outline = || {
        outline_value(styled_dom, node_id, node_state, |cache, data, id, state| {
            cache.get_outline_style(data, id, state).copied()
        })
        .is_some_and(|style| !matches!(style.inner, BorderStyle::None | BorderStyle::Hidden))
            && outline_value(styled_dom, node_id, node_state, |cache, data, id, state| {
                cache.get_outline_color(data, id, state).copied()
            })
            .is_none()
    };
    if border || background || outline() {
        InTheTextColour::ItsBoxToo
    } else {
        InTheTextColour::ItsText
    }
}

/// How the outline of a box is painted (CSS UI 4 s4), every length in px: `None` from
/// [`get_outline_info`] when it paints nothing.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct OutlineInfo {
    /// The thickness of the ring, above 0.
    pub width: f32,
    /// The gap between the border edge and the ring, negative for a ring over the border.
    pub offset: f32,
    /// The line style of the ring: never `none` or `hidden`.
    pub style: azul_css::props::style::border::BorderStyle,
    /// The colour of the ring, never transparent.
    pub color: ColorU,
}

/// The greatest `outline-width` or `outline-offset`, in px: no window shows a ring further from
/// its box than this, and a rectangle that big costs every renderer what a window does. A length
/// beyond it is read as it, with a diagnostic.
pub const MAX_OUTLINE_LENGTH_PX: f32 = 8192.0;

/// The outline of `node_id` as it is USED (CSS UI 4 s4): `None` when it paints nothing - the
/// style is `none` (the initial one), the used width is 0, or the colour is transparent. A width
/// without a declaration is `medium` (3px) and a colour without one is `currentcolor`, the
/// element's text colour. Lengths are resolved against the box's own font size and viewport and
/// scaled by its zoom. A document that declares no style other than `none` is not asked at all.
#[must_use]
pub fn get_outline_info(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    viewport: PhysicalSize,
) -> Option<OutlineInfo> {
    use azul_css::{
        compact_cache::DOM_HAS_OUTLINE,
        props::style::border::BorderStyle,
    };

    let cache = &styled_dom.css_property_cache.ptr;
    if cache
        .compact_cache
        .as_ref()
        .is_some_and(|cc| !cc.dom_declared(DOM_HAS_OUTLINE))
    {
        return None;
    }
    let style = outline_value(styled_dom, node_id, node_state, |cache, data, id, state| {
        cache.get_outline_style(data, id, state).copied()
    })?
    .inner;
    if matches!(style, BorderStyle::None | BorderStyle::Hidden) {
        return None;
    }
    let width = outline_value(styled_dom, node_id, node_state, |cache, data, id, state| {
        cache.get_outline_width(data, id, state).copied()
    })
    .map_or(azul_css::props::basic::pixel::MEDIUM_BORDER_THICKNESS, |w| w.inner);
    let width = capped_length_px(
        outline_length_px(styled_dom, node_id, node_state, viewport, width),
        MAX_OUTLINE_LENGTH_PX,
        "outline-width",
        "the greatest that sets a ring around a box",
    );
    if width <= 0.0 {
        return None;
    }
    let offset = outline_value(styled_dom, node_id, node_state, |cache, data, id, state| {
        cache.get_outline_offset(data, id, state).copied()
    })
    .map_or(0.0, |o| {
        capped_length_px(
            outline_length_px(styled_dom, node_id, node_state, viewport, o.inner),
            MAX_OUTLINE_LENGTH_PX,
            "outline-offset",
            "the greatest that sets a ring around a box",
        )
    });
    let declared = outline_value(styled_dom, node_id, node_state, |cache, data, id, state| {
        cache.get_outline_color(data, id, state).copied()
    });
    let color = match declared {
        Some(color) => system_colors_resolved(styled_dom, color.inner),
        None => get_used_text_color(styled_dom, node_id, node_state),
    };
    // Increased contrast: a ring is seen at 4.5:1 on what lies behind the box, as a border is.
    let color = super::presentation::present_edge(styled_dom, node_id, color);
    if color.a == 0 {
        return None;
    }
    Some(OutlineInfo {
        width,
        offset,
        style,
        color,
    })
}

/// The value of one outline property of `node_id`, `None` when it declares none (or `initial`,
/// `unset`): an `inherit` is the parent's value, up the chain.
fn outline_value<T: Clone>(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    read: impl Fn(
        &azul_core::prop_cache::CssPropertyCache,
        &azul_core::dom::NodeData,
        &NodeId,
        &StyledNodeState,
    ) -> Option<CssPropertyValue<T>>,
) -> Option<T> {
    let cache = &styled_dom.css_property_cache.ptr;
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let styled_nodes = styled_dom.styled_nodes.as_container();
    let mut id = node_id;
    let mut state = node_state;
    for _ in 0..=styled_dom.node_data.len() {
        let data = &styled_dom.node_data.as_container()[id];
        match read(cache, data, &id, state)? {
            CssPropertyValue::Exact(value) => return Some(value),
            CssPropertyValue::Inherit => {
                id = hierarchy.get(id)?.parent_id()?;
                state = &styled_nodes[id].styled_node_state;
            }
            _ => return None,
        }
    }
    None
}

/// A length of an outline of the box `node_id`, in px, uncapped: an `em` is the box's own font
/// size, a `rem` the root's, a viewport length the window's; a zoom scales an absolute length
/// like any other ([`zoomed_length`]).
fn outline_length_px(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    viewport: PhysicalSize,
    length: PixelValue,
) -> f32 {
    let resolved = super::calc::resolve_pixel_value_with_viewport(
        &length,
        0.0,
        get_element_font_size_in_viewport(styled_dom, node_id, node_state, viewport),
        get_root_font_size(styled_dom, node_state),
        viewport.width,
        viewport.height,
    );
    zoomed_length(styled_dom, node_id, length.metric, resolved)
}

/// The used width of one border side (CSS Backgrounds 3 s4.3): 0 when its
/// style is `none` or `hidden`, its declared width, else `medium` (3px, the
/// initial value - a side with a style but no width has one). The one rule
/// the box model (`layout_tree`'s box props) and the painter
/// ([`get_border_info`]) share.
#[must_use]
pub const fn used_border_width(
    declared: MultiValue<PixelValue>,
    style: azul_css::props::style::border::BorderStyle,
) -> PixelValue {
    use azul_css::props::style::border::BorderStyle;
    if matches!(style, BorderStyle::None | BorderStyle::Hidden) {
        return PixelValue::const_px(0);
    }
    match declared {
        MultiValue::Exact(pv) => pv,
        _ => azul_css::props::basic::pixel::MEDIUM_BORDER_THICKNESS,
    }
}

/// Whether a border width read from the compact cache has to be read from
/// the cascade instead: the cache stores resolved px only, so a width in
/// another unit (`1in`, `0.25em`) or an explicit `inherit` is a sentinel
/// (`PX_SLOT_SENTINEL` / `PX_SLOT_INHERIT`) that means "ask the cascade",
/// not "no width". (`auto` / `initial` are the initial `medium`.)
pub(crate) const fn compact_border_width_needs_cascade(
    raw: azul_css::compact_cache::PxSlot,
) -> bool {
    raw >= azul_css::compact_cache::PX_SLOT_THRESHOLD
        && raw != azul_css::compact_cache::PX_SLOT_AUTO
        && raw != azul_css::compact_cache::PX_SLOT_INITIAL
}

/// The border of `node_id` as the cascade declared it: `None` for a side
/// that declares nothing. [`get_border_info`] turns it into the used one.
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
fn declared_border_info(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> BorderInfo {
    use azul_css::{
        css::CssPropertyValue,
        props::{
            basic::color::ColorU,
            style::{
                border::{
                    BorderStyle, StyleBorderBottomColor, StyleBorderBottomStyle,
                    StyleBorderLeftColor, StyleBorderLeftStyle, StyleBorderRightColor,
                    StyleBorderRightStyle, StyleBorderTopColor, StyleBorderTopStyle,
                },
                LayoutBorderBottomWidth, LayoutBorderLeftWidth, LayoutBorderRightWidth,
                LayoutBorderTopWidth,
            },
        },
    };

    use crate::solver3::display_list::{StyleBorderColors, StyleBorderStyles, StyleBorderWidths};

    // FAST PATH: compact cache for normal state
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            let idx = node_id.index();

            // Border widths: decode from the compact slot (thousandths of a px).
            // Previously this block called the slow convenience getters
            // despite being in the "fast path" branch — 2014 slow walks
            // per width × 4 widths per cold excel.html layout. Fixed
            // 2026-04-17.
            // (`None` for every sentinel: `auto`, `initial` and the rest.)
            let make_width_px = azul_css::compact_cache::px_slot_length;
            // A width the cache could not resolve (`1in`, `0.25em`:
            // `compact_border_width_needs_cascade`) is read from the
            // cascade - decoded as "no width" it painted `medium` (3px)
            // around a box the layout gave the real width.
            let cascade = &styled_dom.css_property_cache.ptr;
            let node_data = &styled_dom.node_data.as_container()[node_id];
            let (top_raw, right_raw, bottom_raw, left_raw) = (
                cc.get_border_top_width_raw(idx),
                cc.get_border_right_width_raw(idx),
                cc.get_border_bottom_width_raw(idx),
                cc.get_border_left_width_raw(idx),
            );
            let widths = StyleBorderWidths {
                top: if compact_border_width_needs_cascade(top_raw) {
                    cascade.get_border_top_width(node_data, &node_id, node_state).copied()
                } else {
                    make_width_px(top_raw)
                        .map(|px| CssPropertyValue::Exact(LayoutBorderTopWidth { inner: px }))
                },
                right: if compact_border_width_needs_cascade(right_raw) {
                    cascade.get_border_right_width(node_data, &node_id, node_state).copied()
                } else {
                    make_width_px(right_raw)
                        .map(|px| CssPropertyValue::Exact(LayoutBorderRightWidth { inner: px }))
                },
                bottom: if compact_border_width_needs_cascade(bottom_raw) {
                    cascade.get_border_bottom_width(node_data, &node_id, node_state).copied()
                } else {
                    make_width_px(bottom_raw)
                        .map(|px| CssPropertyValue::Exact(LayoutBorderBottomWidth { inner: px }))
                },
                left: if compact_border_width_needs_cascade(left_raw) {
                    cascade.get_border_left_width(node_data, &node_id, node_state).copied()
                } else {
                    make_width_px(left_raw)
                        .map(|px| CssPropertyValue::Exact(LayoutBorderLeftWidth { inner: px }))
                },
            };

            // Border colors from compact cache.
            //
            // SENTINEL COLLISION: the cache packs RGBA into one u32 and uses
            // raw == 0 as "unset" — which is the same encoding as explicit
            // transparent black {0,0,0,0}. Both therefore decode to `None`.
            // That is safe ONLY because every consumer treats a missing
            // border color as "paint nothing" (see the transparent
            // `default_color` in cpurender/raster.rs); do not map `None`
            // to any visible color downstream.
            let make_color = |raw: u32| -> Option<ColorU> {
                if raw == 0 {
                    None
                } else {
                    Some(ColorU {
                        r: ((raw >> 24) & 0xFF) as u8,
                        g: ((raw >> 16) & 0xFF) as u8,
                        b: ((raw >> 8) & 0xFF) as u8,
                        a: (raw & 0xFF) as u8,
                    })
                }
            };

            let colors = StyleBorderColors {
                top: make_color(cc.get_border_top_color_raw(idx))
                    .map(|c| CssPropertyValue::Exact(StyleBorderTopColor { inner: c })),
                right: make_color(cc.get_border_right_color_raw(idx))
                    .map(|c| CssPropertyValue::Exact(StyleBorderRightColor { inner: c })),
                bottom: make_color(cc.get_border_bottom_color_raw(idx))
                    .map(|c| CssPropertyValue::Exact(StyleBorderBottomColor { inner: c })),
                left: make_color(cc.get_border_left_color_raw(idx))
                    .map(|c| CssPropertyValue::Exact(StyleBorderLeftColor { inner: c })),
            };

            // Border styles from compact cache
            let styles = StyleBorderStyles {
                top: Some(CssPropertyValue::Exact(StyleBorderTopStyle {
                    inner: cc.get_border_top_style(idx),
                })),
                right: Some(CssPropertyValue::Exact(StyleBorderRightStyle {
                    inner: cc.get_border_right_style(idx),
                })),
                bottom: Some(CssPropertyValue::Exact(StyleBorderBottomStyle {
                    inner: cc.get_border_bottom_style(idx),
                })),
                left: Some(CssPropertyValue::Exact(StyleBorderLeftStyle {
                    inner: cc.get_border_left_style(idx),
                })),
            };

            return BorderInfo {
                widths,
                colors: resolve_system_border_colors(colors, styled_dom),
                styles,
            };
        }
    }

    // SLOW PATH: full cascade
    let node_data = &styled_dom.node_data.as_container()[node_id];

    // Get all border widths
    let widths = StyleBorderWidths {
        top: styled_dom
            .css_property_cache
            .ptr
            .get_border_top_width(node_data, &node_id, node_state)
            .copied(),
        right: styled_dom
            .css_property_cache
            .ptr
            .get_border_right_width(node_data, &node_id, node_state)
            .copied(),
        bottom: styled_dom
            .css_property_cache
            .ptr
            .get_border_bottom_width(node_data, &node_id, node_state)
            .copied(),
        left: styled_dom
            .css_property_cache
            .ptr
            .get_border_left_width(node_data, &node_id, node_state)
            .copied(),
    };

    // Get all border colors
    let colors = StyleBorderColors {
        top: styled_dom
            .css_property_cache
            .ptr
            .get_border_top_color(node_data, &node_id, node_state)
            .copied(),
        right: styled_dom
            .css_property_cache
            .ptr
            .get_border_right_color(node_data, &node_id, node_state)
            .copied(),
        bottom: styled_dom
            .css_property_cache
            .ptr
            .get_border_bottom_color(node_data, &node_id, node_state)
            .copied(),
        left: styled_dom
            .css_property_cache
            .ptr
            .get_border_left_color(node_data, &node_id, node_state)
            .copied(),
    };

    // Get all border styles
    let styles = StyleBorderStyles {
        top: styled_dom
            .css_property_cache
            .ptr
            .get_border_top_style(node_data, &node_id, node_state)
            .copied(),
        right: styled_dom
            .css_property_cache
            .ptr
            .get_border_right_style(node_data, &node_id, node_state)
            .copied(),
        bottom: styled_dom
            .css_property_cache
            .ptr
            .get_border_bottom_style(node_data, &node_id, node_state)
            .copied(),
        left: styled_dom
            .css_property_cache
            .ptr
            .get_border_left_style(node_data, &node_id, node_state)
            .copied(),
    };

    BorderInfo {
        widths,
        colors: resolve_system_border_colors(colors, styled_dom),
        styles,
    }
}

/// The four border colours with a `system:` keyword's token resolved against
/// the cascade's own context: `border-*-color: system:<slot>` travels
/// through the cascade (and the compact cache) as a token, and every reader
/// of a border - the display list, SVG strokes, the inline-box borders -
/// takes it from [`get_border_info`].
fn resolve_system_border_colors(
    colors: crate::solver3::display_list::StyleBorderColors,
    styled_dom: &StyledDom,
) -> crate::solver3::display_list::StyleBorderColors {
    crate::solver3::display_list::StyleBorderColors {
        top: system_colors_resolved(styled_dom, colors.top),
        right: system_colors_resolved(styled_dom, colors.right),
        bottom: system_colors_resolved(styled_dom, colors.bottom),
        left: system_colors_resolved(styled_dom, colors.left),
    }
}

/// What an inline box (a `<span>`) paints around its fragments on the
/// lines: its background and its border, with the padding the background
/// covers and the font size its content area is measured by.
#[derive(Debug, Clone)]
pub struct InlineBoxPaint {
    /// The background colour, `None` when transparent (the PDF runs' form).
    pub background_color: Option<ColorU>,
    /// Every background layer, the colour included, in paint order.
    pub background_content: Vec<azul_css::props::style::StyleBackgroundContent>,
    /// Border widths and colours, padding and horizontal margins, in px.
    pub border: Option<crate::text3::cache::InlineBorderInfo>,
    /// The box's own font size: its content area is that font's height.
    pub font_size_px: f32,
    /// The ring around each fragment, if it has one ([`get_outline_info`]).
    pub outline: Option<OutlineInfo>,
}

/// What the inline box `node_id` paints ([`InlineBoxPaint`]), `None` when it
/// paints nothing: no background, no border wider than zero and no outline.
#[must_use]
pub fn get_inline_box_paint(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    viewport: PhysicalSize,
) -> Option<InlineBoxPaint> {
    let background = get_background_color(styled_dom, node_id, node_state);
    let background_color = (background.a > 0).then_some(background);
    let background_content = get_background_contents(styled_dom, node_id, node_state);
    let border_info = get_border_info(styled_dom, node_id, node_state);
    let border = get_inline_border_info(styled_dom, node_id, node_state, &border_info, viewport);
    let has_border = border
        .as_ref()
        .is_some_and(|b| b.top > 0.0 || b.right > 0.0 || b.bottom > 0.0 || b.left > 0.0);
    let outline = get_outline_info(styled_dom, node_id, node_state, viewport);
    if background_color.is_none() && background_content.is_empty() && !has_border && outline.is_none()
    {
        return None;
    }
    Some(InlineBoxPaint {
        background_color,
        background_content,
        border,
        font_size_px: get_element_font_size_in_viewport(styled_dom, node_id, node_state, viewport),
        outline,
    })
}

/// Convert `BorderInfo` to `InlineBorderInfo` for inline elements
///
/// This resolves the CSS property values to concrete pixel values and colors
/// that can be used during text rendering.
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
fn get_inline_border_info(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    border_info: &BorderInfo,
    viewport: PhysicalSize,
) -> Option<crate::text3::cache::InlineBorderInfo> {
    use crate::text3::cache::InlineBorderInfo;

    // Every edge of the inline box in px, resolved like a block's: viewport
    // units against the real viewport, an `em` against the element's own
    // font size (a label's `margin-right: -0.08em` gives back its tracking,
    // which is 0.08em of ITS size), a `rem` against the root's, and the
    // result scaled by the box's zoom (`scale_length_for_zoom`, the one rule
    // of every length the solver resolves).
    let em = (
        get_element_font_size_in_viewport(styled_dom, node_id, node_state, viewport),
        get_root_font_size(styled_dom, node_state),
    );
    let zoom = (
        get_effective_zoom(styled_dom, node_id),
        get_effective_zoom(styled_dom, NodeId::new(0)),
    );
    let length_px = |pv: &PixelValue| {
        let resolved = super::calc::resolve_pixel_value_with_viewport(
            pv,
            0.0,
            em.0,
            em.1,
            viewport.width,
            viewport.height,
        );
        scale_length_for_zoom(pv.metric, resolved, zoom.0, zoom.1)
    };
    let resolve_padding = |mv: MultiValue<PixelValue>, _viewport: PhysicalSize, _em: (f32, f32)| {
        match mv {
            MultiValue::Exact(pv) => length_px(&pv),
            _ => 0.0,
        }
    };

    macro_rules! border_width_px {
        ($field:expr) => {
            $field
                .as_ref()
                .and_then(|v| v.get_property())
                .map(|w| length_px(&w.inner))
                .unwrap_or(0.0)
        };
    }

    macro_rules! border_color {
        ($field:expr) => {
            $field
                .as_ref()
                .and_then(|v| v.get_property())
                .map(|c| c.inner)
                .unwrap_or(ColorU::BLACK)
        };
    }

    // Extract border-radius (simplified - uses the average of all corners if uniform)
    fn get_border_radius_px(
        styled_dom: &StyledDom,
        node_id: NodeId,
        node_state: &StyledNodeState,
    ) -> Option<f32> {
        let node_data = &styled_dom.node_data.as_container()[node_id];

        let top_left = styled_dom
            .css_property_cache
            .ptr
            .get_border_top_left_radius(node_data, &node_id, node_state)
            .and_then(|br| br.get_property().copied())
            .map(|v| v.inner.number.get());

        let top_right = styled_dom
            .css_property_cache
            .ptr
            .get_border_top_right_radius(node_data, &node_id, node_state)
            .and_then(|br| br.get_property().copied())
            .map(|v| v.inner.number.get());

        let bottom_left = styled_dom
            .css_property_cache
            .ptr
            .get_border_bottom_left_radius(node_data, &node_id, node_state)
            .and_then(|br| br.get_property().copied())
            .map(|v| v.inner.number.get());

        let bottom_right = styled_dom
            .css_property_cache
            .ptr
            .get_border_bottom_right_radius(node_data, &node_id, node_state)
            .and_then(|br| br.get_property().copied())
            .map(|v| v.inner.number.get());

        // If any radius is defined, use the maximum (for inline, uniform radius is most common)
        let radii: Vec<f32> = [top_left, top_right, bottom_left, bottom_right]
            .into_iter()
            .flatten()
            .collect();

        if radii.is_empty() {
            None
        } else {
            Some(radii.into_iter().fold(0.0f32, f32::max))
        }
    }

    let top = border_width_px!(&border_info.widths.top);
    let right = border_width_px!(&border_info.widths.right);
    let bottom = border_width_px!(&border_info.widths.bottom);
    let left = border_width_px!(&border_info.widths.left);

    let p_top = resolve_padding(
        get_css_padding_top(styled_dom, node_id, node_state),
        viewport,
        em,
    );
    let p_right = resolve_padding(
        get_css_padding_right(styled_dom, node_id, node_state),
        viewport,
        em,
    );
    let p_bottom = resolve_padding(
        get_css_padding_bottom(styled_dom, node_id, node_state),
        viewport,
        em,
    );
    let p_left = resolve_padding(
        get_css_padding_left(styled_dom, node_id, node_state),
        viewport,
        em,
    );

    // CSS 2.2 s10.3.1: an inline box's left and right margins apply (its
    // top and bottom ones do not). `auto` is 0.
    let m_left = resolve_padding(
        get_css_margin_left(styled_dom, node_id, node_state),
        viewport,
        em,
    );
    let m_right = resolve_padding(
        get_css_margin_right(styled_dom, node_id, node_state),
        viewport,
        em,
    );

    // Only return Some if there's actually a border, padding or margin
    let has_border = top > 0.0 || right > 0.0 || bottom > 0.0 || left > 0.0;
    let has_padding = p_top > 0.0 || p_right > 0.0 || p_bottom > 0.0 || p_left > 0.0;
    let has_margin = m_left != 0.0 || m_right != 0.0;
    if !has_border && !has_padding && !has_margin {
        return None;
    }

    // CSS 2.2 §8.6: detect direction for visual-order border/padding rendering in bidi
    let is_rtl = matches!(
        get_direction_property(styled_dom, node_id, node_state),
        MultiValue::Exact(StyleDirection::Rtl)
    );

    Some(InlineBorderInfo {
        top,
        right,
        bottom,
        left,
        top_color: border_color!(&border_info.colors.top),
        right_color: border_color!(&border_info.colors.right),
        bottom_color: border_color!(&border_info.colors.bottom),
        left_color: border_color!(&border_info.colors.left),
        radius: get_border_radius_px(styled_dom, node_id, node_state),
        padding_top: p_top,
        padding_right: p_right,
        padding_bottom: p_bottom,
        padding_left: p_left,
        is_first_fragment: true,
        is_last_fragment: true,
        is_rtl,
        margin_left: m_left,
        margin_right: m_right,
    })
}

// Selection and Caret Styling

/// Style information for text selection rendering
#[derive(Debug, Clone, Copy, Default)]
pub struct SelectionStyle {
    /// Background color of the selection highlight
    pub bg_color: ColorU,
    /// Text color when selected (overrides normal text color).
    ///
    /// `None` means "no authority said anything" — neither
    /// `-azul-selection-color` nor the system style — and the painter must then
    /// leave the glyph's normal colour alone. Use [`Self::text_color_or`]
    /// rather than testing this field, so that rule lives in one place.
    pub text_color: Option<ColorU>,
    /// Border radius for selection rectangles
    pub radius: f32,
}

impl SelectionStyle {
    /// The colour to paint a glyph that falls INSIDE the selection, given the
    /// colour it would otherwise have.
    ///
    /// The selection painter draws `bg_color` behind the glyphs, so with an
    /// opaque system highlight the unrecoloured glyphs are dark-on-dark; the
    /// text pass has to apply this to every glyph covered by a selection rect
    /// (`paint_inline_content`).
    #[must_use]
    pub fn text_color_or(&self, normal: ColorU) -> ColorU {
        self.text_color.unwrap_or(normal)
    }
}

/// Get selection style for a node
#[must_use]
pub fn get_selection_style(
    styled_dom: &StyledDom,
    node_id: Option<NodeId>,
    system_style: Option<&std::sync::Arc<azul_css::system::SystemStyle>>,
) -> SelectionStyle {
    let Some(node_id) = node_id else {
        return SelectionStyle::default();
    };

    let node_data = &styled_dom.node_data.as_container()[node_id];
    let node_state = &StyledNodeState::default();

    // What the system paints selected text in, for the mode this document shows and for a window with or without the
    // keyboard: its text selection, not the colour of a selected row (`SystemColors::selection_background`).
    let context = styled_dom.css_property_cache.ptr.dynamic_context.as_deref();
    let window = match context {
        Some(context) if !context.window_focused => WindowActivation::Inactive,
        _ => WindowActivation::Active,
    };
    let paint = system_style.map(|style| {
        style.text_selection(context.map_or(style.mode, |context| context.mode), window)
    });
    // Without a system: a half transparent blue.
    let default_bg = paint.map_or(ColorU { r: 51, g: 153, b: 255, a: 128 }, |paint| paint.background);

    // A `system:` keyword in either colour resolves against the cascade's
    // theme (the defaults below are concrete already).
    let bg_color = styled_dom
        .css_property_cache
        .ptr
        .get_selection_background_color(node_data, &node_id, node_state)
        .and_then(|c| c.get_property().copied())
        .map_or(default_bg, |c| system_colors_resolved(styled_dom, c).inner);

    // Try to get selection text color from CSS, otherwise use system color
    let default_text = paint.and_then(|paint| paint.text.into_option());

    let text_color = styled_dom
        .css_property_cache
        .ptr
        .get_selection_color(node_data, &node_id, node_state)
        .and_then(|c| c.get_property().copied())
        .map(|c| system_colors_resolved(styled_dom, c).inner)
        .or(default_text);

    let radius = styled_dom
        .css_property_cache
        .ptr
        .get_selection_radius(node_data, &node_id, node_state)
        .and_then(|r| r.get_property().copied())
        .map_or(0.0, |r| {
            r.inner
                .to_pixels_internal(0.0, DEFAULT_EM_SIZE, DEFAULT_EM_SIZE)
        });

    SelectionStyle {
        bg_color,
        text_color,
        radius,
    }
}

/// Style information for caret rendering.
#[derive(Debug, Clone, Copy)]
pub struct CaretStyle {
    /// Color of the caret bar
    pub color: ColorU,
    /// Width of the caret bar in pixels
    pub width: f32,
    /// Blink animation duration (0 = no blink).
    ///
    /// A [`CssDuration`], not a bare millisecond count, so a stylesheet written
    /// in the clockless `t` unit (`caret-animation-duration: 5t`) keeps its FRAME
    /// count all the way to the blink timer. Flattening it to milliseconds here
    /// would silently reintroduce wall-clock rounding.
    pub animation_duration: CssDuration,
}

impl Default for CaretStyle {
    fn default() -> Self {
        Self {
            color: ColorU::BLACK,
            width: DEFAULT_CARET_WIDTH_PX,
            animation_duration: CssDuration::from_millis(DEFAULT_CARET_BLINK_MS),
        }
    }
}

/// Get caret style for a node
#[must_use]
pub fn get_caret_style(styled_dom: &StyledDom, node_id: Option<NodeId>) -> CaretStyle {
    let Some(node_id) = node_id else {
        return CaretStyle::default();
    };

    let node_data = &styled_dom.node_data.as_container()[node_id];
    let node_state = &StyledNodeState::default();

    let color = styled_dom
        .css_property_cache
        .ptr
        .get_caret_color(node_data, &node_id, node_state)
        .and_then(|c| c.get_property().copied())
        // CSS `caret-color: auto` (the initial value) resolves to currentColor — the
        // element's text color — which by construction contrasts with the background.
        // Falling back to BLACK made the caret invisible on dark backgrounds / dark
        // system themes (and `color` IS inherited while `caret-color` may not be, so a
        // child text node still gets the right colour here).
        .map_or_else(|| {
            styled_dom
                .css_property_cache
                .ptr
                .get_text_color_or_default(node_data, &node_id, node_state)
                .inner
        }, |c| c.inner);
    // `caret-color: system:<slot>` - and `currentColor`, which may be a
    // `system:` keyword's token too - resolve against the cascade's theme:
    // the caret takes the colour the text itself is painted in.
    let color = system_colors_resolved(styled_dom, color);

    let width = styled_dom
        .css_property_cache
        .ptr
        .get_caret_width(node_data, &node_id, node_state)
        .and_then(|w| w.get_property().copied())
        .map_or(DEFAULT_CARET_WIDTH_PX, |w| {
            w.inner
                .to_pixels_internal(0.0, DEFAULT_EM_SIZE, DEFAULT_EM_SIZE)
        });

    // Bound first so the fallback is neither a lazy closure nor an inline call
    // in `map_or` — both shapes trip a clippy lint, and neither reads better.
    let default_blink = CssDuration::from_millis(DEFAULT_CARET_BLINK_MS);
    let animation_duration = styled_dom
        .css_property_cache
        .ptr
        .get_caret_animation_duration(node_data, &node_id, node_state)
        .and_then(|d| d.get_property().copied())
        .map_or(default_blink, |d| d.inner);

    CaretStyle {
        color,
        width,
        animation_duration,
    }
}

// Scrollbar Information

/// Get scrollbar information from a layout node.
///
/// Scrollbar requirements are computed during the layout phase in two paths:
/// - BFC layout: `compute_scrollbar_info()` in cache.rs
/// - Taffy layout: set in the measure callback in `taffy_bridge.rs`
///
/// If neither path set `scrollbar_info`, the node genuinely does not need
/// scrollbars. The previous heuristic (>3 children = force overflow) caused
/// false-positive scrollbars on normal containers.
#[must_use]
pub fn get_scrollbar_info_from_layout(node: &LayoutNode) -> ScrollbarRequirements {
    node.scrollbar_info.unwrap_or_default()
}

/// Resolve the **layout-effective** scrollbar width for a node, in pixels.
///
/// This combines three inputs:
/// 1. CSS `scrollbar-width` property on the node (`auto` → 16, `thin` → 8, `none` → 0)
/// 2. OS-level `ScrollbarPreferences.visibility` (overlay scrollbars → 0 layout reservation)
/// 3. Custom `-azul-scrollbar-style` width override
///
/// For **overlay** scrollbars (macOS `WhenScrolling`, or equivalent), this returns `0.0`
/// because overlay scrollbars are painted on top of content and do not consume layout space.
/// The scrollbar is still *rendered*, but no space is reserved during layout.
// +spec:overflow:b83014 - overlay scrollbars do not create scrollbar gutters
///
/// During display-list generation, use `get_scrollbar_style()` instead — that returns
/// the full visual style including the *paint* width (which may be non-zero for overlay).
pub fn get_layout_scrollbar_width_px<T: ParsedFontTrait>(
    ctx: &crate::solver3::LayoutContext<'_, T>,
    dom_id: NodeId,
    styled_node_state: &StyledNodeState,
) -> f32 {
    // Resolve the full scrollbar style (includes per-node CSS overrides + system style).
    // `reserve_width_px` already accounts for overlay vs legacy:
    //   overlay (WhenScrolling) → 0.0
    //   legacy (Always)         → visual_width_px
    let style = get_scrollbar_style_with(
        Some(&ctx.pass_memo.scrollbar_base),
        ctx.styled_dom,
        dom_id,
        styled_node_state,
        ctx.system_style.as_deref(),
        ctx.settings().dump_scrollbar_os,
    );
    style.reserve_width_px
}

get_css_property!(
    get_display_property_internal,
    get_display,
    LayoutDisplay,
    CssPropertyType::Display,
    compact = get_display
);

#[must_use]
pub fn get_display_property(
    styled_dom: &StyledDom,
    dom_id: Option<NodeId>,
) -> MultiValue<LayoutDisplay> {
    let Some(id) = dom_id else {
        return MultiValue::Exact(LayoutDisplay::Inline);
    };
    if is_hidden_footnote_mark(styled_dom, id) {
        return MultiValue::Exact(LayoutDisplay::None);
    }
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    get_display_property_internal(styled_dom, id, node_state)
}

/// Whether `node_id` is the `::footnote-call` or `::footnote-marker` of an
/// element that is no footnote in this layout: the marks are generated for
/// every element a rule gives `float: footnote`
/// (`azul_core::generated_content`), but the element is a footnote only on
/// paged media, and only while that `float` is what the cascade ends with
/// ([`is_footnote`]). Where it stays in the flow there is nothing to call
/// and nothing to mark, and the marks make no box.
#[must_use]
pub fn is_hidden_footnote_mark(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    let node_data = styled_dom.node_data.as_container();
    let Some(node) = node_data.get(node_id) else {
        return false;
    };
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let host = match node.get_node_type() {
        // The call stands in place of its footnote: the sibling before it.
        NodeType::FootnoteCall => hierarchy.get(node_id).and_then(azul_core::styled_dom::NodeHierarchyItem::next_sibling_id),
        NodeType::FootnoteMarker => hierarchy.get(node_id).and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id),
        _ => return false,
    };
    !host.is_some_and(|host| is_footnote(styled_dom, host))
}

/// Whether `display` makes an inline BOX - a span its parent's line flows
/// through, its text in the parent's inline formatting context: `inline`,
/// and `inline list-item` (an inline box that is a list item, its marker a
/// generated `::marker` child). An atomic inline (`inline-block`, ...) is
/// none.
#[must_use]
pub const fn is_inline_box_display(display: LayoutDisplay) -> bool {
    matches!(display, LayoutDisplay::Inline | LayoutDisplay::InlineListItem)
}

/// CSS Display Module Level 3: Blockification of display values.
///
/// When an element is floated, absolutely positioned, or is the root element,
/// its computed display value may be "blockified" per the table in CSS Display 3 §2.7.
/// This function returns the blockified display value without mutating any state.
#[allow(clippy::match_same_arms)]
// enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that can't
// merge)
#[must_use]
pub const fn blockify_display(raw_display: LayoutDisplay) -> LayoutDisplay {
    match raw_display {
        // Inline-level display types become their block-level equivalents
        LayoutDisplay::Inline => LayoutDisplay::Block,
        // An inline list item stays a list item (CSS Display 3 s2.7); an
        // inline-block one is a list item that, blockified as a float, an
        // absolute box or a flex item, establishes its own context anyway.
        LayoutDisplay::InlineListItem | LayoutDisplay::InlineBlockListItem => {
            LayoutDisplay::ListItem
        }
        // Per CSS Display 3 §2.7: inline-block blockifies to block
        // (for legacy reasons, loses its flow-root nature)
        LayoutDisplay::InlineBlock => LayoutDisplay::Block,
        LayoutDisplay::InlineFlex => LayoutDisplay::Flex,
        LayoutDisplay::InlineTable => LayoutDisplay::Table,
        LayoutDisplay::InlineGrid => LayoutDisplay::Grid,
        // CSS 2.2 §9.7: table-internal display values blockify to block
        // for absolutely positioned, floated, or root elements
        LayoutDisplay::TableRowGroup
        | LayoutDisplay::TableColumn
        | LayoutDisplay::TableColumnGroup
        | LayoutDisplay::TableHeaderGroup
        | LayoutDisplay::TableFooterGroup
        | LayoutDisplay::TableRow
        | LayoutDisplay::TableCell
        | LayoutDisplay::TableCaption => LayoutDisplay::Block,
        // css-display-3 §2.7: run-in blockifies to block.
        LayoutDisplay::RunIn => LayoutDisplay::Block,
        // Already block-level types are unchanged. NOTE: `display: contents`
        // on the ROOT element must compute to `block` (css-display-3 §2.5) -
        // that special case is the CALLER's to apply, since only it knows
        // whether the node is the root; for non-root elements `contents`
        // must pass through untouched.
        other => other,
    }
}

// +spec:positioning:c31c24 - blockification is a computed-value change for absolute/float/root
// elements
/// Resolves the computed display value for an element, applying blockification
/// rules per CSS Display Module Level 3 §2.7.
// +spec:display-property:641ac5 - computed display value applies blockification/inlinification (not
// "as specified")
///
/// This centralizes the blockification decision so that all layout phases
/// (`layout_tree`, sizing, positioning) use consistent display values.
// +spec:floats:52aea6 - computed display blockified for floated/positioned/root elements
// +spec:positioning:ce02a1 - out-of-flow boxes (floated or absolutely positioned) get blockified
// display four independent layout-state flags drive the blockification decision; bundling them
// into a struct would add ceremony without clarifying this pure decision function.
#[allow(clippy::fn_params_excessive_bools)]
#[must_use]
pub fn get_computed_display(
    raw_display: LayoutDisplay,
    is_absolute_or_fixed: bool,
    is_floated: bool,
    is_root: bool,
    is_flex_grid_child: bool,
) -> LayoutDisplay {
    if raw_display == LayoutDisplay::None {
        return LayoutDisplay::None;
    }
    // +spec:positioning:69468c - absolute/fixed blockifies the box
    if is_absolute_or_fixed || is_floated || is_root || is_flex_grid_child {
        blockify_display(raw_display)
    } else {
        raw_display
    }
}

// +spec:font-metrics:f7affa - vertical-align shorthand: maps CSS vertical-align values to inline
// layout alignment
/// Reads the CSS `vertical-align` property for a DOM node and converts it to
/// the text3 `VerticalAlign` enum used during inline layout.
// +spec:display-property:24c160 - vertical-align aligns inline-level box within the line
#[must_use]
pub fn get_vertical_align_for_node(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    // The layout viewport: `vw` / `vh` / `vmin` / `vmax` resolve against it
    // (a `vertical-align: 5vh` raised the box by the bare number, TEXT7).
    viewport: PhysicalSize,
) -> crate::text3::cache::VerticalAlign {
    let node_state = &styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
    let va = match get_vertical_align_property(styled_dom, dom_id, node_state) {
        MultiValue::Exact(v) => v,
        _ => StyleVerticalAlign::default(),
    };
    match va {
        StyleVerticalAlign::Baseline => crate::text3::cache::VerticalAlign::Baseline,
        StyleVerticalAlign::Top => crate::text3::cache::VerticalAlign::Top,
        StyleVerticalAlign::Middle => crate::text3::cache::VerticalAlign::Middle,
        StyleVerticalAlign::Bottom => crate::text3::cache::VerticalAlign::Bottom,
        StyleVerticalAlign::Sub => crate::text3::cache::VerticalAlign::Sub,
        StyleVerticalAlign::Superscript => crate::text3::cache::VerticalAlign::Super,
        StyleVerticalAlign::TextTop => crate::text3::cache::VerticalAlign::TextTop,
        StyleVerticalAlign::TextBottom => crate::text3::cache::VerticalAlign::TextBottom,
        // +spec:line-height:b41ee3 - percentage vertical-align: raise/lower by % of line-height, 0%
        // = baseline
        StyleVerticalAlign::Percentage(p) => {
            let font_size = get_element_font_size(styled_dom, dom_id, node_state);
            // The element's used line-height (`normal` as 1.2em).
            let line_height =
                get_used_line_height(styled_dom, dom_id, node_state, font_size, viewport)
                    .resolve(font_size, 0.0, 0.0, 0.0, 0);
            crate::text3::cache::VerticalAlign::Offset(p.normalized() * line_height)
        }
        // §10.8.1: <length> is absolute offset from baseline
        StyleVerticalAlign::Length(l) => {
            let font_size = get_element_font_size(styled_dom, dom_id, node_state);
            // em against the element's font size, rem against the root's, the
            // viewport units against the viewport; CSS `zoom` by its rule.
            let px = super::calc::resolve_pixel_value_with_viewport(
                &l,
                0.0,
                font_size,
                get_root_font_size(styled_dom, node_state),
                viewport.width,
                viewport.height,
            );
            crate::text3::cache::VerticalAlign::Offset(zoomed_length(
                styled_dom, dom_id, l.metric, px,
            ))
        }
    }
}

/// Per-document memo for [`get_style_properties`], owned by
/// [`crate::solver3::LayoutContext`].
///
/// Keyed on everything that can change the answer for a node: its index,
/// its `StyledNodeState` (`:hover`/`:focus`/`:disabled` select different
/// declarations) and the viewport (`vw`/`vh` and percentages resolve
/// against it). The DOCUMENT is not part of the key because the cache
/// belongs to one — see the field docs for why that matters.
/// Per-document memo for [`get_style_properties_cached`].
///
/// TWO maps on purpose. `by_node` answers "what is this node's style?" and
/// `by_value` answers "has anyone already built this exact style?".
///
/// With only the first, every node got its OWN `Arc` even when the computed
/// style was byte-identical — sharing by PRODUCER IDENTITY rather than by
/// RESULT VALUE. Measured before this: 672 distinct `Arc<StyleProperties>`
/// backing 31,086 glyphs on one markdown document, where the document has
/// on the order of ten distinct text styles. Stylo shipped the same defect
/// (109k `ComputedValues` where 2,200 were expected) and it is invisible
/// without counting the pointers, which is what `AZ_PROFILE=memory` now
/// does.
///
/// A THIRD map in front of the build, `by_inputs`. `by_value` finds an equal
/// style only after it was built, hashed and compared, so every node of a
/// pass still paid the build (the family list cloned, the font stack cloned
/// out of its memo: some fifteen allocations) for a style that was there. A
/// node whose INPUTS ([`StyleInputs`]) equal an earlier node's takes that
/// node's style without building: the 12,000 labels of a map view and their
/// texts build a handful of styles, not 24,000.
#[derive(Default, Debug)]
// the columns of the memo, named after what they are keyed by
#[allow(clippy::struct_field_names)]
pub struct StyleCache {
    /// Key: (node, pseudo-state, viewport w/h bits, cascade epoch). The epoch
    /// (`CssPropertyCache::cascade_epoch`) makes a restyle, a context change
    /// or a user override within one pass miss instead of serving the style
    /// resolved before it.
    by_node: HashMap<(u32, StyledNodeState, u32, u32, u64), std::sync::Arc<StyleProperties>>,
    /// Key: what the build reads of a node, for the nodes it reads nothing
    /// else of ([`style_inputs_of`]). Compared by equality, never by a hash
    /// alone.
    by_inputs: HashMap<StyleInputs, std::sync::Arc<StyleProperties>>,
    by_value: HashMap<u64, Vec<std::sync::Arc<StyleProperties>>>,
    /// The font-selector stacks the build of a style made, by what the
    /// builder reads: the stack of the document's body font is the same for
    /// every node that inherits it ([`FontStackMemo`]).
    pub(crate) font_stacks: FontStackMemo,
}

/// Everything [`get_style_properties`] reads of a node it reads nothing else
/// of ([`style_inputs_of`] says which nodes those are): the second key of
/// [`StyleCache`]. Two nodes with equal inputs have equal styles.
///
/// Every field is a VALUE the build reads, taken where the build takes it -
/// the node's compact slots, the two properties it asks the cascade for, the
/// font sizes its lengths resolve against - never a hash of them, and the map
/// compares keys by `==`. A field too many costs a shared style. A field too
/// few would hand a node another node's font or colour, which is why every
/// hit is checked against a real build in test and debug builds
/// ([`get_style_properties_cached`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct StyleInputs {
    /// `CssPropertyCache::cascade_epoch`: the cascade the slots were read
    /// from, and with it what is one per document - the context the `system:`
    /// colours and a theme's fonts resolve against, the family lists behind
    /// `font_family_hash`.
    cascade_epoch: u64,
    /// The viewport (`f32::to_bits`), as in the node key.
    viewport: (u32, u32),
    /// The system style the platform's font names come from, by the address
    /// of its `Arc` (0: none). The pass that owns the memo holds the `Arc`.
    system_style: usize,
    /// The tier-1 enums, whole: `font-style`, `display`.
    tier1: u64,
    /// `CompactNodeProps::font_size`, as encoded.
    font_size: u32,
    /// The parent's and the root's font size in px (`f32::to_bits`): what an
    /// inherited size, an `em` and a `rem` resolve against.
    parent_font_size_px: u32,
    root_font_size_px: u32,
    /// `CompactTextProps`: the colour, the family list, the weight, the width
    /// and the slant of the font, the line height and the two spacings, as
    /// encoded.
    text_color: u32,
    font_family_hash: u64,
    font_weight: u16,
    font_stretch: u16,
    font_oblique: i16,
    line_height: i16,
    letter_spacing: azul_css::compact_cache::PxSlot,
    word_spacing: azul_css::compact_cache::PxSlot,
    /// `CompactNodePropsCold::tab_size`, as encoded.
    tab_size: i16,
    /// `text-transform` as the cascade answers it for the node.
    text_transform: Option<azul_css::props::style::text::StyleTextTransform>,
    /// `vertical-align`, one of its keywords (a length or a percentage has no
    /// inputs: `style_inputs_of`).
    vertical_align: core::mem::Discriminant<crate::text3::cache::VerticalAlign>,
}

/// The [`StyleInputs`] of `dom_id`. `None` for a node whose style has an
/// input that is not among them; its style is built, as before:
///
/// - a node in any state but the normal one (every getter then reads the
///   cascade, tier by tier);
/// - a document that uses a viewport unit (the font-size memo is off) or a
///   CSS `zoom` (every length takes its node's zoom), or that declares
///   `font-variant-numeric`, `font-variant-caps`, `font-feature-settings`,
///   `font-variation-settings`, `font-optical-sizing`, `font-kerning`,
///   `font-variant-ligatures`, `font-variant-east-asian`, a `font-synthesis*`
///   longhand or `text-combine-upright` anywhere (the build then asks the
///   cascade for them; the `writing-mode` is a tier-1 slot, part of the key);
/// - a compact slot that sends the build to the cascade: a `font-size`, a
///   colour, a line height or a spacing the slot cannot hold;
/// - `bolder` / `lighter` (resolved against the parent's weight), a
///   `text-decoration` of its own, a colour an ancestor's runtime override
///   hands down, a `vertical-align` length or percentage, a `tab-size` that
///   is a length;
/// - an inline box that paints or moves something: a background, a border,
///   padding, a horizontal margin (all of it is in the box's style).
///
/// What is left reads the fields of the key and what is one per document and
/// cascade (the dynamic context, the family lists, the `DOM_HAS_*` flags): a
/// plain label and its text.
fn style_inputs_of(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    system_style: Option<&std::sync::Arc<azul_css::system::SystemStyle>>,
    viewport_size: PhysicalSize,
) -> Option<StyleInputs> {
    use azul_css::compact_cache as compact;

    // The web lift has neither the font-size nor the zoom memo
    // (`memoised_font_size`, `document_has_zoom`): asking here would walk
    // the document for every node.
    if cfg!(feature = "web_lift") {
        return None;
    }
    let styled_nodes = styled_dom.styled_nodes.as_container();
    let node_state = &styled_nodes.get(dom_id)?.styled_node_state;
    if !node_state.is_normal() {
        return None;
    }
    let node_data_container = styled_dom.node_data.as_container();
    let node_data = node_data_container.get(dom_id)?;
    let cache = &styled_dom.css_property_cache.ptr;
    let cc = cache.compact_cache.as_ref()?;
    if cc.uses_viewport_units
        || cc.dom_declared(
            compact::DOM_HAS_FONT_VARIANT_NUMERIC
                | compact::DOM_HAS_FONT_VARIANT_CAPS
                | compact::DOM_HAS_FONT_FEATURE_SETTINGS
                | compact::DOM_HAS_FONT_VARIATION_SETTINGS
                | compact::DOM_HAS_FONT_OPTICAL_SIZING
                | compact::DOM_HAS_FONT_KERNING
                | compact::DOM_HAS_FONT_VARIANT_LIGATURES
                | compact::DOM_HAS_FONT_VARIANT_EAST_ASIAN
                | compact::DOM_HAS_FONT_SYNTHESIS
                | compact::DOM_HAS_FONT_VARIANT_POSITION
                | compact::DOM_HAS_TEXT_RENDERING
                | compact::DOM_HAS_HANGING_PUNCTUATION
                | compact::DOM_HAS_TEXT_COMBINE_UPRIGHT,
        )
    {
        return None;
    }

    let idx = dom_id.index();
    let tier1 = *cc.tier1_enums.get(idx)?;
    let dims = cc.tier2_dims.get(idx)?;
    let cold = cc.tier2_cold.get(idx)?;
    let text = cc.tier2b_text.get(idx)?;

    // The slots for which the build leaves the compact cache: a font size
    // that is neither a length nor "the parent's", a line height the slot
    // cannot hold, no colour, a spacing that is no px.
    let font_size = dims.font_size;
    let font_size_from_cascade = font_size >= compact::U32_SENTINEL_THRESHOLD
        && font_size != compact::U32_SENTINEL
        && font_size != compact::U32_INHERIT
        && font_size != compact::U32_INITIAL;
    let line_height_from_cascade = text.line_height >= compact::I16_SENTINEL_THRESHOLD
        && text.line_height != compact::I16_SENTINEL;
    if font_size_from_cascade
        || line_height_from_cascade
        || text.text_color == 0
        || text.letter_spacing >= compact::PX_SLOT_THRESHOLD
        || text.word_spacing >= compact::PX_SLOT_THRESHOLD
        || cold.hot_flags & compact::HOT_FLAG_HAS_TEXT_DECORATION != 0
        || cold.tab_size == compact::I16_AUTO
        || compact::decode_font_weight_slot(text.font_weight).is_relative()
    {
        return None;
    }
    if document_has_zoom(styled_dom) || inherited_color_override(styled_dom, dom_id).is_some() {
        return None;
    }

    // What an inline box paints around its text and how far its edges move
    // the pen is in its style and nowhere in the key: only a box with none
    // of it. (Any other display: the build reads none of it.)
    let display = match get_display_property(styled_dom, Some(dom_id)) {
        MultiValue::Exact(v) => v,
        _ => LayoutDisplay::Inline,
    };
    if matches!(
        display,
        LayoutDisplay::Inline | LayoutDisplay::InlineBlock | LayoutDisplay::InlineBlockListItem
    ) {
        // The slots first, so that a decorated box is not asked for its
        // decoration twice (here and by its build).
        if cold.hot_flags & compact::HOT_FLAG_HAS_BACKGROUND != 0
            || cold.border_styles_packed != 0
            || dims.padding_top != 0
            || dims.padding_right != 0
            || dims.padding_bottom != 0
            || dims.padding_left != 0
            || dims.margin_left != 0
            || dims.margin_right != 0
        {
            return None;
        }
        // Then the build's own three reads, which also know what the slots
        // do not say (the stroke of an SVG shape, the background an `<html>`
        // takes from its `<body>`).
        if get_background_color(styled_dom, dom_id, node_state).a > 0
            || !get_background_contents(styled_dom, dom_id, node_state).is_empty()
        {
            return None;
        }
        let border_info = get_border_info(styled_dom, dom_id, node_state);
        if get_inline_border_info(styled_dom, dom_id, node_state, &border_info, viewport_size)
            .is_some()
        {
            return None;
        }
    }

    // The two properties the build asks the cascade for in every state
    // (`text-transform` only in a DOM that declares it somewhere, as the
    // build: `DOM_HAS_TEXT_TRANSFORM`).
    let text_transform = cc
        .dom_declared(compact::DOM_HAS_TEXT_TRANSFORM)
        .then(|| cache.get_text_transform(node_data, &dom_id, node_state))
        .flatten()
        .and_then(|v| v.get_property().copied());
    let vertical_align = get_vertical_align_for_node(styled_dom, dom_id, viewport_size);
    if matches!(vertical_align, crate::text3::cache::VerticalAlign::Offset(_)) {
        return None;
    }

    Some(StyleInputs {
        cascade_epoch: cache.cascade_epoch,
        viewport: (viewport_size.width.to_bits(), viewport_size.height.to_bits()),
        system_style: system_style.map_or(0, |style| std::sync::Arc::as_ptr(style) as usize),
        tier1,
        font_size,
        parent_font_size_px: get_parent_font_size(styled_dom, dom_id, node_state).to_bits(),
        root_font_size_px: get_root_font_size(styled_dom, node_state).to_bits(),
        text_color: text.text_color,
        font_family_hash: text.font_family_hash,
        font_weight: text.font_weight,
        font_stretch: text.font_stretch,
        font_oblique: text.font_oblique,
        line_height: text.line_height,
        letter_spacing: text.letter_spacing,
        word_spacing: text.word_spacing,
        tab_size: cold.tab_size,
        text_transform,
        vertical_align: core::mem::discriminant(&vertical_align),
    })
}

/// Whether `style` equals itself: not when one of its lengths is NaN (a
/// degenerate viewport or font size), which no other style equals either.
#[cfg(any(test, debug_assertions))]
fn style_equals_itself(style: &StyleProperties) -> bool {
    let same = style;
    style == same
}

/// The nodes whose style [`get_style_properties_cached`] resolved on this
/// thread since a test last cleared the set - built, or taken by its inputs:
/// every ask the node key did not answer - and how often it resolved the
/// style of a node that is in it already (`audit_tests::a3_solver`: a pass
/// resolves a node's style once, the reconcile and the layout share one memo).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static STYLE_BUILT_NODES: core::cell::RefCell<std::collections::HashSet<u32>> =
        core::cell::RefCell::new(std::collections::HashSet::new());
    pub(crate) static STYLE_REBUILDS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The second key of the style memo, counted on this thread
/// (`audit_tests::a3_solver::styles`): how often a node took an earlier
/// node's style by its inputs, which nodes did, and how many styles were
/// built because neither key had them - the builds of a release build. (The
/// build by which a hit checks itself in test and debug builds is not
/// counted.)
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static STYLE_VALUE_HITS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    pub(crate) static STYLE_VALUE_HIT_NODES: core::cell::RefCell<std::collections::HashSet<u32>> =
        core::cell::RefCell::new(std::collections::HashSet::new());
    pub(crate) static STYLE_BUILDS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// [`get_style_properties`], memoised in a caller-owned per-document cache
/// and shared behind an `Arc`.
///
/// The cache is passed separately from `styled_dom` rather than taking the
/// whole `LayoutContext`, so callers can hand over two disjoint fields of
/// the same context without a borrow conflict.
///
/// # Panics
///
/// In test and debug builds, when a style taken by its inputs
/// ([`StyleInputs`]) is not the style the node builds: the key lacks an
/// input.
#[must_use]
pub fn get_style_properties_cached(
    cache: &mut StyleCache,
    styled_dom: &StyledDom,
    dom_id: NodeId,
    system_style: Option<&std::sync::Arc<azul_css::system::SystemStyle>>,
    viewport_size: PhysicalSize,
) -> std::sync::Arc<StyleProperties> {
    let node_state = styled_dom
        .styled_nodes
        .as_container()
        .get(dom_id)
        .map_or_default(|n| n.styled_node_state);
    let key = (
        dom_id.index() as u32,
        node_state,
        viewport_size.width.to_bits(),
        viewport_size.height.to_bits(),
        styled_dom.get_css_property_cache().cascade_epoch,
    );
    if let Some(v) = cache.by_node.get(&key) {
        drop(crate::probe::Probe::span("style_props_memo_hit"));
        return std::sync::Arc::clone(v);
    }
    #[cfg(test)]
    STYLE_BUILT_NODES.with(|built| {
        if !built.borrow_mut().insert(key.0) {
            STYLE_REBUILDS.with(|n| n.set(n.get() + 1));
        }
    });

    // The second key, in front of the build: a node whose inputs equal an
    // earlier node's takes that node's style.
    let inputs = style_inputs_of(styled_dom, dom_id, system_style, viewport_size);
    let by_inputs = match &inputs {
        Some(inputs) => cache.by_inputs.get(inputs).cloned(),
        None => None,
    };
    if let Some(shared) = by_inputs {
        drop(crate::probe::Probe::span("style_props_inputs_hit"));
        #[cfg(test)]
        {
            STYLE_VALUE_HITS.with(|n| n.set(n.get() + 1));
            STYLE_VALUE_HIT_NODES.with(|nodes| {
                nodes.borrow_mut().insert(key.0);
            });
        }
        // THE CHECK OF THE KEY. In test and debug builds every hit builds
        // the style the long way as well and compares: a difference means
        // the build read something of this node that `StyleInputs` does not
        // hold, and the node would be drawn in another node's style. The
        // crate's whole test suite runs through here; a release build skips
        // the build, which is the point of the key.
        #[cfg(any(test, debug_assertions))]
        {
            // Built without the memo of the font stacks: the check must not depend on it.
            let built = get_style_properties(styled_dom, dom_id, system_style, viewport_size);
            assert!(
                *shared == built || !style_equals_itself(&built),
                "style memo: node {} took the style of an earlier node with the same inputs, \
                 and its own style is another one - `getters::StyleInputs` lacks something \
                 `get_style_properties_for_state` reads (add it to the key, or to the nodes \
                 `style_inputs_of` answers `None` for)\n  inputs: {:?}\n  taken:  {:?}\n  \
                 built:  {:?}",
                dom_id.index(),
                inputs,
                shared,
                built
            );
        }
        cache.by_node.insert(key, std::sync::Arc::clone(&shared));
        return shared;
    }

    let _p = crate::probe::Probe::span("style_props_build");
    #[cfg(test)]
    STYLE_BUILDS.with(|n| n.set(n.get() + 1));
    let built = get_style_properties_with(
        Some(&mut cache.font_stacks),
        styled_dom,
        dom_id,
        system_style,
        viewport_size,
    );

    // Share by VALUE. Nodes that resolve to the same computed style get the
    // same allocation, so a thousand paragraphs cost one StyleProperties
    // rather than a thousand.
    //
    // The bucket is a Vec and the match is a real `==`, never the hash
    // alone: a 64-bit collision would otherwise hand two DIFFERENT styles
    // the same allocation and silently repaint text in the wrong font. The
    // Vec is length 1 in every non-colliding case.
    let value_hash = {
        use core::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        built.hash(&mut h);
        h.finish()
    };
    let bucket = cache.by_value.entry(value_hash).or_default();
    let shared = if let Some(existing) = bucket.iter().find(|existing| ***existing == built) {
        drop(crate::probe::Probe::span("style_props_value_shared"));
        std::sync::Arc::clone(existing)
    } else {
        let fresh = std::sync::Arc::new(built);
        bucket.push(std::sync::Arc::clone(&fresh));
        fresh
    };
    cache.by_node.insert(key, std::sync::Arc::clone(&shared));
    if let Some(inputs) = inputs {
        cache.by_inputs.insert(inputs, std::sync::Arc::clone(&shared));
    }
    shared
}

#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker cast
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
/// # Panics
///
/// Panics only on an internal indexing invariant (an in-range `get().unwrap()` over the font-family
/// list).
#[must_use]
pub fn get_style_properties(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    system_style: Option<&std::sync::Arc<azul_css::system::SystemStyle>>,
    viewport_size: PhysicalSize,
) -> StyleProperties {
    get_style_properties_with(None, styled_dom, dom_id, system_style, viewport_size)
}

/// [`get_style_properties`] keeping the font stacks it builds in `memo` (a
/// layout pass's, [`StyleCache`]'s): the stack of a family list is built once
/// for every node that inherits it. Without a memo every call builds its own.
#[must_use]
pub fn get_style_properties_with(
    memo: Option<&mut FontStackMemo>,
    styled_dom: &StyledDom,
    dom_id: NodeId,
    system_style: Option<&std::sync::Arc<azul_css::system::SystemStyle>>,
    viewport_size: PhysicalSize,
) -> StyleProperties {
    let node_state = styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
    get_style_properties_for_state_with(
        memo,
        styled_dom,
        dom_id,
        system_style,
        viewport_size,
        &node_state,
    )
}

/// The greatest length, in px, that sets a decoration line (`text-decoration-thickness`,
/// `text-underline-offset`): no text needs a line thicker or further from its text than this,
/// and a rectangle that big costs every renderer the same as one the size of the window. A length
/// beyond it is read as it, with a diagnostic.
pub const MAX_DECORATION_LENGTH_PX: f32 = 1000.0;

/// A length that sets a decoration line of the box `dom_id`, in px: an `em` and a percentage
/// (of one em) are parts of the font size of THAT box - the box that sets the line, whatever the
/// font size of the text under it (CSS Text Decoration 4) - a zoom scales an absolute length like
/// any other, and the result is capped at [`MAX_DECORATION_LENGTH_PX`] either way.
///
/// `property` names the property in the diagnostic of a length that was capped.
fn decoration_length_px(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
    viewport: PhysicalSize,
    length: PixelValue,
    property: &str,
) -> f32 {
    use azul_css::props::basic::length::SizeMetric;

    let font_size = get_element_font_size_in_viewport(styled_dom, dom_id, node_state, viewport);
    let px = if length.metric == SizeMetric::Percent {
        length.number.get() / 100.0 * font_size
    } else {
        let context = ResolutionContext {
            vertical_writing_mode: false,
            element_font_size: font_size,
            parent_font_size: font_size,
            root_font_size: get_root_font_size(styled_dom, node_state),
            containing_block_size: PhysicalSize::new(0.0, 0.0),
            element_size: None,
            viewport_size: viewport,
        };
        zoomed_length(
            styled_dom,
            dom_id,
            length.metric,
            length.resolve_with_context(&context, PropertyContext::Other),
        )
    };
    capped_length_px(
        px,
        MAX_DECORATION_LENGTH_PX,
        property,
        "the greatest that sets a line of text",
    )
}

/// `px` as a length of `property` that is at most `max` away from zero: a greater one (or one
/// that is not a number) is read as `max` (or 0) and says so once, with `reason` for the limit.
fn capped_length_px(px: f32, max: f32, property: &str, reason: &str) -> f32 {
    use core::hash::{Hash, Hasher};

    if px.is_finite() && px.abs() <= max {
        return px;
    }
    let mut key = std::collections::hash_map::DefaultHasher::new();
    "length capped".hash(&mut key);
    property.hash(&mut key);
    azul_core::diagnostics::emit_once(key.finish(), || {
        alloc::format!(
            "[azul][css] {property}: a length of {px}px is read as {max}px, {reason}"
        )
    });
    if px.is_nan() {
        0.0
    } else {
        px.clamp(-max, max)
    }
}

/// How the lines the box `dom_id` sets are painted: the colour, the thickness and the style it
/// declares (`text-decoration-color`, `-thickness`, `-style`), `currentcolor` of the box, `auto`
/// and `solid` where it declares none. A document that declares none of them anywhere is not
/// asked.
fn decoration_paint_of(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
    viewport: PhysicalSize,
) -> crate::text3::cache::LinePaint {
    use azul_css::{
        compact_cache as flags,
        props::style::text::{
            StyleTextDecorationColor, StyleTextDecorationStyle, StyleTextDecorationThickness,
        },
    };

    use crate::text3::cache::{DecorationColor, LinePaint, DecorationStyle, LineThickness};

    let cache = &styled_dom.css_property_cache.ptr;
    let declared = |flag: u64| {
        cache
            .compact_cache
            .as_ref()
            .is_none_or(|cc| cc.dom_declared(flag))
    };
    let node_data = &styled_dom.node_data.as_container()[dom_id];
    // `currentcolor` of this box: its node, by index (a document of more than four billion
    // nodes paints the line in the colour of the text)
    let current_color = u32::try_from(dom_id.index())
        .map_or(DecorationColor::Text, DecorationColor::CurrentOf);
    let color = if declared(flags::DOM_HAS_TEXT_DECORATION_COLOR) {
        match cache
            .get_text_decoration_color(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
        {
            Some(StyleTextDecorationColor::Color(color)) => DecorationColor::Color(color),
            Some(StyleTextDecorationColor::CurrentColor) | None => current_color,
        }
    } else {
        current_color
    };
    let thickness = if declared(flags::DOM_HAS_TEXT_DECORATION_THICKNESS) {
        match cache
            .get_text_decoration_thickness(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
        {
            Some(StyleTextDecorationThickness::FromFont) => LineThickness::FromFont,
            Some(StyleTextDecorationThickness::Length(length)) => {
                LineThickness::Px(azul_css::props::basic::FloatValue::new(
                    decoration_length_px(
                        styled_dom,
                        dom_id,
                        node_state,
                        viewport,
                        length,
                        "text-decoration-thickness",
                    )
                    .max(0.0),
                ))
            }
            Some(StyleTextDecorationThickness::Auto) | None => LineThickness::Auto,
        }
    } else {
        LineThickness::Auto
    };
    let style = if declared(flags::DOM_HAS_TEXT_DECORATION_STYLE) {
        match cache
            .get_text_decoration_style(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
        {
            Some(StyleTextDecorationStyle::Double) => DecorationStyle::Double,
            Some(StyleTextDecorationStyle::Dotted) => DecorationStyle::Dotted,
            Some(StyleTextDecorationStyle::Dashed) => DecorationStyle::Dashed,
            Some(StyleTextDecorationStyle::Wavy) => DecorationStyle::Wavy,
            Some(StyleTextDecorationStyle::Solid) | None => DecorationStyle::Solid,
        }
    } else {
        DecorationStyle::Solid
    };
    LinePaint {
        color,
        thickness,
        style,
    }
}

/// Where the underline the box `dom_id` sets is: the offset and the position it declares or
/// inherits (`text-underline-offset`, `text-underline-position`), `auto` where there are none.
/// A document that declares neither anywhere is not asked.
fn underline_place_of(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
    viewport: PhysicalSize,
) -> crate::text3::cache::UnderlinePlace {
    use azul_css::{
        compact_cache as flags,
        props::style::text::{StyleTextUnderlineOffset, StyleTextUnderlinePosition as Position},
    };

    use crate::text3::cache::{LineOffset, UnderlineBase, UnderlinePlace, UnderlineSide};

    let cache = &styled_dom.css_property_cache.ptr;
    let declared = |flag: u64| {
        cache
            .compact_cache
            .as_ref()
            .is_none_or(|cc| cc.dom_declared(flag))
    };
    let node_data = &styled_dom.node_data.as_container()[dom_id];
    let offset = if declared(flags::DOM_HAS_TEXT_UNDERLINE_OFFSET) {
        match cache
            .get_text_underline_offset(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
        {
            Some(StyleTextUnderlineOffset::Length(length)) => {
                LineOffset::Px(azul_css::props::basic::FloatValue::new(decoration_length_px(
                    styled_dom,
                    dom_id,
                    node_state,
                    viewport,
                    length,
                    "text-underline-offset",
                )))
            }
            Some(StyleTextUnderlineOffset::Auto) | None => LineOffset::Auto,
        }
    } else {
        LineOffset::Auto
    };
    let (base, side) = if declared(flags::DOM_HAS_TEXT_UNDERLINE_POSITION) {
        match cache
            .get_text_underline_position(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
        {
            Some(Position::FromFont) => (UnderlineBase::FromFont, UnderlineSide::Auto),
            Some(Position::Under) => (UnderlineBase::Under, UnderlineSide::Auto),
            Some(Position::Left) => (UnderlineBase::Auto, UnderlineSide::Left),
            Some(Position::Right) => (UnderlineBase::Auto, UnderlineSide::Right),
            Some(Position::FromFontLeft) => (UnderlineBase::FromFont, UnderlineSide::Left),
            Some(Position::FromFontRight) => (UnderlineBase::FromFont, UnderlineSide::Right),
            Some(Position::UnderLeft) => (UnderlineBase::Under, UnderlineSide::Left),
            Some(Position::UnderRight) => (UnderlineBase::Under, UnderlineSide::Right),
            Some(Position::Auto) | None => (UnderlineBase::Auto, UnderlineSide::Auto),
        }
    } else {
        (UnderlineBase::Auto, UnderlineSide::Auto)
    };
    UnderlinePlace { offset, base, side }
}

/// The text decorations `dom_id` declares itself (`text-decoration` is not
/// inherited; what a run carries from the boxes around it is
/// [`propagated_text_decoration`]), each line with the paint the box declares
/// for it and the underline with the place the box gives it. The compact cache keeps a `has_text_decoration` flag: for the
/// overwhelmingly common undecorated node, no cascade walk.
#[must_use]
pub fn own_text_decoration(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
    viewport: PhysicalSize,
) -> crate::text3::cache::TextDecoration {
    let cache = &styled_dom.css_property_cache.ptr;
    if node_state.is_normal() {
        if let Some(ref cc) = cache.compact_cache {
            if !cc.has_text_decoration(dom_id.index()) {
                return crate::text3::cache::TextDecoration::default();
            }
        }
    }
    let node_data = &styled_dom.node_data.as_container()[dom_id];
    let lines = cache
        .get_text_decoration(node_data, &dom_id, node_state)
        .and_then(|v| v.get_property().copied())
        .map_or_default(crate::text3::cache::TextDecoration::from_css);
    if !lines.has_lines() {
        return lines;
    }
    let lines = lines.painted(decoration_paint_of(styled_dom, dom_id, node_state, viewport));
    let lines = if lines.underline() {
        lines.placed(underline_place_of(styled_dom, dom_id, node_state, viewport))
    } else {
        lines
    };
    // The lines are the box's: what their place and thickness are parts of is ITS font size,
    // whatever the font size of the text they are drawn under.
    lines.sized(get_element_font_size_in_viewport(styled_dom, dom_id, node_state, viewport))
}

/// The decorations the text of the inline formatting context rooted at
/// `ifc_root` carries from the boxes around it (CSS Text Decoration 3 §2.1):
/// the root's own and every ancestor's that reaches it. A decoration is
/// propagated to all in-flow children of the box it is set on - from a block
/// to the blocks in it and down to their lines - but "not ... to any
/// out-of-flow descendants, nor to the contents of atomic inline-level
/// descendants such as inline blocks": the walk up stops at a float, an
/// absolutely or fixed positioned box, and an inline-block, -flex, -grid or
/// -table, each keeping its own. Each line keeps the paint of the box that
/// sets it.
#[must_use]
pub fn propagated_text_decoration(
    styled_dom: &StyledDom,
    ifc_root: NodeId,
    viewport: PhysicalSize,
) -> crate::text3::cache::TextDecoration {
    use azul_css::props::layout::{LayoutDisplay, LayoutFloat, LayoutPosition};

    let hierarchy = styled_dom.node_hierarchy.as_container();
    let styled_nodes = styled_dom.styled_nodes.as_container();
    let mut decoration = crate::text3::cache::TextDecoration::default();
    // Nearly always nothing above is decorated: one flag a level says so,
    // before any box is asked whether it lets a decoration through.
    let mut any = false;
    let mut node = Some(ifc_root);
    while let Some(id) = node {
        if own_text_decoration(styled_dom, id, &styled_nodes[id].styled_node_state, viewport)
            .has_lines()
        {
            any = true;
            break;
        }
        node = hierarchy[id].parent_id();
    }
    if !any {
        return decoration;
    }
    let mut node = Some(ifc_root);
    while let Some(id) = node {
        let state = &styled_nodes[id].styled_node_state;
        // Boxes of blocks stand on the baseline of the line: no raise to tell apart. The runs
        // that carry these lines read the raise of their own box (`TextDecoration::within`).
        decoration = decoration.within(
            Some(0.0),
            &own_text_decoration(styled_dom, id, state, viewport),
            Some(0.0),
        );
        let out_of_flow = matches!(
            crate::solver3::positioning::get_position_type(styled_dom, Some(id)),
            LayoutPosition::Absolute | LayoutPosition::Fixed
        ) || matches!(
            get_float(styled_dom, id, state),
            MultiValue::Exact(LayoutFloat::Left | LayoutFloat::Right)
        );
        let atomic_inline = matches!(
            get_display_property(styled_dom, Some(id)),
            MultiValue::Exact(
                LayoutDisplay::InlineBlock
                    | LayoutDisplay::InlineBlockListItem
                    | LayoutDisplay::InlineFlex
                    | LayoutDisplay::InlineGrid
                    | LayoutDisplay::InlineTable
            )
        );
        if out_of_flow || atomic_inline {
            break;
        }
        node = hierarchy[id].parent_id();
    }
    decoration
}

/// A letter- or word-spacing of `px` resolved pixels as the text layout keeps
/// it: no spacing is `Spacing::default()` - `Px(0)`, as
/// `StyleProperties::default` and the text API have it - whichever way the
/// value was read. The compact cache answers `0.0` for a node at rest, which
/// became `PxF(0.0)`, and the cascade answers nothing for a node that is
/// hovered or holds the focus, which became `Px(0)`: the same node's style was
/// unequal to itself across a hover (another value, another hash), with no
/// rule involved.
fn spacing_of_px(px: f32) -> crate::text3::cache::Spacing {
    if px == 0.0 {
        crate::text3::cache::Spacing::default()
    } else {
        crate::text3::cache::Spacing::PxF(px)
    }
}

/// [`get_style_properties_for_state_with`] without a memo of the font stacks.
///
/// # Panics
///
/// Panics only on an internal indexing invariant (an in-range `get().unwrap()` over the
/// font-family list).
#[must_use]
pub fn get_style_properties_for_state(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    system_style: Option<&std::sync::Arc<azul_css::system::SystemStyle>>,
    viewport_size: PhysicalSize,
    node_state: &StyledNodeState,
) -> StyleProperties {
    get_style_properties_for_state_with(
        None,
        styled_dom,
        dom_id,
        system_style,
        viewport_size,
        node_state,
    )
}

/// [`get_style_properties`] resolved against an EXPLICIT pseudo-state rather
/// than the node's own, keeping the font stacks it builds in `memo`
/// ([`get_style_properties_with`]).
///
/// The engine's `::placeholder` painter is the caller: the prompt is painted
/// GLYPHS, not a node, so no node's state can carry the pseudo-element.
/// Passing the state in lets the prompt's style come out of the SAME cascade
/// every other property uses, instead of a parallel lookup that would drift.
#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker cast
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
/// # Panics
///
/// Panics only on an internal indexing invariant (an in-range `get().unwrap()` over the font-family
/// list).
pub fn get_style_properties_for_state_with(
    memo: Option<&mut FontStackMemo>,
    styled_dom: &StyledDom,
    dom_id: NodeId,
    system_style: Option<&std::sync::Arc<azul_css::system::SystemStyle>>,
    viewport_size: PhysicalSize,
    node_state: &StyledNodeState,
) -> StyleProperties {
    use azul_css::props::basic::{PhysicalSize, PropertyContext, ResolutionContext};

    let node_data = &styled_dom.node_data.as_container()[dom_id];
    let cache = &styled_dom.css_property_cache.ptr;

    // Fast path: use compact cache reverse map (works for inherited values on text nodes).
    // Slow path: only for non-normal pseudo states (:hover, :focus, etc.)
    let font_families = if node_state.is_normal() {
        cache
            .compact_cache
            .as_ref()
            .and_then(|cc| {
                let fh = cc.tier2b_text[dom_id.index()].font_family_hash;
                if fh == 0 {
                    return None;
                }
                cc.font_hash_to_families.get(&fh).cloned()
            })
            .unwrap_or_else(|| {
                StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System("serif".into())])
            })
    } else {
        cache
            .get_font_family(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().cloned())
            .unwrap_or_else(|| {
                StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System("serif".into())])
            })
    };

    // Get parent's font-size for proper em resolution in font-size property.
    // FAST PATH: `get_parent_font_size` goes through `get_element_font_size`
    // which hits the memoised `resolved_font_sizes_px` Vec (O(1) array index).
    // The old code here walked the full CSS cascade for every call — 1485
    // slow walks per cold excel.html layout. Replaced 2026-04-17.
    let parent_font_size = get_parent_font_size(styled_dom, dom_id, node_state);

    let root_font_size = get_root_font_size(styled_dom, node_state);

    // Create resolution context for font-size (em refers to parent)
    let font_size_context = ResolutionContext {
        vertical_writing_mode: false,
        element_font_size: DEFAULT_FONT_SIZE, /* Not used for font-size property */
        parent_font_size,
        root_font_size,
        containing_block_size: PhysicalSize::new(0.0, 0.0),
        element_size: None,
        viewport_size,
    };

    // Get font-size: either from this node's CSS, or inherit from parent
    // font-size is an inheritable property, so if the node doesn't have
    // an explicit font-size, it should inherit from the parent (not default to 16px)
    //
    // In a document with a CSS `zoom` the text takes the ONE zoom-aware
    // resolution the layout's lengths use (`get_element_font_size`): the
    // fast path below mixes the parent's ZOOMED size with unzoomed px.
    //
    // The same for a window under a text scale (the system's text size): the one
    // resolution multiplies the size once, where this fast path would scale the
    // parent's size twice.
    let font_size = if document_has_zoom(styled_dom) || document_has_text_scale(styled_dom) {
        get_element_font_size_in_viewport(styled_dom, dom_id, node_state, viewport_size)
    } else {
        // FAST PATH: compact cache for normal state.
        // Sentinel/inherit/initial → inherit from parent directly (which is
        // what the slow cascade walk would fall back to via `.unwrap_or(parent_font_size)`
        // anyway — avoid the walk entirely).
        let mut fast_font_size: Option<f32> = None;
        let mut compact_said_inherit = false;
        if node_state.is_normal() {
            if let Some(ref cc) = cache.compact_cache {
                let raw = cc.get_font_size_raw(dom_id.index());
                if raw == azul_css::compact_cache::U32_SENTINEL
                    || raw == azul_css::compact_cache::U32_INHERIT
                    || raw == azul_css::compact_cache::U32_INITIAL
                {
                    compact_said_inherit = true;
                } else if let Some(pv) = azul_css::compact_cache::decode_pixel_value_u32(raw) {
                    fast_font_size = Some(
                        pv.resolve_with_context(&font_size_context, PropertyContext::FontSize),
                    );
                }
            }
        }
        fast_font_size.unwrap_or_else(|| {
            if compact_said_inherit {
                parent_font_size
            } else {
                cache
                    .get_font_size(node_data, &dom_id, node_state)
                    .and_then(|v| v.get_property().copied())
                    .map_or(parent_font_size, |v| {
                        v.inner
                            .resolve_with_context(&font_size_context, PropertyContext::FontSize)
                    })
            }
        })
    };

    let color = get_used_text_color(styled_dom, dom_id, node_state);

    // +spec:font-metrics:e480da - line-height: normal/number/length/percentage resolution
    let line_height = get_used_line_height(styled_dom, dom_id, node_state, font_size, viewport_size);

    // Get background color for INLINE elements only
    // CSS background-color is NOT inherited. For block-level elements (th, td, div, etc.),
    // the background is painted separately by paint_element_background() in display_list.rs.
    // Only inline elements (span, em, strong, a, etc.) should have their background color
    // propagated through StyleProperties for the text rendering pipeline.
    //
    // FAST PATH: use the compact-cache-backed display getter. The old code
    // here called `cache.get_display(..)` (the 3-arg convenience method on
    // CssPropertyCache) which routes through `get_property_slow` — 1485 slow
    // walks per cold excel.html layout. Replaced 2026-04-17.
    let display = match get_display_property(styled_dom, Some(dom_id)) {
        MultiValue::Exact(v) => v,
        _ => LayoutDisplay::Inline,
    };
    // For inline and inline-block elements, get background content and border info
    // Block elements have their backgrounds/borders painted by display_list.rs
    let (background_color, background_content, border) =
        if matches!(
            display,
            LayoutDisplay::Inline | LayoutDisplay::InlineBlock | LayoutDisplay::InlineBlockListItem
        ) {
            let bg = get_background_color(styled_dom, dom_id, node_state);
            let bg_color = if bg.a > 0 { Some(bg) } else { None };

            // Get full background contents (including gradients)
            let bg_contents = get_background_contents(styled_dom, dom_id, node_state);

            // Get border info for inline elements
            let border_info = get_border_info(styled_dom, dom_id, node_state);
            let inline_border =
                get_inline_border_info(styled_dom, dom_id, node_state, &border_info, viewport_size);

            (bg_color, bg_contents, inline_border)
        } else {
            // Block-level elements: background/border is painted by display_list.rs
            // via DisplayListGenerator::paint_box_decorations
            (None, Vec::new(), None)
        };

    // What the node asks of its faces: the exact weight (`bolder` / `lighter`
    // resolved), the stretch, the style and the angle of an oblique one, and
    // the explicit variation settings. The font size is added below, where
    // the stack is made (it is not part of the memo's key).
    let request = font_request_of_node(styled_dom, dom_id, node_state);
    let optical_sizing_auto = font_optical_sizing_is_auto(styled_dom, dom_id, node_state);

    // The app's own typeface (`AppConfig::theme_font`), which the stack below puts first in
    // every `system:` text role and which decides the synthesis switches further down.
    let app_font = azul_core::app_theme::app_theme_font();

    // Check if any font family is a FontRef - if so, use FontStack::Ref
    // This allows embedded fonts (like Material Icons) to bypass fontconfig
    let font_stack = {
        let font_ref = (0..font_families.len()).find_map(|i| match font_families.get(i).unwrap() {
            StyleFontFamily::Ref(r) => Some(r.clone()),
            _ => None,
        });

        font_ref.map_or_else(
            || {
                // Get platform for resolving system font types. None on the paged /
                // PDF layout path (system_style is hard-coded None there);
                // build_font_selector_stack then resolves via Platform::current() so
                // the names stay in lock-step with the font-loading pass.
                let platform = system_style.map(|ss| &ss.platform);
                let stack = build_font_selector_stack_memo_themed(
                    memo,
                    &font_families,
                    platform,
                    structural_theme_of(styled_dom),
                    app_font.as_deref(),
                    &request,
                );
                FontStack::Stack(if optical_sizing_auto {
                    at_optical_size(stack, font_size)
                } else {
                    stack
                })
            },
            FontStack::Ref,
        )
    };

    // Get letter-spacing from CSS
    // CSS `zoom` (LAYOUT7): the compact cache's spacings are computed px;
    // a cascaded length scales by the zoom rule.
    let zoom = get_effective_text_zoom(styled_dom, dom_id);
    let letter_spacing = {
        // FAST PATH: compact cache for letter-spacing (i16 resolved px × 10)
        let mut fast_ls = None;
        if node_state.is_normal() {
            if let Some(ref cc) = cache.compact_cache {
                if let Some(px_val) = cc.get_letter_spacing(dom_id.index()) {
                    fast_ls = Some(spacing_of_px(px_val * zoom));
                }
            }
        }
        fast_ls.unwrap_or_else(|| {
            cache
                .get_letter_spacing(node_data, &dom_id, node_state)
                .and_then(|v| v.get_property().copied())
                .map_or_default(|v| {
                    let px_value = v
                        .inner
                        .resolve_with_context(&font_size_context, PropertyContext::FontSize);
                    spacing_of_px(text_zoomed_length(
                        styled_dom,
                        dom_id,
                        v.inner.metric,
                        px_value,
                    ))
                })
        })
    };

    // Get word-spacing from CSS
    let word_spacing = {
        // FAST PATH: compact cache for word-spacing (i16 resolved px × 10)
        let mut fast_ws = None;
        if node_state.is_normal() {
            if let Some(ref cc) = cache.compact_cache {
                if let Some(px_val) = cc.get_word_spacing(dom_id.index()) {
                    fast_ws = Some(spacing_of_px(px_val * zoom));
                }
            }
        }
        fast_ws.unwrap_or_else(|| {
            cache
                .get_word_spacing(node_data, &dom_id, node_state)
                .and_then(|v| v.get_property().copied())
                .map_or_default(|v| {
                    let px_value = v
                        .inner
                        .resolve_with_context(&font_size_context, PropertyContext::FontSize);
                    spacing_of_px(text_zoomed_length(
                        styled_dom,
                        dom_id,
                        v.inner.metric,
                        px_value,
                    ))
                })
        })
    };

    // Get text-decoration from CSS.
    //
    // Fast path: the compact cache keeps a `has_text_decoration` flag. If
    // unset (the overwhelmingly common case — plain body text has no
    // decoration set), skip the 4-pseudo-state × 6-layer cascade walk
    // entirely. Only nodes that actually set text-decoration pay the walk.
    let text_decoration = own_text_decoration(styled_dom, dom_id, node_state, viewport_size);

    // Get tab-size (tab-size) from CSS.
    //
    // tab-size defaults to `I16_SENTINEL` in the compact cache builder
    // (spec default is "8", meaning 8 space widths). The old fallback
    // called `cache.get_tab_size(..)` (slow cascade) for every node whose
    // raw was SENTINEL — virtually every node, because almost nothing sets
    // tab-size. That was 1485 pure-waste slow walks per cold layout.
    //
    // New behaviour: sentinel → 8.0 directly. Only walk the cascade when
    // the compact cache is genuinely unavailable (no `compact_cache`) or
    // the node is in a pseudo-state that bypassed the cache.
    let tab_size = {
        let mut fast_tab = None;
        if node_state.is_normal() {
            if let Some(ref cc) = cache.compact_cache {
                let raw = cc.get_tab_size_raw(dom_id.index());
                if raw < azul_css::compact_cache::I16_SENTINEL_THRESHOLD {
                    fast_tab = Some(f32::from(raw) / 10.0);
                } else if raw != azul_css::compact_cache::I16_AUTO {
                    // Sentinel / Inherit / Initial → spec default is 8.
                    fast_tab = Some(8.0);
                }
                // `auto`: a length (`tab-size: 30px`), which the slot cannot hold: the cascade
                // answers it below.
            }
        }
        fast_tab.unwrap_or_else(|| {
            cache
                .get_tab_size(node_data, &dom_id, node_state)
                .and_then(|v| v.get_property().copied())
                .map_or(DEFAULT_TAB_SIZE, |v| {
                    if v.inner.metric == azul_css::props::basic::length::SizeMetric::Em {
                        // a count of spaces (`tab-size: 4` is kept as `4em`)
                        v.inner.number.get()
                    } else {
                        // a length is the distance between the stops: in units of the tab
                        // size the shaper measures them in (`tab_stop_unit_px`)
                        let length = v
                            .inner
                            .resolve_with_context(&font_size_context, PropertyContext::FontSize);
                        let unit = crate::text3::cache::tab_stop_unit_px(
                            font_size,
                            letter_spacing.resolve_px(font_size),
                            word_spacing.resolve_px(font_size),
                        );
                        if unit > 0.0 {
                            length / unit
                        } else {
                            DEFAULT_TAB_SIZE
                        }
                    }
                })
        })
    };

    // Get text-transform from CSS (uppercase / lowercase / capitalize / full-width).
    // Applied to the run text before shaping (fc.rs::apply_text_transform) so that
    // intrinsic widths reflect the transformed glyphs.
    // (A DOM that declares it nowhere, `DOM_HAS_TEXT_TRANSFORM` clear,
    // skips the cascade walk: there is nothing to find or to inherit.)
    let text_transform = cache
        .compact_cache
        .as_ref()
        .is_none_or(|cc| cc.dom_declared(azul_css::compact_cache::DOM_HAS_TEXT_TRANSFORM))
        .then(|| cache.get_text_transform(node_data, &dom_id, node_state))
        .flatten()
        .and_then(|v| v.get_property().copied())
        .map_or_default(|t| {
            use azul_css::props::style::text::StyleTextTransform as Css;

            use crate::text3::cache::TextTransform as T3;
            match t {
                Css::None => T3::None,
                Css::Uppercase => T3::Uppercase,
                Css::Lowercase => T3::Lowercase,
                Css::Capitalize => T3::Capitalize,
                Css::FullWidth => T3::FullWidth,
            }
        });

    // `font-variant-numeric` (inherited): the OpenType numeric features the
    // shaper turns on (`tnum`, `lnum`, `zero`, ...). Rare: a DOM that
    // declares it nowhere (`DOM_HAS_FONT_VARIANT_NUMERIC` clear) skips the
    // cascade walk.
    let font_variant_numeric = if cache.compact_cache.as_ref().is_some_and(|cc| {
        !cc.dom_declared(azul_css::compact_cache::DOM_HAS_FONT_VARIANT_NUMERIC)
    }) {
        crate::text3::cache::FontVariantNumeric::NORMAL
    } else {
        cache
            .get_font_variant_numeric(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
            .unwrap_or_default()
    };

    // `font-variant-caps` and `font-feature-settings` (both inherited), each
    // read only on a DOM that declares it somewhere, like font-variant-numeric.
    let declared = |flag: u64| {
        cache
            .compact_cache
            .as_ref()
            .is_none_or(|cc| cc.dom_declared(flag))
    };
    let font_variant_caps = if declared(azul_css::compact_cache::DOM_HAS_FONT_VARIANT_CAPS) {
        cache
            .get_font_variant_caps(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
            .unwrap_or_default()
    } else {
        crate::text3::cache::FontVariantCaps::Normal
    };
    let font_features = if declared(azul_css::compact_cache::DOM_HAS_FONT_FEATURE_SETTINGS) {
        cache
            .get_font_feature_settings(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property())
            .map_or_default(|settings| {
                settings
                    .features()
                    .iter()
                    .map(|(tag, value)| format!("{}={value}", String::from_utf8_lossy(tag)))
                    .collect()
            })
    } else {
        Vec::new()
    };

    // `hanging-punctuation` (inherited), read only on a DOM that declares it: the marks the line
    // breaker and the positioning of a line let hang outside it.
    let hanging_punctuation = if declared(azul_css::compact_cache::DOM_HAS_HANGING_PUNCTUATION) {
        cache
            .get_hanging_punctuation(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
            .map_or_else(
                crate::text3::cache::HangingPunctuation::default,
                |h| crate::text3::cache::HangingPunctuation {
                    first: h.first,
                    last: h.last,
                    end: if h.force_end {
                        crate::text3::cache::HangEnd::Force
                    } else if h.allow_end {
                        crate::text3::cache::HangEnd::Allow
                    } else {
                        crate::text3::cache::HangEnd::None
                    },
                },
            )
    } else {
        crate::text3::cache::HangingPunctuation::default()
    };

    // `text-rendering: optimizeSpeed` (inherited), read only on a DOM that declares it: the pair
    // adjustments and the common ligatures are off where `font-kerning` and
    // `font-variant-ligatures` say nothing (as Chrome draws it); every other value leaves the
    // shaper as it is.
    let optimize_speed = declared(azul_css::compact_cache::DOM_HAS_TEXT_RENDERING)
        && cache
            .get_text_rendering(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
            == Some(azul_css::props::basic::font_variation::StyleTextRendering::OptimizeSpeed);

    // `font-kerning` (inherited), read only on a DOM that declares it (`DOM_HAS_FONT_KERNING`):
    // `none` turns the pair adjustments off, `normal` asks for them. It is the FIRST of the
    // features, so a `font-feature-settings: "kern" 1` after it has the last word (the shaper
    // reads `kern` as its kerning switch). The `subs` and `sups` features of
    // `font-variant-position` follow it.
    let kerning_feature = if declared(azul_css::compact_cache::DOM_HAS_FONT_KERNING) {
        use azul_css::props::basic::font_variation::StyleFontKerning;
        let kerning = cache
            .get_font_kerning(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
            .unwrap_or_default();
        match kerning {
            StyleFontKerning::Auto => optimize_speed.then(|| "kern=0".to_string()),
            StyleFontKerning::Normal => Some("kern=1".to_string()),
            StyleFontKerning::None => Some("kern=0".to_string()),
        }
    } else {
        optimize_speed.then(|| "kern=0".to_string())
    };
    let position_feature = if declared(azul_css::compact_cache::DOM_HAS_FONT_VARIANT_POSITION) {
        use azul_css::props::basic::font_variation::StyleFontVariantPosition;
        match cache
            .get_font_variant_position(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
            .unwrap_or_default()
        {
            StyleFontVariantPosition::Normal => None,
            StyleFontVariantPosition::Subscript => Some("subs=1".to_string()),
            StyleFontVariantPosition::Superscript => Some("sups=1".to_string()),
        }
    } else {
        None
    };
    let font_features: Vec<String> = kerning_feature
        .into_iter()
        .chain(position_feature)
        .chain(font_features)
        .collect();

    // `font-variant-ligatures` and `font-variant-east-asian` (both inherited): the OpenType
    // features the shaper takes out of the script's own, or turns on. Rare, like the other
    // `font-variant-*`: a DOM that declares one nowhere skips its cascade walk.
    let font_variant_ligatures = if declared(azul_css::compact_cache::DOM_HAS_FONT_VARIANT_LIGATURES)
    {
        cache
            .get_font_variant_ligatures(node_data, &dom_id, node_state)
            .and_then(|v| v.get_property().copied())
            .unwrap_or_default()
    } else {
        crate::text3::cache::FontVariantLigatures::NORMAL
    };
    let font_variant_ligatures = if optimize_speed && font_variant_ligatures.is_normal() {
        crate::text3::cache::FontVariantLigatures::NONE
    } else {
        font_variant_ligatures
    };
    let font_variant_east_asian =
        if declared(azul_css::compact_cache::DOM_HAS_FONT_VARIANT_EAST_ASIAN) {
            cache
                .get_font_variant_east_asian(node_data, &dom_id, node_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default()
        } else {
            crate::text3::cache::FontVariantEastAsian::NORMAL
        };

    // The four `font-synthesis-*` longhands (inherited): what the engine may fake where a face
    // or a feature is missing. One flag for the four (`DOM_HAS_FONT_SYNTHESIS`): a DOM that
    // writes `none` for none of them keeps everything on without a walk.
    //
    // Text set in the app's own typeface starts with `font-synthesis-weight: none`: the typeface
    // is drawn at the faces it has (a bold request takes the nearest face of the family, and
    // Calmet UI has a regular and an italic only), never as a thickened copy of its regular.
    // A document that writes `font-synthesis-weight: auto` turns the thickening back on.
    let in_app_typeface = is_set_in_app_typeface(&font_stack, app_font.as_deref());
    let font_synthesis = if declared(azul_css::compact_cache::DOM_HAS_FONT_SYNTHESIS) {
        use azul_css::props::basic::font_variation::StyleFontSynthesis;
        let allowed = |value: Option<&CssPropertyValue<StyleFontSynthesis>>| {
            value.and_then(CssPropertyValue::get_property).copied() != Some(StyleFontSynthesis::None)
        };
        let weight = cache
            .get_font_synthesis_weight(node_data, &dom_id, node_state)
            .and_then(CssPropertyValue::get_property)
            .copied();
        crate::text3::cache::FontSynthesis {
            weight: synthesis_weight_allowed(weight, in_app_typeface),
            style: allowed(cache.get_font_synthesis_style(node_data, &dom_id, node_state)),
            small_caps: allowed(cache.get_font_synthesis_small_caps(node_data, &dom_id, node_state)),
            position: allowed(cache.get_font_synthesis_position(node_data, &dom_id, node_state)),
        }
    } else {
        crate::text3::cache::FontSynthesis {
            weight: synthesis_weight_allowed(None, in_app_typeface),
            ..crate::text3::cache::FontSynthesis::default()
        }
    };

    // `writing-mode` and `text-combine-upright` (both inherited) go into the style of the run:
    // the PDF run of a vertical document says its writing mode, and the logical items combine
    // the digits of a run only where its style asks for it. The writing mode is a tier-1 slot
    // (read at once, and part of the style memo's key); `text-combine-upright` is rare, flagged
    // like the other text properties (`DOM_HAS_TEXT_COMBINE_UPRIGHT`), and has an effect in
    // vertical text only (CSS Writing Modes 3, 9.1): in a horizontal line it is ignored.
    let writing_mode = match get_writing_mode(styled_dom, dom_id, node_state) {
        MultiValue::Exact(LayoutWritingMode::VerticalRl) => {
            crate::text3::cache::WritingMode::VerticalRl
        }
        MultiValue::Exact(LayoutWritingMode::VerticalLr) => {
            crate::text3::cache::WritingMode::VerticalLr
        }
        _ => crate::text3::cache::WritingMode::HorizontalTb,
    };
    // +spec:line-breaking:9f150a - text-combine-upright:all composes glyphs horizontally,
    // ignoring letter-spacing and forced line breaks +spec:line-breaking:1b88cd -
    // text-combine-upright:all layout: inline-block with 1em square, ignoring forced line
    // breaks +spec:inline-formatting-context:c8d8d9 - text-combine-upright compression
    // passed to text shaping engine +spec:inline-formatting-context:f4ef7d -
    // text-combine-upright layout rules (1em square composition)
    let text_combine_upright = if writing_mode != crate::text3::cache::WritingMode::HorizontalTb
        && declared(azul_css::compact_cache::DOM_HAS_TEXT_COMBINE_UPRIGHT)
    {
        use azul_css::props::style::text::StyleTextCombineUpright as Css;

        use crate::text3::cache::TextCombineUpright as T3;
        // +spec:display-property:6f174d - text-combine-upright horizontal-in-vertical
        // composition
        get_text_combine_upright(styled_dom, dom_id, node_state).map(|combine| match combine {
            Css::None => T3::None,
            Css::All => T3::All,
            Css::Digits(digits) => T3::Digits(digits),
        })
    } else {
        None
    };

    StyleProperties {
        font_stack,
        font_size_px: font_size,
        color,
        background_color,
        background_content,
        border,
        line_height,
        letter_spacing,
        word_spacing,
        text_decoration,
        tab_size,
        text_transform,
        // Per-run vertical-align so a `<span style="vertical-align:super/sub">` shifts
        // its text clusters (get_item_vertical_align reads this). Without it every text
        // cluster fell back to the IFC root's alignment (baseline), so sub/super/length
        // vertical-align on inline spans had no effect.
        vertical_align: get_vertical_align_for_node(styled_dom, dom_id, viewport_size),
        font_variant_numeric,
        font_variant_caps,
        font_variant_ligatures,
        font_variant_east_asian,
        font_synthesis,
        font_features,
        writing_mode,
        text_combine_upright,
        hanging_punctuation,
        // The inline boxes around the text are the paint's to fill in.
        ..Default::default()
    }
}

#[must_use]
pub fn get_list_style_type(styled_dom: &StyledDom, dom_id: Option<NodeId>) -> StyleListStyleType {
    let Some(id) = dom_id else {
        return StyleListStyleType::default();
    };
    let node_data = &styled_dom.node_data.as_container()[id];
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    styled_dom
        .css_property_cache
        .ptr
        .get_list_style_type(node_data, &id, node_state)
        .and_then(|v| v.get_property().cloned())
        .unwrap_or_default()
}

#[must_use]
pub fn get_list_style_position(
    styled_dom: &StyledDom,
    dom_id: Option<NodeId>,
) -> StyleListStylePosition {
    let Some(id) = dom_id else {
        return StyleListStylePosition::default();
    };
    let node_data = &styled_dom.node_data.as_container()[id];
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    styled_dom
        .css_property_cache
        .ptr
        .get_list_style_position(node_data, &id, node_state)
        .and_then(|v| v.get_property().copied())
        .unwrap_or_default()
}

// New: Taffy Bridge Getters - Box Model Properties with Ua Css Fallback

use azul_css::props::layout::{
    LayoutInsetBottom, LayoutLeft, LayoutMarginBottom, LayoutMarginLeft, LayoutMarginRight,
    LayoutMarginTop, LayoutMaxHeight, LayoutMaxWidth, LayoutMinHeight, LayoutMinWidth,
    LayoutPaddingBottom, LayoutPaddingLeft, LayoutPaddingRight, LayoutPaddingTop, LayoutRight,
    LayoutTop,
};

/// Get inset (position) properties - returns MultiValue<PixelValue>
get_css_property_pixel!(
    get_css_left,
    get_left,
    CssPropertyType::Left,
    compact_i16 = get_left
);
get_css_property_pixel!(
    get_css_right,
    get_right,
    CssPropertyType::Right,
    compact_i16 = get_right
);
get_css_property_pixel!(
    get_css_top,
    get_top,
    CssPropertyType::Top,
    compact_i16 = get_top
);
get_css_property_pixel!(
    get_css_bottom,
    get_bottom,
    CssPropertyType::Bottom,
    compact_i16 = get_bottom
);

/// Get margin properties - returns MultiValue<PixelValue>
get_css_property_pixel!(
    get_css_margin_left,
    get_margin_left,
    CssPropertyType::MarginLeft,
    compact_i16 = get_margin_left_raw
);
get_css_property_pixel!(
    get_css_margin_right,
    get_margin_right,
    CssPropertyType::MarginRight,
    compact_i16 = get_margin_right_raw
);
get_css_property_pixel!(
    get_css_margin_top,
    get_margin_top,
    CssPropertyType::MarginTop,
    compact_i16 = get_margin_top_raw
);
get_css_property_pixel!(
    get_css_margin_bottom,
    get_margin_bottom,
    CssPropertyType::MarginBottom,
    compact_i16 = get_margin_bottom_raw
);

/// Get padding properties - returns MultiValue<PixelValue>
get_css_property_pixel!(
    get_css_padding_left,
    get_padding_left,
    CssPropertyType::PaddingLeft,
    compact_i16 = get_padding_left_raw
);
get_css_property_pixel!(
    get_css_padding_right,
    get_padding_right,
    CssPropertyType::PaddingRight,
    compact_i16 = get_padding_right_raw
);
get_css_property_pixel!(
    get_css_padding_top,
    get_padding_top,
    CssPropertyType::PaddingTop,
    compact_i16 = get_padding_top_raw
);
get_css_property_pixel!(
    get_css_padding_bottom,
    get_padding_bottom,
    CssPropertyType::PaddingBottom,
    compact_i16 = get_padding_bottom_raw
);

/// Get min/max size properties
get_css_property!(
    get_css_min_width,
    get_min_width,
    LayoutMinWidth,
    CssPropertyType::MinWidth,
    compact_u32_struct = get_min_width_raw
);

get_css_property!(
    get_css_min_height,
    get_min_height,
    LayoutMinHeight,
    CssPropertyType::MinHeight,
    compact_u32_struct = get_min_height_raw
);

get_css_property!(
    get_css_max_width,
    get_max_width,
    LayoutMaxWidth,
    CssPropertyType::MaxWidth,
    compact_u32_struct = get_max_width_raw
);

get_css_property!(
    get_css_max_height,
    get_max_height,
    LayoutMaxHeight,
    CssPropertyType::MaxHeight,
    compact_u32_struct = get_max_height_raw
);

/// Get border width properties (no UA CSS fallback needed, defaults to 0)
get_css_property_pixel!(
    get_css_border_left_width,
    get_border_left_width,
    CssPropertyType::BorderLeftWidth,
    compact_i16 = get_border_left_width_raw
);
get_css_property_pixel!(
    get_css_border_right_width,
    get_border_right_width,
    CssPropertyType::BorderRightWidth,
    compact_i16 = get_border_right_width_raw
);
get_css_property_pixel!(
    get_css_border_top_width,
    get_border_top_width,
    CssPropertyType::BorderTopWidth,
    compact_i16 = get_border_top_width_raw
);
get_css_property_pixel!(
    get_css_border_bottom_width,
    get_border_bottom_width,
    CssPropertyType::BorderBottomWidth,
    compact_i16 = get_border_bottom_width_raw
);

// Fragmentation (page breaking) properties

/// Get break-before property for paged media
#[must_use]
pub fn get_break_before(styled_dom: &StyledDom, dom_id: Option<NodeId>) -> PageBreak {
    let Some(id) = dom_id else {
        return PageBreak::Auto;
    };
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    // UA fallback: node types with intrinsic break behavior (the canonical
    // `<pagebreak/>` element carries UA `break-before: page`). The author
    // bitset below knows nothing about UA properties, so this must be the
    // miss path on BOTH branches, not `Auto`.
    let ua_fallback = |styled_dom: &StyledDom| -> PageBreak {
        let node_data = &styled_dom.node_data.as_container()[id];
        azul_core::ua_css::get_ua_property(node_data.get_node_type(), CssPropertyType::BreakBefore)
            .and_then(|p| {
                if let CssProperty::BreakBefore(v) = p {
                    v.get_property().copied()
                } else {
                    None
                }
            })
            .unwrap_or(PageBreak::Auto)
    };
    // Negative fast path: break-* is almost never declared by authors.
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            if !cc.has_break(id.index()) {
                return ua_fallback(styled_dom);
            }
        }
    }
    let node_data = &styled_dom.node_data.as_container()[id];
    styled_dom
        .css_property_cache
        .ptr
        .get_break_before(node_data, &id, node_state)
        .and_then(|v| v.get_property().copied())
        .unwrap_or_else(|| ua_fallback(styled_dom))
}

/// Get break-after property for paged media
#[must_use]
pub fn get_break_after(styled_dom: &StyledDom, dom_id: Option<NodeId>) -> PageBreak {
    let Some(id) = dom_id else {
        return PageBreak::Auto;
    };
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            if !cc.has_break(id.index()) {
                return PageBreak::Auto;
            }
        }
    }
    let node_data = &styled_dom.node_data.as_container()[id];
    styled_dom
        .css_property_cache
        .ptr
        .get_break_after(node_data, &id, node_state)
        .and_then(|v| v.get_property().copied())
        .unwrap_or(PageBreak::Auto)
}

/// Check if a `PageBreak` value forces a page break (always, page, left, right, etc.)
#[must_use]
pub const fn is_forced_page_break(page_break: PageBreak) -> bool {
    matches!(
        page_break,
        PageBreak::Always
            | PageBreak::Page
            | PageBreak::Left
            | PageBreak::Right
            | PageBreak::Recto
            | PageBreak::Verso
            | PageBreak::All
    )
}

/// Get break-inside property for paged media
#[must_use]
pub fn get_break_inside(styled_dom: &StyledDom, dom_id: Option<NodeId>) -> BreakInside {
    let Some(id) = dom_id else {
        return BreakInside::Auto;
    };
    let node_data = &styled_dom.node_data.as_container()[id];
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    styled_dom
        .css_property_cache
        .ptr
        .get_break_inside(node_data, &id, node_state)
        .and_then(|v| v.get_property().copied())
        .unwrap_or(BreakInside::Auto)
}

/// Get orphans property (minimum lines at bottom of page)
#[must_use]
pub fn get_orphans(styled_dom: &StyledDom, dom_id: Option<NodeId>) -> u32 {
    let Some(id) = dom_id else {
        return 2; // Default value
    };
    let node_data = &styled_dom.node_data.as_container()[id];
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    styled_dom
        .css_property_cache
        .ptr
        .get_orphans(node_data, &id, node_state)
        .and_then(|v| v.get_property().copied())
        .map_or(2, |o| o.inner)
}

/// Get widows property (minimum lines at top of page)
#[must_use]
pub fn get_widows(styled_dom: &StyledDom, dom_id: Option<NodeId>) -> u32 {
    let Some(id) = dom_id else {
        return 2; // Default value
    };
    let node_data = &styled_dom.node_data.as_container()[id];
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    styled_dom
        .css_property_cache
        .ptr
        .get_widows(node_data, &id, node_state)
        .and_then(|v| v.get_property().copied())
        .map_or(2, |w| w.inner)
}

/// Get box-decoration-break property
#[must_use]
pub fn get_box_decoration_break(
    styled_dom: &StyledDom,
    dom_id: Option<NodeId>,
) -> BoxDecorationBreak {
    let Some(id) = dom_id else {
        return BoxDecorationBreak::Slice;
    };
    let node_data = &styled_dom.node_data.as_container()[id];
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    styled_dom
        .css_property_cache
        .ptr
        .get_box_decoration_break(node_data, &id, node_state)
        .and_then(|v| v.get_property().copied())
        .unwrap_or(BoxDecorationBreak::Slice)
}

// Helper functions for break properties

/// Check if a `PageBreak` value is avoid
#[must_use]
pub const fn is_avoid_page_break(page_break: &PageBreak) -> bool {
    matches!(page_break, PageBreak::Avoid | PageBreak::AvoidPage)
}

/// Check if a `BreakInside` value prevents breaks
#[must_use]
pub const fn is_avoid_break_inside(break_inside: &BreakInside) -> bool {
    matches!(
        break_inside,
        BreakInside::Avoid | BreakInside::AvoidPage | BreakInside::AvoidColumn
    )
}

// Font Chain Resolution - Pre-Layout Font Loading

use std::collections::HashMap;

use rust_fontconfig::{
    config::is_generic_family, FcFontCache, FcWeight, FontFallbackChain, PatternMatch,
    UnicodeRange, DEFAULT_UNICODE_FALLBACK_SCRIPTS,
};

use crate::text3::cache::{
    FontChainKey, FontChainKeyOrRef, FontRequest, FontSelector, FontStack, FontStyle,
};

/// The request of the weight bucket `fc_weight` and the style `fc_style`: what
/// the tests ask of a stack.
#[cfg(test)]
fn request_of_bucket(fc_weight: FcWeight, fc_style: FontStyle) -> FontRequest {
    FontRequest::default()
        .with_weight_bucket(fc_weight)
        .with_style(fc_style)
}

/// The themed memo outside every theme (the tests' spelling).
#[cfg(test)]
fn build_font_selector_stack_memo(
    memo: &mut FontStackMemo,
    font_families: &StyleFontFamilyVec,
    platform: Option<&azul_css::system::Platform>,
    fc_weight: FcWeight,
    fc_style: FontStyle,
) -> Vec<FontSelector> {
    build_font_selector_stack_memo_themed(
        Some(memo),
        font_families,
        platform,
        None,
        None,
        &request_of_bucket(fc_weight, fc_style),
    )
}

/// The font-selector stacks a layout pass built, by what the builder reads
/// ([`build_font_selector_stack_memo_themed`]). A slot of the pass's
/// [`StyleCache`], so that it lives and dies with the pass: it was a
/// thread-local once, shared by every window that laid out on the thread.
#[derive(Debug, Default)]
pub struct FontStackMemo {
    by_key: HashMap<u64, (FontStackMemoInputs, Vec<FontSelector>)>,
}

/// Memoised [`build_font_selector_stack_themed`], for a document cascaded
/// under the structural app theme `theme` ([`structural_theme_of`]), which
/// decides the hand of the `system:` text roles.
///
/// Building the stack is PURE — the same (families, platform, theme,
/// request) always yields the same selectors — but it was being
/// rebuilt for every text node during intrinsic sizing and again during
/// inline layout. On a document whose body sets one `font-family` that
/// every block inherits, that is the identical eight-selector stack
/// constructed 82 times per pagination, each build allocating a `String`
/// per selector plus a lowercase copy and a fontconfig alias lookup per
/// generic. It measured 18% of a warm release-mode pagination (`bfss_*`
/// spans) and was the single largest source of short-lived allocations in
/// the layout pass.
///
/// The memo is the layout pass's own (`memo`, [`FontStackMemo`]: a pass is
/// single-threaded, so no lock) and keyed on everything the builder reads, so
/// a document that changes family, weight, style, platform or app theme gets
/// a fresh build — see the `memo_is_keyed_on_*` tests. Without a memo the
/// stack is built on every call.
#[allow(clippy::implicit_hasher)]
fn build_font_selector_stack_memo_themed(
    memo: Option<&mut FontStackMemo>,
    font_families: &StyleFontFamilyVec,
    platform: Option<&azul_css::system::Platform>,
    theme: Option<&str>,
    app_font: Option<&str>,
    request: &FontRequest,
) -> Vec<FontSelector> {
    use core::hash::{Hash, Hasher};

    // Bounded so a pathological document (thousands of distinct
    // family/weight combinations) cannot grow the memo without limit; the
    // realistic working set is single digits.
    const MAX_ENTRIES: usize = 256;

    let Some(memo) = memo else {
        return build_font_selector_stack_themed(font_families, platform, theme, app_font, request);
    };

    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for i in 0..font_families.len() {
            font_families.get(i).unwrap().hash(&mut h);
        }
        // `Platform` is a repr(C) FFI enum without `Hash`; hash its
        // discriminant plus the one payload the builder can read (the
        // Linux desktop-environment name).
        match platform {
            None => 0u8.hash(&mut h),
            Some(p) => {
                1u8.hash(&mut h);
                core::mem::discriminant(p).hash(&mut h);
                if let azul_css::system::Platform::Linux(de) = p {
                    core::mem::discriminant(de).hash(&mut h);
                    if let azul_css::system::DesktopEnvironment::Other(name) = de {
                        name.as_str().hash(&mut h);
                    }
                }
            }
        }
        request.hash(&mut h);
        // The theme decides what the `system:` text roles expand to, and the
        // app's own typeface (`AppConfig::theme_font`) comes before its hand.
        theme.hash(&mut h);
        app_font.hash(&mut h);
        h.finish()
    };

    // An entry answers only for the inputs it was built from: the key is a
    // 64-bit hash of them, and two inputs with one hash would otherwise be
    // served each other's stack (another family's fonts, silently).
    if let Some(hit) = memo
        .by_key
        .get(&key)
        .and_then(|entry| {
            font_stack_memo_answer(entry, font_families, platform, theme, app_font, request)
        })
    {
        drop(crate::probe::Probe::span("font_stack_memo_hit"));
        return hit;
    }

    let _p = crate::probe::Probe::span("font_stack_build");
    let inputs = font_stack_memo_inputs(font_families, platform, theme, app_font, request);
    let built = build_font_selector_stack_themed(font_families, platform, theme, app_font, request);
    if memo.by_key.len() >= MAX_ENTRIES {
        memo.by_key.clear();
    }
    memo.by_key.insert(key, (inputs, built.clone()));
    built
}

/// What a memoised font-selector stack was built from - everything the memo's
/// key hashes (`build_font_selector_stack_memo_themed`) - kept beside the
/// stack and compared when the key hits.
type FontStackMemoInputs = (
    Vec<StyleFontFamily>,
    Option<azul_css::system::Platform>,
    Option<String>,
    Option<String>,
    FontRequest,
);

/// The inputs of one stack, as the memo keeps them.
fn font_stack_memo_inputs(
    font_families: &StyleFontFamilyVec,
    platform: Option<&azul_css::system::Platform>,
    theme: Option<&str>,
    app_font: Option<&str>,
    request: &FontRequest,
) -> FontStackMemoInputs {
    (
        font_families.as_slice().to_vec(),
        platform.cloned(),
        theme.map(str::to_owned),
        app_font.map(str::to_owned),
        request.clone(),
    )
}

/// The stack of the memo entry `entry`, if the entry was built from exactly
/// these inputs (`None`: its key is another input's hash too).
fn font_stack_memo_answer(
    entry: &(FontStackMemoInputs, Vec<FontSelector>),
    font_families: &StyleFontFamilyVec,
    platform: Option<&azul_css::system::Platform>,
    theme: Option<&str>,
    app_font: Option<&str>,
    request: &FontRequest,
) -> Option<Vec<FontSelector>> {
    let (inputs, stack) = entry;
    (inputs.0.as_slice() == font_families.as_slice()
        && inputs.1.as_ref() == platform
        && inputs.2.as_deref() == theme
        && inputs.3.as_deref() == app_font
        && inputs.4 == *request)
        .then(|| stack.clone())
}

/// `stack` with every selector at the optical size of text of `font_size_px`
/// ([`crate::text3::cache::optical_size_for`]): its chain then draws a variable
/// face with an `opsz` axis at that size, as Chrome and CoreText do
/// (`font-optical-sizing: auto`). The one place a STACK gets its optical size
/// (the request of a node gets it from [`font_request_of_node_at_size`]): the
/// style of a run ([`get_style_properties`]) and the text painters that draw
/// into images both go through it.
pub(crate) fn at_optical_size(
    mut stack: Vec<FontSelector>,
    font_size_px: f32,
) -> Vec<FontSelector> {
    let optical_size = crate::text3::cache::optical_size_for(font_size_px);
    for selector in &mut stack {
        selector.request.optical_size = optical_size;
    }
    stack
}

/// The font selector stack of the CSS `font-family` list `families` for
/// regular text of `font_size_px` in the document `styled_dom`: the stack
/// [`get_style_properties`] builds for a node of that family (the document's
/// theme, the generic families appended, the optical size of the size), so a
/// run set in it asks the font manager for the chain the same family has in
/// the document's own text.
pub(crate) fn font_stack_for_families(
    memo: Option<&mut FontStackMemo>,
    styled_dom: &StyledDom,
    families: &StyleFontFamilyVec,
    font_size_px: f32,
) -> Vec<FontSelector> {
    let app_font = azul_core::app_theme::app_theme_font();
    at_optical_size(
        build_font_selector_stack_memo_themed(
            memo,
            families,
            None,
            structural_theme_of(styled_dom),
            app_font.as_deref(),
            &FontRequest::default(),
        ),
        font_size_px,
    )
}

/// Whether `family` is an Apple name of the system UI font on `platform`:
/// `-apple-system` (Safari's) and `BlinkMacSystemFont` (Chrome's), the heads
/// of the "system font stack" in mail and web CSS. On macOS / iOS both are
/// `system-ui` (Chrome 154 measures `BlinkMacSystemFont` as `system-ui` and no
/// longer knows `-apple-system`; Safari draws it as the system font, and azul
/// follows Safari there - SYSUI8). Elsewhere they are ordinary family names
/// no system has, as in Chrome.
const fn is_apple_system_ui_alias(family: &str, platform: &azul_css::system::Platform) -> bool {
    matches!(
        platform,
        azul_css::system::Platform::MacOs | azul_css::system::Platform::Ios
    ) && (family.eq_ignore_ascii_case("-apple-system")
        || family.eq_ignore_ascii_case("BlinkMacSystemFont"))
}

/// The themed builder outside every theme (the tests' spelling).
#[cfg(test)]
fn build_font_selector_stack(
    font_families: &StyleFontFamilyVec,
    platform: Option<&azul_css::system::Platform>,
    fc_weight: FcWeight,
    fc_style: FontStyle,
) -> Vec<FontSelector> {
    build_font_selector_stack_themed(
        font_families,
        platform,
        None,
        None,
        &request_of_bucket(fc_weight, fc_style),
    )
}

/// The structural app theme `styled_dom` was cascaded under (`flora` for
/// `flora:green`, the first compiled-in theme of its context's chain), which
/// decides the hand the `system:` text roles are set in
/// ([`crate::text3::ui_fonts::theme_font_families`]). `None` for a DOM
/// cascaded without a context.
fn structural_theme_of(styled_dom: &StyledDom) -> Option<&str> {
    styled_dom
        .css_property_cache
        .ptr
        .dynamic_context
        .as_deref()
        .and_then(|ctx| azul_css::dynamic_selector::structural_app_theme(ctx.theme_chain.as_slice()))
}

/// The family names of the app's own typeface (`AppConfig::theme_font`, a CSS
/// `font-family` list such as `"Calmet UI", "EB Garamond", serif`), in order:
/// split at the commas, each name trimmed of spaces and double quotes, a name
/// listed twice kept once. Empty where the app names no typeface.
fn app_font_names(app_font: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in app_font.unwrap_or("").split(',') {
        let name = name.trim().trim_matches('"').trim();
        if !name.is_empty() && !names.iter().any(|seen| seen == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// Whether `font_stack` sets its text in the app's own typeface (`app_font`, the
/// `AppConfig::theme_font` list): the first family of the stack is the first name of
/// the list. A direct font reference (an embedded icon font) is never the app's typeface.
fn is_set_in_app_typeface(font_stack: &FontStack, app_font: Option<&str>) -> bool {
    let FontStack::Stack(selectors) = font_stack else {
        return false;
    };
    let first_name = app_font
        .unwrap_or("")
        .split(',')
        .map(|name| name.trim().trim_matches('"').trim())
        .find(|name| !name.is_empty());
    match (selectors.first(), first_name) {
        (Some(selector), Some(name)) => selector.family.eq_ignore_ascii_case(name),
        _ => false,
    }
}

/// Whether a face without a bold cut may be drawn thickened for a text: `declared` is its
/// `font-synthesis-weight` (`None`: the document says nothing), `in_app_typeface` whether it is
/// set in the app's own typeface ([`is_set_in_app_typeface`]). What the document writes wins; where
/// it says nothing, the initial value is `auto` - except for the app's typeface, which is drawn at
/// the faces it has (a bold request takes the nearest face of the family) and never thickened.
const fn synthesis_weight_allowed(
    declared: Option<azul_css::props::basic::font_variation::StyleFontSynthesis>,
    in_app_typeface: bool,
) -> bool {
    use azul_css::props::basic::font_variation::StyleFontSynthesis;
    match declared {
        Some(StyleFontSynthesis::Auto) => true,
        Some(StyleFontSynthesis::None) => false,
        None => !in_app_typeface,
    }
}

/// Build a fontconfig `FontSelector` stack from a list of CSS font families,
/// for a document cascaded under the structural app theme `theme`
/// ([`structural_theme_of`]).
///
/// Shared by `get_style_properties` and `collect_font_stacks_from_styled_dom`,
/// both with the DOM's theme, so the stack a run shapes with is a stack the
/// loader resolved. `Ref` families are skipped (callers handle embedded fonts
/// via `FontStack::Ref`), `SystemType` families expand to the platform's
/// fallback chain - or, for a text role the theme has a hand of its own for
/// (flora: EB Garamond, [`crate::text3::ui_fonts::theme_font_families`]), to
/// that hand at the role's weight; a generic the theme sets in its own hand
/// (flora's `serif`, [`crate::text3::ui_fonts::theme_generic_families`])
/// expands the same way - and the generic
/// `sans-serif`/`serif`/`monospace` fallbacks are appended if not already present.
///
/// Generic families are pushed AS generics. rust-fontconfig expands them
/// through its `FcFallbackConfig` - the platform's `fonts.conf`
/// `<alias><prefer>` lists merged over the per-OS tables, see
/// `FcFontRegistry::new` - so azul does no alias expansion of its own: ONE
/// model decides what `sans-serif` means, and an alias family the system
/// does not have costs a map lookup, not a resolver query.
///
/// When `platform` is `None` (e.g. the paged / PDF layout path that hard-codes
/// `system_style = None`), system fonts resolve via `Platform::current()` so the
/// names stay in lock-step with the font-loading pass (which always uses
/// `Platform::current()`); diverging to a bare "sans-serif" would not match the
/// names the loader registered → zero glyphs → text collapses to 0 width.
/// The generic families a font stack ends in, each one the stack does not
/// name itself: a text whose families are all missing is set in the
/// platform's sans-serif, as CSS sets it in the user agent's default font.
/// The DOM's stacks end so, and so do the stacks of the text painters that
/// draw into images.
pub(crate) const FALLBACK_GENERIC_FAMILIES: [&str; 3] = ["sans-serif", "serif", "monospace"];

// The `platform` binding uses a pre-declared `let current;` so the else branch can
// extend the lifetime of a freshly-computed Platform and hand back a reference to it;
// map_or_else cannot express this (the closure would return a dangling local ref).
#[allow(clippy::option_if_let_else)]
fn build_font_selector_stack_themed(
    font_families: &StyleFontFamilyVec,
    platform: Option<&azul_css::system::Platform>,
    theme: Option<&str>,
    app_font: Option<&str>,
    request: &FontRequest,
) -> Vec<FontSelector> {
    let mut stack = Vec::with_capacity(font_families.len() + 3);
    let current;
    let platform = if let Some(p) = platform {
        p
    } else {
        current = azul_css::system::Platform::current();
        &current
    };
    let system_ui = rust_fontconfig::GenericFamily::SystemUi.as_css();

    for i in 0..font_families.len() {
        let family = font_families.get(i).unwrap();
        if matches!(family, StyleFontFamily::Ref(_)) {
            continue;
        }
        // Both spellings of a system font expand to the platform fallback
        // chain: the typed `SystemType(..)` variant AND the magic-string
        // form `System("system:ui")` used by the widget style tables — no
        // fontconfig database knows a family literally called "system:ui".
        let system_type = match family {
            StyleFontFamily::SystemType(s) => Some(*s),
            StyleFontFamily::System(name) => {
                azul_css::system::SystemFontType::from_css_str(name.as_str())
            }
            _ => None,
        };
        if let Some(system_type) = system_type {
            // A bold role forces the weight 700, an italic one the italic style;
            // every other coordinate is the node's.
            let mut system_request = request.clone();
            if system_type.is_bold() {
                system_request = system_request.with_weight_bucket(FcWeight::Bold);
            }
            if system_type.is_italic() {
                system_request = system_request.with_style(FontStyle::Italic);
            }
            if let Some(hand) = crate::text3::ui_fonts::theme_font_families(theme, system_type) {
                // The app's own typeface (`AppConfig::theme_font`) comes first, then the
                // theme's own hand for this role (flora: Garamond); a name in both is
                // pushed once.
                let app_names = app_font_names(app_font);
                for name in &app_names {
                    stack.push(FontSelector {
                        family: name.clone(),
                        request: system_request.clone(),
                        unicode_ranges: Vec::new(),
                    });
                }
                for font_name in hand {
                    if app_names.iter().any(|name| name == font_name) {
                        continue;
                    }
                    stack.push(FontSelector {
                        family: (*font_name).to_string(),
                        request: system_request.clone(),
                        unicode_ranges: Vec::new(),
                    });
                }
            } else if matches!(
                system_type,
                azul_css::system::SystemFontType::Ui | azul_css::system::SystemFontType::UiBold
            ) {
                // The OS UI font is ONE generic, `system-ui`: the font cache
                // resolves it to the platform's UI font list
                // (`font::loading::browser_generic_families`; the desktop's
                // own font setting first on Linux), so the widgets' role and
                // a document's `system-ui` draw the same face (SYSUI8).
                stack.push(FontSelector {
                    family: system_ui.to_string(),
                    request: system_request,
                    unicode_ranges: Vec::new(),
                });
            } else {
                for font_name in system_type.get_fallback_chain(platform) {
                    stack.push(FontSelector {
                        family: font_name.to_string(),
                        request: system_request.clone(),
                        unicode_ranges: Vec::new(),
                    });
                }
            }
        } else {
            // as_query_string, NOT as_string: FontManager queries fontconfig with the
            // RAW name. as_string() CSS-quotes whitespace names ("Times New Roman" ->
            // "\"Times New Roman\""), which corrupts the query for every multi-word font.
            let name = family.as_query_string();
            let name = if is_apple_system_ui_alias(&name, platform) {
                system_ui.to_string()
            } else {
                name
            };
            if let Some(hand) = crate::text3::ui_fonts::theme_generic_families(theme, &name) {
                // A generic the theme has its own hand for (flora's serif).
                for font_name in hand {
                    stack.push(FontSelector {
                        family: (*font_name).to_string(),
                        request: request.clone(),
                        unicode_ranges: Vec::new(),
                    });
                }
                continue;
            }
            stack.push(FontSelector {
                family: name,
                request: request.clone(),
                unicode_ranges: Vec::new(),
            });
        }
    }

    for fallback in &FALLBACK_GENERIC_FAMILIES {
        if !stack
            .iter()
            .any(|f| f.family.eq_ignore_ascii_case(fallback))
        {
            stack.push(FontSelector {
                family: (*fallback).to_string(),
                request: FontRequest::default(),
                unicode_ranges: Vec::new(),
            });
        }
    }

    stack
}

/// Result of collecting font stacks from a `StyledDom`
/// Contains all unique font stacks and the mapping from `StyleFontFamiliesHash` to `FontChainKey`
#[derive(Debug, Clone)]
pub struct CollectedFontStacks {
    /// All unique font stacks found in the document (system/file fonts via fontconfig)
    pub font_stacks: Vec<Vec<FontSelector>>,
    /// Map from the font stack hash to the index in `font_stacks`
    pub hash_to_index: HashMap<u64, usize>,
    /// Direct `FontRefs` that bypass fontconfig (e.g., embedded icon fonts)
    /// These are keyed by their pointer address for uniqueness
    pub font_refs: HashMap<usize, azul_css::props::basic::font::FontRef>,
}

/// Resolved font chains ready for use in layout
/// This is the result of resolving font stacks against `FcFontCache`
#[derive(Debug, Clone, Default)]
pub struct ResolvedFontChains {
    /// Map from `FontChainKeyOrRef` to the resolved `FontFallbackChain`
    /// For `FontChainKeyOrRef::Ref` variants, the `FontFallbackChain` contains
    /// a single-font chain that covers the entire Unicode range.
    pub chains: HashMap<FontChainKeyOrRef, FontFallbackChain>,
    /// CSS families that were REQUESTED but could not be matched to any
    /// font (not on disk, not registered in memory).
    ///
    /// This used to be swallowed: the resolver moved on to the next family
    /// and, if the whole stack failed, `ensure_chains_nonempty` quietly
    /// attached an arbitrary system font. Every unmatched family therefore
    /// collapsed onto the SAME `FontId`, text rendered in a font nobody
    /// asked for, and no test could tell. A failed family match is now a
    /// first-class output: it is recorded here and logged once
    /// (see `report_unresolved_families`).
    pub unresolved_families: std::collections::BTreeSet<String>,
    /// Where an unresolved family was asked, as the stack's own text
    /// (`'Missing', serif`): the first stack in which NO family before it
    /// matched, so the family is the one the author expected to see. The
    /// warning names this stack. A family with no entry here and none in
    /// `spare_families` is reported without one.
    pub unresolved_stacks: std::collections::BTreeMap<String, String>,
    /// Unresolved families that were only ever a LATER alternative of a stack
    /// whose earlier family matched (`'EB Garamond', Georgia, 'Times New
    /// Roman', serif` on a phone that has neither Georgia nor Times New
    /// Roman). The text is drawn in the family that matched; the missing one
    /// would only draw the characters it lacks. Not reported.
    pub spare_families: std::collections::BTreeSet<String>,
    /// Chains that matched NOTHING at all and only render because
    /// `ensure_chains_nonempty` attached a last-resort font. These are
    /// rendering in a font the stylesheet never asked for.
    pub last_resort_chains: usize,
}

impl ResolvedFontChains {
    /// Get a font chain by its key
    #[must_use]
    pub fn get(&self, key: &FontChainKeyOrRef) -> Option<&FontFallbackChain> {
        self.chains.get(key)
    }

    /// Get a font chain by `FontChainKey` (for system fonts)
    #[must_use]
    pub fn get_by_chain_key(&self, key: &FontChainKey) -> Option<&FontFallbackChain> {
        self.chains.get(&FontChainKeyOrRef::Chain(key.clone()))
    }

    /// Get a font chain for a font stack (via fontconfig)
    #[must_use]
    pub fn get_for_font_stack(&self, font_stack: &[FontSelector]) -> Option<&FontFallbackChain> {
        let key = FontChainKeyOrRef::Chain(FontChainKey::from_selectors(font_stack));
        self.chains.get(&key)
    }

    /// Get a font chain for a `FontRef` pointer
    #[must_use]
    pub fn get_for_font_ref(&self, ptr: usize) -> Option<&FontFallbackChain> {
        self.chains.get(&FontChainKeyOrRef::Ref(ptr))
    }

    /// Consume self and return the inner `HashMap` with `FontChainKeyOrRef` keys
    ///
    /// This is useful when you need access to both Chain and Ref variants.
    #[must_use]
    pub fn into_inner(self) -> HashMap<FontChainKeyOrRef, FontFallbackChain> {
        self.chains
    }

    /// Consume self and return only the fontconfig-resolved chains
    ///
    /// This filters out `FontRef` entries and returns only the chains
    /// resolved via fontconfig. This is what `FontManager` expects.
    #[must_use]
    pub fn into_fontconfig_chains(self) -> HashMap<FontChainKey, FontFallbackChain> {
        // (2026-06-10: reverted to HashMap end-to-end — the empty-hashbrown RawIter hang behind
        // the 2026-06-05 BTreeMap migration was the un-mirrored EMPTY_GROUP static, fixed
        // transpiler-side in symbol_table.rs::compute_hashbrown_empty_group_ranges.)
        let mut out: HashMap<FontChainKey, FontFallbackChain> = HashMap::new();
        if self.chains.is_empty() {
            return out;
        }
        for (key, chain) in self.chains {
            if let FontChainKeyOrRef::Chain(chain_key) = key {
                out.insert(chain_key, chain);
            }
        }
        out
    }

    /// Get the number of resolved chains
    #[must_use]
    pub fn len(&self) -> usize {
        self.chains.len()
    }

    /// Check if there are no resolved chains
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.chains.is_empty()
    }

    /// Get the number of direct `FontRefs`
    #[must_use]
    pub fn font_refs_len(&self) -> usize {
        self.chains.keys().filter(|k| k.is_ref()).count()
    }
}

/// Collect all unique font stacks from a `StyledDom`
///
/// This is a pure function that iterates over all nodes in the DOM and
/// extracts the font-family property from each node that has text content.
///
/// # Arguments
/// * `styled_dom` - The styled DOM to extract font stacks from
/// * `platform` - The current platform for resolving system font types
///
/// # Returns
/// A `CollectedFontStacks` containing all unique font stacks and a hash-to-index mapping
#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker cast
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
#[must_use]
pub fn collect_font_stacks_from_styled_dom(
    styled_dom: &StyledDom,
    platform: &azul_css::system::Platform,
) -> CollectedFontStacks {
    collect_font_stacks_from_styled_dom_in_viewport(
        styled_dom,
        platform,
        PhysicalSize::new(0.0, 0.0),
    )
}

/// [`collect_font_stacks_from_styled_dom`] for text laid out in `viewport`:
/// a chain's optical size is the text's USED font size, and a `font-size` in
/// viewport units (`5vw`) is only known against the viewport - against a zero
/// one it was 0 px, the text asked for its real size, missed the chain and
/// was drawn by the fallback (SYSUI8 s8).
#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker cast
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
#[must_use]
pub fn collect_font_stacks_from_styled_dom_in_viewport(
    styled_dom: &StyledDom,
    platform: &azul_css::system::Platform,
    viewport: PhysicalSize,
) -> CollectedFontStacks {
    let mut font_stacks = Vec::new();
    let mut hash_to_index: HashMap<u64, usize> = HashMap::new();
    let mut font_refs: HashMap<usize, azul_css::props::basic::font::FontRef> = HashMap::new();

    // The typeface the app sets its theme in, read once for the whole pass: the stacks
    // built below must be the stacks `get_style_properties` builds.
    let app_font = azul_core::app_theme::app_theme_font();

    let node_data = styled_dom.node_data.as_container();
    let cache = &styled_dom.css_property_cache.ptr;
    let Some(compact) = cache.compact_cache.as_ref() else {
        return CollectedFontStacks {
            font_stacks,
            hash_to_index,
            font_refs,
        };
    };

    // Phase 1: Scan the text nodes (compact-cache reads) to find unique
    // (font_family_hash, request) tuples. Record one representative
    // node index per unique tuple for the expensive CSS lookup in Phase 2.
    // Key: (font_family_hash, the node's whole font request at its font size) → representative node index
    // (2026-06-10: reverted to HashMap — the historic g81/g47 empty-hashbrown mis-lift was the
    // un-mirrored EMPTY_GROUP static, fixed transpiler-side in symbol_table.rs::
    // compute_hashbrown_empty_group_ranges. std HashMap lifts correctly now; RandomState seeds
    // via the transpiler's HashmapRandomKeys fixed-seed body.)
    let mut unique_font_keys: HashMap<(u64, FontRequest), usize> = HashMap::new();
    let node_count = node_data.internal.len();

    // WEB-LIFT: probe node_type bytes (NodeType #[repr(C,u8)], Text=177 per AzDom_createText).
    // 0x406D0..DC = n1.node_type bytes[0,1,2,4]; 0x406E0 = n0.node_type byte[0] (body disc).
    if node_count > 1 {
        let p1 = (&raw const node_data.internal[1].node_type).cast::<u8>();
        let p0 = (&raw const node_data.internal[0].node_type).cast::<u8>();
        unsafe {
            crate::az_mark(0x606D0_u32, u32::from(core::ptr::read(p1)));
            crate::az_mark(0x606D4_u32, u32::from(core::ptr::read(p1.add(1))));
            crate::az_mark(0x606D8_u32, u32::from(core::ptr::read(p1.add(2))));
            crate::az_mark(0x606DC_u32, u32::from(core::ptr::read(p1.add(4))));
            crate::az_mark(0x606E0_u32, u32::from(core::ptr::read(p0)));
        }
    }
    let styled_nodes_phase1 = styled_dom.styled_nodes.as_container();
    for (i, node) in node_data.internal.iter().enumerate().take(node_count) {
        // Only text nodes need fonts. WEB-LIFT: the lifted `matches!(node_type,
        // NodeType::Text(_))` MIS-LIFTS (compares against a mis-lifted discriminant
        // constant) — text nodes never match → no font stack → no chain → text h=0.
        // NodeType is #[repr(C,u8)] so the discriminant is the u8 at offset 0; Text=177
        // (per AzDom_createText: `mov w8,#0xb1; strb w8,[x19]`). Compare the raw
        // discriminant to the literal 177 (a source literal lifts correctly).
        let nt_disc = unsafe { core::ptr::read((&raw const node.node_type).cast::<u8>()) };
        // A node carrying a PLACEHOLDER attribute needs a font exactly like a
        // text node: the engine paints the prompt with the node's own style,
        // and without this its family never resolved a chain (placeholder-only
        // documents shaped to nothing, 2026-08-31).
        let is_text = nt_disc == 177
            || matches!(node.node_type, NodeType::Text(_))
            || node.get_placeholder().is_some();
        // The STRUT needs a font too (CSS 2.1 s10.8.1): every line box of a
        // block container starts with a strut of the container's OWN first
        // available font, and an inline box with no glyphs holds one of its
        // own font. So the font of the PARENT of every inline-level box is
        // keyed as well: a block whose lines hold only boxes (an icon row of
        // inline-blocks or images) used no text in its font, its face was
        // never loaded, and its strut took a 0.8em / 0.2em guess with
        // `line-height: normal` as 1em - a 10px inline-block made a 16px line
        // where Chrome makes 18 (RULINGS8, 2026-10-03).
        let i = if is_text {
            i
        } else if matches!(
            get_display_property(styled_dom, Some(NodeId::new(i))).unwrap_or(LayoutDisplay::Inline),
            LayoutDisplay::Inline
                | LayoutDisplay::InlineBlock
                | LayoutDisplay::InlineBlockListItem
                | LayoutDisplay::InlineFlex
                | LayoutDisplay::InlineGrid
                | LayoutDisplay::InlineTable
        ) {
            match styled_dom
                .node_hierarchy
                .as_container()
                .get(NodeId::new(i))
                .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id)
            {
                Some(parent) => parent.index(),
                None => continue,
            }
        } else {
            continue;
        };
        let fh = compact.tier2b_text[i].font_family_hash;
        // Key on the request THIS text node resolves to - the very reads
        // `get_style_properties` makes when its runs are shaped (O(1) compact
        // reads in the normal state), in ONE encoding (`font_request_of_node`:
        // the exact weight, stretch, style and angle, the variation settings,
        // and the optical size of the node's font size). Two text nodes that
        // resolve alike share a representative; any that differ get their own
        // chain, or the face their runs ask for is never loaded and they
        // shape to nothing.
        //
        // `i` is a plain 0-based arena index: it is `NodeId::new(i)`. It was
        // `NodeId::from_usize(i)` - the 1-based FFI DECODER (0 = None, n =
        // node n - 1) - so every text node was keyed on the node BEFORE it
        // in document order: " tail" in `<p><b>bold</b> tail</p>` took the
        // bold text's weight, no regular chain was collected, and " tail"
        // was dropped (TABLES' OPEN font bug, MAILENG6 item 1).
        let dom_id = NodeId::new(i);
        let node_state = &styled_nodes_phase1[dom_id].styled_node_state;
        // The optical size of the node's font size is part of it: a variable
        // face with an `opsz` axis (macOS's system font) is a different
        // instance per size, and each needs its chain resolved and its face
        // loaded.
        let request = font_request_of_node_at_size(
            styled_dom,
            dom_id,
            node_state,
            get_element_font_size_in_viewport(styled_dom, dom_id, node_state, viewport),
        );
        unique_font_keys.entry((fh, request)).or_insert(i);
    }

    // WASM-ONLY PROBE (REVERT): why 0 chains? 0x406C0=tag(5E5E0003), C4=node_count,
    // C8=unique_font_keys.len() (#text nodes matched in Phase 1). If C8=0 → the lifted
    // `matches!(node_type, NodeType::Text(_))` FAILS for the text node (node_type mis-lift)
    // → no font stack → no chain → text h=0. C is the count of NodeType::Text via a raw
    // discriminant byte read (node_type tag), to compare against the matches! result.
    {
        let mut raw_text = 0u32;
        for node in node_data.internal.iter().take(node_count) {
            // NodeType is repr(C,u8)-ish; read the leading discriminant byte directly.
            let nt_ptr = (&raw const node.node_type).cast::<u8>();
            let disc = unsafe { core::ptr::read_volatile(nt_ptr) };
            // Text is one specific discriminant; count whatever the body node ISN'T.
            if disc
                != unsafe {
                    core::ptr::read_volatile(
                        (&raw const node_data.internal[0].node_type).cast::<u8>(),
                    )
                }
            {
                raw_text += 1;
            }
        }
        unsafe {
            crate::az_mark(0x606C0_u32, (0x5E5E_0003_u32));
            crate::az_mark(0x606C4_u32, (node_count as u32));
            crate::az_mark(0x606C8_u32, (unique_font_keys.len() as u32));
            crate::az_mark(0x606CC_u32, (raw_text));
        }
    }

    // Phase 2: For each unique tuple, build the stack of the family list the
    // tuple's hash stands for, asked for the tuple's request. (The
    // representative node of a tuple is the node whose request it is; the
    // request itself is all that is read of it now.)
    for (fh, request) in unique_font_keys.keys() {
        let fh = *fh;

        // Use reverse map from compact cache: hash → actual font families.
        // This works for ALL nodes including text nodes that inherit font-family
        // via compact cache (where get_property_slow would return None).
        let font_families = compact
            .font_hash_to_families
            .get(&fh)
            .cloned()
            .unwrap_or_else(|| {
                StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System("serif".into())])
            });

        // Check for embedded FontRef
        if let Some(StyleFontFamily::Ref(font_ref)) = font_families.get(0) {
            let ptr = font_ref.parsed as usize;
            font_refs.entry(ptr).or_insert_with(|| font_ref.clone());
            continue;
        }

        // The request the key was collected under (see Phase 1), without its
        // optical size: the stack is built as `get_style_properties` builds
        // it (the size is added to every selector below).
        let optical_size = request.optical_size;
        let mut stack_request = request.clone();
        stack_request.optical_size = 0;

        // Under the DOM's theme, as `get_style_properties` builds it: flora's
        // `system:` text roles load flora's hand.
        let mut font_stack = build_font_selector_stack_themed(
            &font_families,
            Some(platform),
            structural_theme_of(styled_dom),
            app_font.as_deref(),
            &stack_request,
        );
        // The optical size the key was collected under (see Phase 1): the
        // stack carries it into its chain key, as `get_style_properties`'s
        // stack does (`at_optical_size`, the same rounding).
        for selector in &mut font_stack {
            selector.request.optical_size = optical_size;
        }

        if font_stack.is_empty() {
            continue;
        }

        let key = FontChainKey::from_selectors(&font_stack);
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            key.hash(&mut hasher);
            hasher.finish()
        };

        hash_to_index.entry(hash).or_insert_with(|| {
            let idx = font_stacks.len();
            font_stacks.push(font_stack);
            idx
        });
    }

    CollectedFontStacks {
        font_stacks,
        hash_to_index,
        font_refs,
    }
}

/// Resolve all font chains for the collected font stacks
///
/// This is a pure function that takes the collected font stacks and resolves
/// them against the `FcFontCache` to produce `FontFallbackChains`.
///
/// # Arguments
/// * `collected` - The collected font stacks from `collect_font_stacks_from_styled_dom`
/// * `fc_cache` - The fontconfig cache to resolve fonts against
///
/// # Returns
/// A `ResolvedFontChains` containing all resolved font chains
/// Walk every text node in `styled_dom` and collect the set of
/// non-ASCII codepoints actually present in the document.
///
/// Used by [`prune_chain_to_used_chars`] to drop CSS-fallback fonts
/// from a resolved chain when the *first* match in a `css_fallbacks`
/// group already covers everything the page asks for. ASCII (`< 0x80`)
/// is universally covered by every Latin font we'd resolve, so we
/// skip it here to keep the set small. Unicode characters in the
/// returned set are deduped + sorted via `BTreeSet`.
///
/// Cost: O(total text length). Cheap relative to layout itself.
#[must_use]
pub fn collect_used_codepoints(styled_dom: &StyledDom) -> std::collections::BTreeSet<u32> {
    let mut out = std::collections::BTreeSet::new();
    let node_data = styled_dom.node_data.as_container();
    for node in node_data.internal {
        // A node's PLACEHOLDER attribute is rendered text too (the engine
        // paints it while the host is empty): without it, a document whose
        // only visible text is a prompt collected NO codepoints, the chain
        // prune stripped every font, and the prompt shaped to nothing.
        let node_text = if let NodeType::Text(s) = &node.node_type {
            Some(s.as_str())
        } else {
            None
        };
        for s in node_text.into_iter().chain(node.get_placeholder()) {
            for c in s.chars() {
                let cp = c as u32;
                if cp >= 0x80 {
                    out.insert(cp);
                }
            }
        }
    }
    out
}

/// Like [`collect_used_codepoints`] but keeps ASCII.
///
/// "The font has to cover every codepoint I will render" is only
/// answered if it is told every codepoint, and "Segoe UI" not being
/// installed on macOS means even ASCII has to fall through to a
/// system default (the first layout's wait for the system's fonts is
/// decided on this set, `await_system_fonts`).
///
/// `collect_used_codepoints` strips ASCII because its caller
/// (`prune_chain_to_used_chars`) runs *after* resolution to trim an
/// already-resolved chain and every Latin-covering font passes ASCII
/// trivially. That assumption doesn't hold when the question is which
/// faces cover the text.
#[must_use]
pub fn collect_used_codepoints_all(styled_dom: &StyledDom) -> std::collections::BTreeSet<char> {
    let mut out = std::collections::BTreeSet::new();
    let node_data = styled_dom.node_data.as_container();
    for node in node_data.internal {
        // Placeholder attributes count as rendered text - see
        // `collect_used_codepoints`.
        let node_text = if let NodeType::Text(s) = &node.node_type {
            Some(s.as_str())
        } else {
            None
        };
        for s in node_text.into_iter().chain(node.get_placeholder()) {
            for c in s.chars() {
                out.insert(c);
            }
        }
    }
    out
}

/// What the faces registered in MEMORY ([`crate::text3::cache::FontManager::memory_families`]: the ones azul bundles, the
/// ones the app ships with `AppConfig::add_font` and the ones it registers while it runs) do with the text of a DOM: the
/// reason the layout needs the system's fonts, or `Draws` when it does not.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MemoryFacesVerdict {
    /// Every stack opens with faces in memory, and those draw every character.
    Draws,
    /// There is no text a face has to draw (spaces and control characters are no glyph).
    NoText,
    /// A stack opens with a family that has no face in memory (a system family, or a generic one): the stack's first.
    SystemFamily(String),
    /// The faces in memory of a stack do not draw the character `ch`: the stack's first family.
    NotDrawn {
        /// The first family of the stack.
        family: String,
        /// The first character of the text that none of the stack's faces in memory draws.
        ch: char,
    },
}

impl core::fmt::Display for MemoryFacesVerdict {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Draws => f.write_str("the faces in memory draw the text"),
            Self::NoText => f.write_str("no text a face has to draw"),
            Self::SystemFamily(family) => write!(f, "the stack of \"{family}\" opens with a system family"),
            Self::NotDrawn { family, ch } => write!(
                f,
                "U+{:04X} is not drawn by the faces in memory of the stack of \"{family}\"",
                u32::from(*ch)
            ),
        }
    }
}

/// The wait for the system's fonts that resolving the chains of `collected` owes, made before they are resolved: the host's
/// [`crate::text3::cache::SystemFontsGate`] holds the layout until the families of every stack the faces in memory do not
/// draw are in the font cache.
///
/// On a font cache MISS (the first start after an install, an OS update or a changed font) the registry's scan takes hundreds
/// of milliseconds on a desktop and seconds on a phone, and the first frame used to wait for it whatever the app's text was
/// set in (the startup timeline of 2026-11-28: iOS Simulator 3148 ms against 1151 ms on a hit). A DOM the faces in memory
/// draw needs nothing the scan is looking for, and its layout goes on. The rule is CONSERVATIVE: each way it could say
/// "yes" wrongly is closed, and a "no" only costs the wait of before. For every stack of the text, over the characters of
/// the whole DOM (`chars`):
///
/// - A DOM with no text, or with none a face has to draw (spaces and control characters are no glyph), waits: an empty
///   field still takes its line from a face, the system's.
/// - A stack is read family by family up to the first one that is not a memory family. A stack that STARTS with a system
///   family (or a generic one, `serif`, `system-ui`) waits: the system face would draw the characters it has before any
///   memory face after it. Names after the memory families (`"Calmet UI", "EB Garamond", Georgia, serif`) cannot change the
///   first frame when the memory faces cover the text: the resolver puts the memory faces first in the chain and a system
///   face behind them.
/// - The face of each leading family that the stack's weight and style ask for (the one the chain would draw with),
///   together, must cover every character of the text with the cmap they were registered with: ONE character none of them
///   draws makes the stack wait (a CJK character, an emoji, a symbol would fall to a system face).
///
/// Every DOM that is laid out asks, the first and a child's, and so does text that comes later: what the wait is for is
/// asked where the chains are resolved. An installed copy of a family the app also ships (the memory face is the FALLBACK
/// tier) is used when the scan has parsed it by then, and the shipped face draws otherwise.
fn await_system_fonts<T: ParsedFontTrait>(
    font_manager: &crate::text3::cache::FontManager<T>,
    collected: &CollectedFontStacks,
    chars: impl FnOnce() -> std::collections::BTreeSet<char>,
) {
    let Some(gate) = font_manager.system_fonts_gate.as_deref() else {
        return;
    };
    if !gate.pending() {
        return;
    }
    let wanted = chars_needing_a_glyph(&chars());
    // The index the resolver matches names against: the faces registered while the app runs are in it.
    let memory_families = font_manager
        .registered_fonts
        .with_runtime_faces(&font_manager.memory_families, &font_manager.fc_cache);
    let mut needed: Vec<Vec<String>> = Vec::new();
    let mut why: Option<MemoryFacesVerdict> = None;
    for stack in collected.font_stacks.iter().filter(|stack| !stack.is_empty()) {
        let key = FontChainKey::from_selectors(stack);
        // The name as the stylesheet wrote it, without the quotes the parser keeps.
        let first = || {
            key.font_families
                .first()
                .map_or_default(|family| family.trim_matches(['"', '\'']).to_string())
        };
        let verdict = if wanted.is_empty() {
            MemoryFacesVerdict::NoText
        } else {
            match stack_verdict(&key.font_families, &key.request, &memory_families, &wanted) {
                StackVerdict::Draws => continue,
                StackVerdict::NoMemoryFamily => MemoryFacesVerdict::SystemFamily(first()),
                StackVerdict::NotDrawn(ch) => MemoryFacesVerdict::NotDrawn { family: first(), ch },
            }
        };
        why.get_or_insert(verdict);
        if !needed.contains(&key.font_families) {
            needed.push(key.font_families);
        }
    }
    if let Some(why) = why {
        gate.wait_for(&needed, &why.to_string());
    }
}

/// The characters of `chars` a face in memory has to draw for the system's fonts to be left alone: the ones that are no
/// space, no control and no format character (`needs_own_glyph`, the question the chain's coverage is judged by), and no
/// private-use character. A private-use code point means what the font it is set in says: an icon font's glyph (Material
/// Icons' `U+E145`, an embedded face the DOM names by reference, not by family) or an app's own face. The system's fonts do
/// not draw it for a stack that opens with faces in memory, and a stack that opens with a system family is asked for
/// whatever its characters are: without this exception every icon of an app made the stacks of its text wait.
fn chars_needing_a_glyph(chars: &std::collections::BTreeSet<char>) -> Vec<char> {
    chars
        .iter()
        .copied()
        .filter(|c| crate::text3::cache::needs_own_glyph(*c) && !is_private_use(*c))
        .collect()
}

/// Whether `c` is in a private-use area (U+E000..U+F8FF, U+F0000..U+FFFFD, U+100000..U+10FFFD).
const fn is_private_use(c: char) -> bool {
    matches!(c as u32, 0xE000..=0xF8FF | 0xF_0000..=0xF_FFFD | 0x10_0000..=0x10_FFFD)
}

/// What the faces in memory of one stack do with the characters a face has to draw.
enum StackVerdict {
    /// They draw all of them.
    Draws,
    /// The stack opens with a family that has no face in memory.
    NoMemoryFamily,
    /// The first character none of them draws.
    NotDrawn(char),
}

/// The memory faces the stack `font_families` OPENS with, at the weight and the style of `request`, against every
/// character of `wanted` with the cmap they were registered with: the stack needs no face from the disk when they draw
/// all of them, and the registry's scan of the system's fonts has nothing to say about it.
///
/// "Opens with": the families are read in order up to the first one that has no memory face (Primary or Fallback tier,
/// the one `pick_memory_face` hands the chain); the faces picked for those, together, must cover every character.
fn stack_verdict(
    font_families: &[String],
    request: &FontRequest,
    memory_families: &HashMap<String, Vec<crate::text3::cache::MemoryFace>>,
    wanted: &[char],
) -> StackVerdict {
    use crate::text3::cache::MemoryFontTier;

    let mut leading: Vec<&crate::text3::cache::MemoryFace> = Vec::new();
    for family in font_families {
        let norm = rust_fontconfig::utils::normalize_family_name(family);
        let Some(faces) = memory_families.get(&norm) else {
            break;
        };
        let Some(face) = pick_memory_face(faces, request, MemoryFontTier::Primary)
            .or_else(|| pick_memory_face(faces, request, MemoryFontTier::Fallback))
        else {
            break;
        };
        leading.push(face);
    }
    if leading.is_empty() {
        return StackVerdict::NoMemoryFamily;
    }
    let undrawn = wanted.iter().find(|c| {
        let cp = u32::from(**c);
        // A binary search: the ranges of a face in memory are sorted and disjoint (`register_named_font` makes them so), and a
        // face with a big cmap has thousands of them.
        !leading.iter().any(|face| rust_fontconfig::fallback::covers(&face.font_match.unicode_ranges, cp))
    });
    undrawn.map_or(StackVerdict::Draws, |c| StackVerdict::NotDrawn(*c))
}

/// Trim a [`FontFallbackChain`] down to the minimum set of `FontMatch`
/// entries needed to cover `used_chars` (typically from
/// [`collect_used_codepoints`]).
///
/// For each `css_fallbacks` group, walk matches in the resolver's
/// preferred order and keep them until every codepoint in
/// `used_chars` is covered (per the OS/2 unicode-range bits cached
/// in `FontMatch.unicode_ranges`). Always keeps at least the first
/// match per group so a font listed in CSS doesn't disappear.
///
/// The script tiers - each css group's `script_fonts` and the chain's
/// `unicode_fallbacks` - are filtered to the fonts whose ranges intersect a
/// used codepoint INSIDE the group's script range, and a group left with no
/// fonts is dropped. Phase-6's [`scripts_present_in_styled_dom`] already
/// scopes the *script blocks* but a single block (e.g. CJK Unified,
/// U+4E00..U+9FFF) can have hundreds of matching system fonts; this prunes
/// them down to the few that actually cover the codepoints used.
///
/// `last_resort` is never pruned: it is the "draw SOMETHING" tier
/// (`ensure_chains_nonempty`), kept regardless of coverage.
///
/// On excel.html (~ASCII-only) this drops the per-chain
/// `css_fallbacks` from 5 → 1 in each group, eliminating ~20 of
/// the 26 fonts that would otherwise be parsed by
/// `load_fonts_from_disk`.
pub fn prune_chain_to_used_chars(
    chain: &mut FontFallbackChain,
    used_chars: &std::collections::BTreeSet<u32>,
) {
    fn fm_covers(fm: &rust_fontconfig::FontMatch, cp: u32) -> bool {
        // A face's ranges are sorted and disjoint (the cache normalizes them): a binary search, not a walk over the
        // thousands of ranges of a face with a big cmap for each character.
        rust_fontconfig::fallback::covers(&fm.unicode_ranges, cp)
    }
    fn prune_script_groups(
        groups: &mut Vec<rust_fontconfig::ScriptFallbackGroup>,
        used_chars: &std::collections::BTreeSet<u32>,
    ) {
        for group in groups.iter_mut() {
            let range = group.range;
            group.fonts.retain(|fm| {
                used_chars
                    .iter()
                    .any(|&cp| cp >= range.start && cp <= range.end && fm_covers(fm, cp))
            });
        }
        groups.retain(|g| !g.fonts.is_empty());
    }

    for group in &mut chain.css_fallbacks {
        prune_script_groups(&mut group.script_fonts, used_chars);
        if group.fonts.is_empty() {
            continue;
        }
        // Track which non-ASCII chars still need coverage as we walk
        // matches in order. We always keep at least the first match.
        let mut needed: Vec<u32> = used_chars.iter().copied().collect();
        needed.retain(|&cp| !fm_covers(&group.fonts[0], cp));
        let mut keep = 1;
        for fm in group.fonts.iter().skip(1) {
            if needed.is_empty() {
                break;
            }
            keep += 1;
            needed.retain(|&cp| !fm_covers(fm, cp));
        }
        group.fonts.truncate(keep);
    }

    prune_script_groups(&mut chain.unicode_fallbacks, used_chars);
}

/// Scan text-node content in `styled_dom` and return the subset of
/// [`rust_fontconfig::DEFAULT_UNICODE_FALLBACK_SCRIPTS`] whose code-point
/// ranges actually appear in any text.
///
/// Short-circuits once all seven
/// ranges have been seen.
///
/// Callers pass the result as `scripts_hint` to
/// [`resolve_font_chains`] / [`collect_and_resolve_font_chains_with_registration`];
/// `rust_fontconfig::FcFontCache::resolve_font_chain_with_scripts` then
/// only pulls in Unicode-fallback fonts for scripts the document
/// actually uses. An ASCII-only page returns an empty vector, which
/// avoids dragging Arial Unicode MS, CJK fonts, etc. into the
/// resolved chain and therefore into the eager-load step.
#[must_use]
pub fn scripts_present_in_styled_dom(styled_dom: &StyledDom) -> Vec<UnicodeRange> {
    let node_data = styled_dom.node_data.as_container();
    scripts_present_in_chars(
        node_data
            .internal
            .iter()
            .filter_map(|node| match &node.node_type {
                NodeType::Text(s) => Some(s.as_str()),
                _ => None,
            })
            .flat_map(str::chars),
    )
}

/// The subset of [`rust_fontconfig::DEFAULT_UNICODE_FALLBACK_SCRIPTS`] whose
/// code-point ranges `chars` come from (see [`scripts_present_in_styled_dom`],
/// which this is the scan of): it stops reading once all seven are seen.
fn scripts_present_in_chars(chars: impl Iterator<Item = char>) -> Vec<UnicodeRange> {
    let scripts = DEFAULT_UNICODE_FALLBACK_SCRIPTS;
    let mut seen = vec![false; scripts.len()];
    let mut hits = 0usize;
    for c in chars {
        let cp = c as u32;
        // Cheap reject: everything below the first fallback-script
        // range (Cyrillic starts at U+0400) is covered by the CSS
        // fallbacks' own glyphs — no reason to probe.
        if cp < 0x0400 {
            continue;
        }
        for (idx, r) in scripts.iter().enumerate() {
            if !seen[idx] && cp >= r.start && cp <= r.end {
                seen[idx] = true;
                hits += 1;
                break;
            }
        }
        if hits == scripts.len() {
            break;
        }
    }
    scripts
        .iter()
        .enumerate()
        .filter_map(|(i, r)| if seen[i] { Some(*r) } else { None })
        .collect()
}

/// Resolve font chains for a collected set of stacks.
///
/// `scripts_hint`:
/// - `None` keeps the original "all 7 default scripts" behaviour (Cyrillic / Arabic / Devanagari /
///   Hiragana / Katakana / CJK / Hangul) — equivalent to passing
///   `Some(rust_fontconfig::DEFAULT_UNICODE_FALLBACK_SCRIPTS)`.
/// - `Some(&[])` attaches *no* Unicode fallbacks, suitable for ASCII-only documents. Combined with
///   `prune_chain_to_used_chars` this is what eliminates Arial Unicode MS / CJK / Arabic font loads
///   on Latin-only pages.
/// - `Some(ranges)` attaches fallbacks only for the listed scripts. Production callers compute this
///   via [`scripts_present_in_styled_dom`].
#[must_use]
pub fn resolve_font_chains(
    collected: &CollectedFontStacks,
    fc_cache: &FcFontCache,
    scripts_hint: Option<&[UnicodeRange]>,
) -> ResolvedFontChains {
    resolve_font_chains_with_memory_faces(
        collected,
        fc_cache,
        scripts_hint,
        &HashMap::new(),
        &crate::settings::TextSettings::default(),
    )
}

/// Split a CSS font stack into (a) the groups that resolve to an in-memory
/// font registered BY FAMILY NAME and (b) the families that still have to
/// be looked up on disk.
///
/// In-memory fonts are the bundled/embedder/test fonts registered with
/// [`crate::text3::cache::FontManager::register_named_font`]. They must be
/// matched here, in azul, before the disk is asked: the cache's own resolver
/// finds a family by name among the faces it parsed from files. Matching is
/// on the NORMALIZED family name, which also makes
/// `font-family: "Foo Bar"` (the CSS parser keeps the quotes) match the
/// registered `Foo Bar`.
fn split_memory_matches(
    font_families: &[String],
    memory_families: &HashMap<String, Vec<crate::text3::cache::MemoryFace>>,
    request: &FontRequest,
) -> (
    Vec<rust_fontconfig::CssFallbackGroup>,
    Vec<String>,
    Vec<rust_fontconfig::CssFallbackGroup>,
) {
    use crate::text3::cache::MemoryFontTier;

    let mut groups = Vec::new();
    let mut disk = Vec::new();
    let mut fallback = Vec::new();
    for family in font_families {
        let norm = rust_fontconfig::utils::normalize_family_name(family);
        let faces = memory_families.get(&norm);

        // A primary face IS the family: it wins outright, disk never consulted.
        if let Some(face) = faces.and_then(|f| pick_memory_face(f, request, MemoryFontTier::Primary))
        {
            groups.push(rust_fontconfig::CssFallbackGroup {
                css_name: family.clone(),
                fonts: vec![face.font_match.clone()],
                script_fonts: Vec::new(),
            });
            continue;
        }

        // Otherwise the disk gets first refusal, and a fallback face - if the
        // caller registered one - waits behind whatever the disk turns up.
        disk.push(family.clone());
        if let Some(face) = faces.and_then(|f| pick_memory_face(f, request, MemoryFontTier::Fallback))
        {
            fallback.push(rust_fontconfig::CssFallbackGroup {
                css_name: family.clone(),
                fonts: vec![face.font_match.clone()],
                script_fonts: Vec::new(),
            });
        }
    }
    (groups, disk, fallback)
}

/// Puts each fallback-tier group (a face azul or the caller registered for a
/// family without claiming it, [`split_memory_matches`]) where its family
/// stands in the stack: right behind the disk's faces for that family, so an
/// installed copy still wins, and in front of every family the stack names
/// after it, as CSS orders them. A group the disk found for a family's
/// expansion (`serif` as Times, a substitute) counts as that family's; one
/// found for no family of the stack (a script or last-resort candidate)
/// counts as behind them all. A stand-in for a generic therefore still waits
/// behind the installed faces the generic means.
fn place_fallback_tier_groups(
    groups: &mut Vec<rust_fontconfig::CssFallbackGroup>,
    fallbacks: Vec<rust_fontconfig::CssFallbackGroup>,
    font_families: &[String],
    config: &rust_fontconfig::FcFallbackConfig,
) {
    if fallbacks.is_empty() {
        return;
    }
    let expansions: Vec<Vec<String>> = font_families
        .iter()
        .map(|family| {
            config.expand_family(family, DEFAULT_UNICODE_FALLBACK_SCRIPTS)
        })
        .collect();
    let rank = |name: &str| {
        font_families
            .iter()
            .position(|family| family.eq_ignore_ascii_case(name))
            .or_else(|| {
                expansions
                    .iter()
                    .position(|names| names.iter().any(|n| n.eq_ignore_ascii_case(name)))
            })
            .unwrap_or(font_families.len())
    };
    for group in fallbacks {
        let own = rank(&group.css_name);
        let at = groups
            .iter()
            .rposition(|g| rank(&g.css_name) <= own)
            .map_or(0, |i| i + 1);
        groups.insert(at, group);
    }
}

/// Choose the registered in-memory face that best matches a CSS request.
/// Prefers faces whose slant matches the request, then the nearest weight
/// via [`rust_fontconfig::FcWeight::find_best_match`] (the CSS weight-fallback
/// order, over the bucket of the requested weight). A variable face whose
/// `wght` axis spans the EXACT requested weight is treated as an exact match.
///
/// This is what makes `font-weight: bold` actually select a registered bold
/// face: several faces (regular, bold, oblique…) share one family name, and this
/// picks among them instead of taking whichever registered last.
fn pick_memory_face<'a>(
    faces: &'a [crate::text3::cache::MemoryFace],
    request: &FontRequest,
    tier: crate::text3::cache::MemoryFontTier,
) -> Option<&'a crate::text3::cache::MemoryFace> {
    let faces: Vec<&crate::text3::cache::MemoryFace> =
        faces.iter().filter(|f| f.tier == tier).collect();
    if faces.is_empty() {
        return None;
    }
    let want_slanted = request.is_italic() || request.is_oblique();
    // Prefer faces matching the requested slant; fall back to all faces so a
    // family with only an upright face still resolves for `font-style: italic`.
    let slant_pool: Vec<&crate::text3::cache::MemoryFace> = faces
        .iter()
        .copied()
        .filter(|f| (f.italic || f.oblique) == want_slanted)
        .collect();
    let pool: Vec<&crate::text3::cache::MemoryFace> = if slant_pool.is_empty() {
        faces.clone()
    } else {
        slant_pool
    };
    // A variable face whose wght axis covers the request satisfies it exactly.
    let req = request.weight.to_f32();
    if let Some(vf) = pool.iter().copied().find(|f| {
        f.weight_axis
            .is_some_and(|(min, max)| req >= min && req <= max)
    }) {
        return Some(vf);
    }
    // Otherwise pick the nearest static weight (CSS fallback order).
    let weight = request.fc_weight();
    let avail: Vec<FcWeight> = pool.iter().map(|f| f.weight).collect();
    let best = weight.find_best_match(&avail).unwrap_or(weight);
    pool.iter()
        .copied()
        .find(|f| f.weight == best)
        .or_else(|| pool.first().copied())
}

/// Draw each CSS family of `chain` at the coordinates `request` asks of it,
/// where its best face is a variable font.
///
/// Only the first face of each CSS group is looked at: it is the one the
/// resolver ranked best for the requested style, and the one that draws every
/// character it covers. A VARIABLE face - a file the system scan found, a face
/// registered from memory or at runtime - is replaced by the static instance of
/// it at the request's coordinates ([`font_coordinates`]), made by
/// rust-fontconfig ([`FcFontCache::variable_instance`]); the default instance
/// included, so that a variable font never reaches shaping, glyph decode or the
/// PDF writer as a variable font. A static face stays as it is.
///
/// rust-fontconfig indexes a variable font ONCE, at its default instance.
/// macOS draws its whole UI from one such file, `SFNS.ttf` ("System Font",
/// `wght` 1-1000, `opsz` 17-96 with 28 the default), so a bold request matched
/// a face registered at 400 and drew it regular, and every size drew the
/// opsz-28 "Display" design: 16px `system-ui` text 128.29px wide where
/// CoreText and Chrome set it at opsz 17, "SF Pro Text", 139.15px (with its
/// tracking, [`crate::font::parsed::Tracking`]; SYSUI8).
///
/// The instance is a face of its own in the cache (reachable by its id only:
/// no family query finds it), made once per coordinates and shared by every
/// chain, every manager and every spelling of the family that asks for them;
/// the cache keeps at most a bounded number of them per font file
/// (`FC_MAX_INSTANCES_PER_FACE`) and answers with the nearest beyond. The
/// faces a chain only falls back to (a script's fonts, the last resort) stay
/// as they are.
///
/// On a screen (`settings.quantize_optical_size`) the optical size of the request is moved to the
/// nearest step first ([`crate::text3::cache::OPTICAL_SIZE_STEPS`]): the sizes of one step share
/// one instance. Everywhere else it is the exact size.
pub fn select_variable_instances(
    chain: &mut FontFallbackChain,
    request: &FontRequest,
    fc_cache: &FcFontCache,
    settings: &crate::settings::TextSettings,
) {
    let request = drawn_request(request, settings);
    for group in &mut chain.css_fallbacks {
        let Some(face) = group.fonts.first() else {
            continue;
        };
        if let Some(instance) = variable_instance_of(fc_cache, face, &request) {
            group.fonts[0] = instance;
        }
    }
}

/// The request a variable face is DRAWN at: `request`, with its optical size moved to the nearest
/// step ([`crate::text3::cache::optical_size_step`]) when `settings` quantize the optical size
/// (a screen, [`crate::settings::TextSettings::quantize_optical_size`]). Only the optical size
/// that the font size gave is moved: an explicit `"opsz"` of `font-variation-settings` wins over
/// it in [`font_coordinates`] as before, and `0` (`font-optical-sizing: none`) stays the default
/// of the axis.
///
/// The chain stays under the key of the exact request: it is the key the text asks for. Only the
/// instances of its faces are shared by the sizes of a step.
fn drawn_request<'a>(
    request: &'a FontRequest,
    settings: &crate::settings::TextSettings,
) -> std::borrow::Cow<'a, FontRequest> {
    if settings.quantize_optical_size {
        let step = crate::text3::cache::optical_size_step(request.optical_size);
        if step != request.optical_size {
            let mut stepped = request.clone();
            stepped.optical_size = step;
            return std::borrow::Cow::Owned(stepped);
        }
    }
    std::borrow::Cow::Borrowed(request)
}

/// Makes, on several threads, the instances [`select_variable_instances`] is about to ask for.
///
/// The first layout of a window asks one instance per distinct (variable face, coordinates) of its text: a
/// gallery that sets macOS's `SFNS.ttf` in several weights and sizes (`opsz` is the size) asks for eight, each
/// ABOUT 12 ms in a release build, one after the other in the first frame (108 ms of a 331 ms first layout in the
/// startup timeline of 2026-11-26: 9 MiB more resident after the font step, eight instances of 1.2 MB). An
/// instance is a pure function of the file and the coordinates, and the cache makes it outside its locks, so the
/// DISTINCT pairs go to a few threads and the sequential pass that follows finds them made. The chains do not
/// change: it is the same cache and the same instances, only made earlier and together.
///
/// `chains` are the chains resolved so far and `requests` the request each of them is drawn at.
fn prefetch_variable_instances(
    chains: &HashMap<FontChainKeyOrRef, FontFallbackChain>,
    requests: &[(FontChainKeyOrRef, FontRequest)],
    fc_cache: &FcFontCache,
    settings: &crate::settings::TextSettings,
) {
    let mut wanted: Vec<(FontId, Vec<(rust_fontconfig::FcAxisTag, f32)>)> = Vec::new();
    let mut per_face: HashMap<FontId, usize> = HashMap::new();
    for (key, request) in requests {
        let Some(chain) = chains.get(key) else {
            continue;
        };
        let request = drawn_request(request, settings);
        for group in &chain.css_fallbacks {
            let Some(face) = group.fonts.first() else {
                continue;
            };
            let Some(variation) = fc_cache.variation(&face.id) else {
                continue;
            };
            let coordinates = font_coordinates(&request, &variation);
            if wanted.iter().any(|(id, known)| *id == face.id && *known == coordinates) {
                continue;
            }
            // The cache keeps a bounded number of instances per face and answers beyond it with the nearest
            // one: which ones come first decides that, so only the first few go to threads (the order of the
            // requests, as in the sequential pass) and a face asked for more is left to that pass.
            let made = per_face.entry(face.id).or_insert(0);
            if *made < PREFETCH_INSTANCES_PER_FACE {
                *made += 1;
                wanted.push((face.id, coordinates));
            }
        }
    }
    make_instances_in_parallel(fc_cache, &wanted);
}

/// The most instances of one face made together: far below the cache's bound
/// ([`rust_fontconfig::FC_MAX_INSTANCES_PER_FACE`]), so the nearest-instance rule never depends on thread timing.
const PREFETCH_INSTANCES_PER_FACE: usize = 8;

/// The instances `wanted` (a face and the coordinates of each), made by up to eight threads that take the next
/// one in turn. Nothing to do for fewer than two, and on the single-threaded web backend.
#[cfg(not(feature = "web_lift"))]
fn make_instances_in_parallel(
    fc_cache: &FcFontCache,
    wanted: &[(FontId, Vec<(rust_fontconfig::FcAxisTag, f32)>)],
) {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(wanted.len())
        .min(8);
    if threads < 2 {
        return;
    }
    let _span = crate::probe::Probe::span("variable_instance_prefetch");
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((id, coordinates)) = wanted.get(at) else {
                    break;
                };
                let _ = fc_cache.variable_instance(id, coordinates);
            });
        }
    });
}

/// The web backend runs on one thread: the instances are made where they are asked for.
#[cfg(feature = "web_lift")]
fn make_instances_in_parallel(
    _fc_cache: &FcFontCache,
    _wanted: &[(FontId, Vec<(rust_fontconfig::FcAxisTag, f32)>)],
) {
}

/// The face to draw instead of `face` for `request`: its static instance when
/// `face` is a variable font, `None` - keep `face` - when it is static, when
/// the cache does not hold it, or when it cannot be instanced.
fn variable_instance_of(
    fc_cache: &FcFontCache,
    face: &rust_fontconfig::FontMatch,
    request: &FontRequest,
) -> Option<rust_fontconfig::FontMatch> {
    let variation = fc_cache.variation(&face.id)?;
    let coordinates = font_coordinates(request, &variation);
    // `AZ_PROFILE=cpu` counts the instances a chain asks for (n) and what making them cost (total): one per group
    // of the chain whose first face is a variable font, a cache hit for the ones made before.
    let _instance_span = crate::probe::Probe::span("variable_instance");
    let id = fc_cache.variable_instance(&face.id, &coordinates)?;
    Some(rust_fontconfig::FontMatch {
        id,
        // An instance draws the same characters as its source.
        unicode_ranges: face.unicode_ranges.clone(),
        fallbacks: Vec::new(),
    })
}

/// The coordinates `request` asks of the axes of a face that has `variation`,
/// in the order of its `fvar` table, as CSS Fonts 4 (7.2) orders them:
///
/// | axis | from | value |
/// |------|------|-------|
/// | `wght` | `font-weight` | the weight |
/// | `wdth` | `font-stretch` | the stretch in percent |
/// | `slnt` | `font-style` | `oblique <angle>`: minus the angle (CSS leans to the right, `slnt` counts counter-clockwise); 0 for `normal` and `italic` |
/// | `ital` | `font-style` | 1 for `italic`, 0 for `normal` and `oblique` |
/// | `opsz` | `font-optical-sizing: auto` | the optical size of the request (CSS px) |
/// | any | `font-variation-settings` | the author's value, applied LAST: it wins over every one above |
///
/// Only the axes the face has are used. Each value is clamped to the range of
/// its axis (CSS: "clamped to the closest value supported by the font"),
/// rounded to the 1/64 step the cache keeps instances by, and dropped when it
/// equals the default of its axis: what is left is the canonical set of
/// coordinates of the instance, and it may be empty (the default instance). A
/// face without an axis ignores that part of the request.
#[must_use]
pub fn font_coordinates(
    request: &FontRequest,
    variation: &rust_fontconfig::FcVariation,
) -> Vec<(rust_fontconfig::FcAxisTag, f32)> {
    use crate::text3::cache::FontCoord;

    let mut coordinates = Vec::new();
    for axis in &variation.axes {
        let derived = match &axis.tag {
            b"wght" => Some(request.weight.to_f32()),
            b"wdth" => Some(request.stretch.to_f32()),
            b"slnt" => Some(if request.is_oblique() {
                -request.oblique_degrees.to_f32()
            } else {
                0.0
            }),
            b"ital" => Some(if request.is_italic() { 1.0 } else { 0.0 }),
            b"opsz" => (request.optical_size != 0).then_some(f32::from(request.optical_size)),
            _ => None,
        };
        let explicit = request.setting(axis.tag).map(FontCoord::to_f32);
        let Some(wanted) = explicit.or(derived) else {
            continue;
        };
        let value = FontCoord::from_f32(axis.clamp(wanted));
        if value != FontCoord::from_f32(axis.default) {
            coordinates.push((axis.tag, value.to_f32()));
        }
    }
    coordinates
}

/// The chains of `collected` over the snapshot `fc_cache`, with the faces held in memory (`memory_families`: azul's
/// own, the app's, the ones registered while it runs) taken first, as CSS orders them.
///
/// [`resolve_font_chains`] is this with no memory faces. Each stack is resolved with
/// [`rust_fontconfig::FcFontCache::resolve_font_chain_with_scripts`] against the passed-in snapshot: the resolver of
/// every window.
#[allow(clippy::implicit_hasher)] // internal; memory_families always uses the default hasher
#[must_use]
pub fn resolve_font_chains_with_memory_faces(
    collected: &CollectedFontStacks,
    fc_cache: &FcFontCache,
    scripts_hint: Option<&[UnicodeRange]>,
    memory_families: &HashMap<String, Vec<crate::text3::cache::MemoryFace>>,
    // What the resolution is traced under (`FontManager::settings`).
    settings: &crate::settings::TextSettings,
) -> ResolvedFontChains {
    // Its own name: the span of the caller (`font_chain_resolve`, which also collects the stacks and prunes and extends the
    // chains) holds this one, and a table that adds up the spans of one name counted the resolver twice.
    let _probe = crate::probe::Probe::span("font_chain_resolve_stacks");
    let mut chains = HashMap::new();
    // The chains whose variable faces are still to be drawn as instances, with the request each is drawn at.
    let mut instance_requests: Vec<(FontChainKeyOrRef, FontRequest)> = Vec::new();
    let trace_t0 = settings.trace_paginate.then(std::time::Instant::now);
    let mut unresolved: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut unresolved_stacks: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut spare_families: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    // Resolve system/file font stacks via fontconfig
    for font_stack in &collected.font_stacks {
        if font_stack.is_empty() {
            continue;
        }

        // Build font families list
        // (2026-06-10) Build the key through the ONE canonical constructor
        // (FontChainKey::from_selectors — first-wins dedup + the same empty-stack
        // fallback) so the stored key always matches the shaping-time lookup key.
        let canonical_key = FontChainKey::from_selectors(font_stack);
        let font_families = canonical_key.font_families.clone();

        // The weight BUCKET picks the static files of the family; the whole
        // request is what a variable face is drawn at (below).
        let weight = canonical_key.request.fc_weight();
        let is_italic = canonical_key.request.is_italic();
        let is_oblique = canonical_key.request.is_oblique();

        let cache_key = FontChainKeyOrRef::Chain(canonical_key.clone());

        if settings.trace_text {
            eprintln!("[TEXTDBG] CHAIN STORE key={cache_key:?}");
        }
        // Skip if already resolved
        if chains.contains_key(&cache_key) {
            continue;
        }

        // Resolve the font chain
        // IMPORTANT: Use False (not DontCare) when style is Normal.
        // DontCare means "accept italic too" which can match italic fonts.
        // False means "must NOT be italic" which correctly prefers Normal.
        let (italic, oblique) = canonical_key.style_matches();

        // MEMORY FONTS FIRST (see `split_memory_matches`): a family
        // registered by name into the cache's in-memory table wins over
        // anything on disk, exactly as CSS says.
        let (mem_groups, disk_families, mem_fallbacks) =
            split_memory_matches(&font_families, memory_families, &canonical_key.request);

        let mut chain = if disk_families.is_empty() {
            FontFallbackChain::empty(&font_families)
        } else {
            let _span = crate::probe::Probe::span("font_chain_build");
            let mut trace = Vec::new();
            fc_cache.resolve_font_chain_with_scripts(
                &disk_families,
                weight,
                italic,
                oblique,
                scripts_hint,
                &mut trace,
            )
        };
        // With nothing installed, the resolver's last resort ranks every font
        // the cache holds by style alone, the faces held in memory included -
        // so an italic `sans-serif` came back as flora's bundled EB Garamond
        // italic. A memory font is not an installed font: where the disk
        // turned up memory fonts and nothing else for a family, the face
        // registered for that family goes first. (A family the disk found
        // nothing for gets its face at its place in the stack, below.)
        for group in &mut chain.css_fallbacks {
            let Some(own) = mem_fallbacks.iter().find(|g| g.css_name == group.css_name) else {
                continue;
            };
            if !group.fonts.is_empty() && group.fonts.iter().all(|m| fc_cache.is_memory_font(&m.id)) {
                let guessed = core::mem::take(&mut group.fonts);
                group.fonts = own.fonts.clone();
                // Only the family's faces of the slant asked for: CSS picks a
                // face by its style before its coverage, so upright text never
                // borrows a letter from the italic (Calmet UI's italic has the
                // 'é' its upright lacks - the next family draws that one).
                let same_slant = |m: &rust_fontconfig::FontMatch| {
                    fc_cache.get_metadata_by_id(&m.id).is_none_or(|p| {
                        (p.italic == PatternMatch::True) == is_italic
                            && (p.oblique == PatternMatch::True) == is_oblique
                    })
                };
                group.fonts.extend(guessed.into_iter().filter(|m| {
                    own.fonts.iter().all(|o| o.id != m.id) && same_slant(m)
                }));
            }
        }
        if !mem_groups.is_empty() {
            let mut merged = mem_groups;
            merged.append(&mut chain.css_fallbacks);
            chain.css_fallbacks = merged;
        }
        if !mem_fallbacks.is_empty() {
            place_fallback_tier_groups(
                &mut chain.css_fallbacks,
                mem_fallbacks,
                &font_families,
                &fc_cache.fallback_config(),
            );
        }

        // A family that produced no group matched NOTHING — record it (see
        // `ResolvedFontChains::unresolved_families`). Generics are exempt:
        // rust-fontconfig expands them itself, and a generic with no faces
        // is the empty-system case `ensure_chains_nonempty` handles, not an
        // authoring mistake.
        //
        // Whether the author MEETS the miss is another question. A family
        // that comes after one that matched only draws the characters the
        // first one lacks (flora's `'EB Garamond', Georgia, 'Times New
        // Roman', serif` has no Georgia on a phone, and the text is in EB
        // Garamond): it is recorded, and left out of the warning.
        let mut an_earlier_family_matched = false;
        for family in &font_families {
            let matched = chain
                .css_fallbacks
                .iter()
                .any(|g| g.css_name.eq_ignore_ascii_case(family) && !g.fonts.is_empty());
            if matched {
                an_earlier_family_matched = true;
            } else if !is_generic_family(family) {
                unresolved.insert(family.clone());
                if an_earlier_family_matched {
                    spare_families.insert(family.clone());
                } else {
                    unresolved_stacks
                        .entry(family.clone())
                        .or_insert_with(|| font_stack_text(&font_families));
                }
            }
        }

        // A variable face a family matched is drawn as its static instance at
        // the coordinates the request asks (macOS's SFNS.ttf for every bold
        // system face, and SF Pro Text below 17px), the default instance
        // included: shaping and the PDF never see a variable font. Done below,
        // for all the chains together (the instances are made in parallel).
        instance_requests.push((cache_key.clone(), canonical_key.request));

        chains.insert(cache_key, chain);
    }

    // The instances of all the chains' variable faces: the distinct ones made together, then each chain drawn
    // at them (the cache answers; same chains as when each was made in turn).
    prefetch_variable_instances(&chains, &instance_requests, fc_cache, settings);
    for (key, request) in &instance_requests {
        let Some(chain) = chains.get_mut(key) else {
            continue;
        };
        select_variable_instances(chain, request, fc_cache, settings);

        // Which face each family of the stack came to, under TEXTDBG.
        if settings.trace_text {
            for group in &chain.css_fallbacks {
                let faces: Vec<String> = group
                    .fonts
                    .iter()
                    .map(|m| {
                        fc_cache.get_metadata_by_id(&m.id).map_or_else(
                            || format!("{:?}", m.id),
                            |p| {
                                format!(
                                    "{}{}",
                                    p.name.or(p.family).unwrap_or_default(),
                                    if fc_cache.is_memory_font(&m.id) { " (memory)" } else { "" }
                                )
                            },
                        )
                    })
                    .collect();
                eprintln!("[TEXTDBG] CHAIN   {} -> {faces:?}", group.css_name);
            }
        }
    }

    // NOTE: FontRefs bypass fontconfig entirely — the shaping code checks
    // style.font_stack for FontStack::Ref and uses the font data directly.
    // No entries are inserted into `chains` for them.

    let mut out = ResolvedFontChains {
        chains,
        unresolved_families: unresolved,
        unresolved_stacks,
        spare_families,
        last_resort_chains: 0,
    };
    {
        let _span = crate::probe::Probe::span("font_chain_nonempty");
        ensure_chains_nonempty(&mut out, fc_cache);
    }
    if let Some(t0) = trace_t0 {
        eprintln!(
            "[paginate]   resolve_font_chains_with_memory_faces {:?}: {} chain(s), {} unresolved \
             family name(s), {} last-resort chain(s)",
            t0.elapsed(),
            out.chains.len(),
            out.unresolved_families.len(),
            out.last_resort_chains,
        );
    }
    report_unresolved_families(&out);
    out
}

/// The first `(pattern, id)` in the font cache, WITHOUT cloning the whole
/// database.
///
/// `FcFontCache::list()` allocates a `Vec<(FcPattern, FontId)>` and clones
/// every pattern in it — and each `FcPattern` owns several `String`s. Call
/// sites here only ever wanted `.first()`, so the entire font database was
/// being deep-copied to read one entry. heaptrack on a 3-page document
/// counted 717429 `String::clone` calls with `FcPattern::clone` /
/// `FcFontMetadata::clone` on the backtrace, retaining 2.3 MB.
///
/// rust-fontconfig documents `for_each_pattern` as "avoids the per-entry
/// clone that `list` incurs"; it has no early exit, so this keeps the first
/// hit and ignores the rest — one clone instead of N.
fn first_font_in_cache(fc_cache: &FcFontCache) -> Option<(rust_fontconfig::FcPattern, FontId)> {
    let mut first = None;
    fc_cache.for_each_pattern(|pattern, id| {
        if first.is_none() {
            first = Some((pattern.clone(), *id));
        }
    });
    first
}

/// The ONE last-resort rule: a chain that matched nothing at all gets the
/// first font in the cache as its `last_resort`, so text renders in SOME
/// font instead of measuring 0 (`LayoutError::InvalidTree`).
///
/// Both resolvers call this before returning, so no caller has to remember
/// to. The face goes on `FontFallbackChain::last_resort`, the tier
/// rust-fontconfig 5 reserves for exactly this - `resolve_codepoint` hands
/// it out tagged `LAST_RESORT_SOURCE`, so coverage decisions
/// (`crate::text3::cache::covering_font`) can tell "this font has the glyph"
/// from "nothing has it, draw something" - and `prune_chain_to_used_chars`
/// never touches that tier, so pruning cannot re-empty the chain.
///
/// azul does NOT populate `FcFallbackConfig::last_resort` for this: that
/// tier is resolved eagerly into EVERY chain and its faces are loaded with
/// the chain, whereas this only touches chains that came back empty.
///
/// Applied LIFT-SAFELY: the lifted (web) backend drops in-place mutations
/// made through `values_mut()` - the pushed `FontMatch` is silently lost,
/// same class as the cascade `From` mapped-collect drop - and mis-lifts the
/// `pattern.unicode_ranges.clone()` Vec-clone. So this rebuilds the map with
/// an explicit `for` loop and pushes a face with `Vec::new()` ranges (the
/// convention across this file for "no range restriction").
fn ensure_chains_nonempty(resolved: &mut ResolvedFontChains, fc_cache: &FcFontCache) {
    let Some((_pattern, fallback_id)) = first_font_in_cache(fc_cache) else {
        return;
    };
    let keys: Vec<FontChainKeyOrRef> = resolved.chains.keys().cloned().collect();
    let mut rebuilt: HashMap<FontChainKeyOrRef, FontFallbackChain> = HashMap::new();
    let mut last_resort = 0usize;
    for key in keys {
        if let Some(mut chain) = resolved.chains.remove(&key) {
            if chain.fonts().next().is_none() {
                // NOT SILENT: this chain matched nothing at all. Every such
                // chain gets the SAME arbitrary `fallback_id` — which is
                // precisely how N distinct font-families collapsed onto one
                // FontId. It still renders (a missing font must never be a
                // blank screen), but it is now counted and reported.
                last_resort += 1;
                if let FontChainKeyOrRef::Chain(k) = &key {
                    eprintln!(
                        "[azul][font] LAST-RESORT fallback for font stack {:?}: nothing in the \
                         stack matched, rendering in an arbitrary system font.",
                        k.font_families
                    );
                }
                chain.last_resort.push(rust_fontconfig::FontMatch {
                    id: fallback_id,
                    unicode_ranges: Vec::new(),
                    fallbacks: Vec::new(),
                });
            }
            rebuilt.insert(key, chain);
        }
    }
    resolved.chains = rebuilt;
    resolved.last_resort_chains = last_resort;
}

/// Convenience function that collects and resolves font chains in one call
///
/// # Arguments
/// * `styled_dom` - The styled DOM to extract font stacks from
/// * `fc_cache` - The fontconfig cache to resolve fonts against
/// * `platform` - The current platform for resolving system font types
///
/// # Returns
/// A `ResolvedFontChains` containing all resolved font chains
/// Collect font stacks, register embedded fonts, and resolve font chains
/// in a single pass over the DOM nodes. Replaces the old two-pass approach
/// where `register_embedded_fonts_from_styled_dom` + `collect_and_resolve_font_chains`
/// each independently scanned all nodes.
#[must_use]
pub fn collect_and_resolve_font_chains_with_registration<T: ParsedFontTrait>(
    styled_dom: &StyledDom,
    fc_cache: &FcFontCache,
    font_manager: &crate::text3::cache::FontManager<T>,
    platform: &azul_css::system::Platform,
) -> ResolvedFontChains {
    collect_and_resolve_font_chains_with_registration_in_viewport(
        styled_dom,
        fc_cache,
        font_manager,
        platform,
        PhysicalSize::new(0.0, 0.0),
    )
}

/// [`collect_and_resolve_font_chains_with_registration`] for text laid out in
/// `viewport` (the chains' optical sizes of `vw` / `vh` font sizes:
/// [`collect_font_stacks_from_styled_dom_in_viewport`]).
#[must_use]
pub fn collect_and_resolve_font_chains_with_registration_in_viewport<T: ParsedFontTrait>(
    styled_dom: &StyledDom,
    fc_cache: &FcFontCache,
    font_manager: &crate::text3::cache::FontManager<T>,
    platform: &azul_css::system::Platform,
    viewport: PhysicalSize,
) -> ResolvedFontChains {
    collect_and_resolve_font_chains_covering(
        styled_dom,
        fc_cache,
        font_manager,
        platform,
        viewport,
        &std::collections::BTreeSet::new(),
    )
}

/// [`collect_and_resolve_font_chains_with_registration_in_viewport`] whose chains cover the
/// characters `also` beside those of the DOM's text: what a window passes that keeps the
/// chains while the text changes (the characters its chains covered so far), so a character
/// that was on screen before is still covered when it comes back.
#[must_use]
pub fn collect_and_resolve_font_chains_covering<T: ParsedFontTrait>(
    styled_dom: &StyledDom,
    fc_cache: &FcFontCache,
    font_manager: &crate::text3::cache::FontManager<T>,
    platform: &azul_css::system::Platform,
    viewport: PhysicalSize,
    also: &std::collections::BTreeSet<char>,
) -> ResolvedFontChains {
    let collected = collect_font_stacks_from_styled_dom_in_viewport(styled_dom, platform, viewport);

    // Register embedded FontRefs (from the same scan, no second pass)
    for font_ref in collected.font_refs.values() {
        font_manager.register_embedded_font(font_ref);
    }
    await_system_fonts(font_manager, &collected, || {
        let mut used_chars = collect_used_codepoints_all(styled_dom);
        used_chars.extend(also.iter().copied());
        used_chars
    });
    resolve_collected_stacks_covering(
        &collected,
        fc_cache,
        font_manager,
        || scripts_present_in_styled_dom(styled_dom),
        || {
            let mut used_chars = collect_used_codepoints(styled_dom);
            used_chars.extend(also.iter().map(|c| u32::from(*c)));
            used_chars
        },
    )
}

/// The font chains of `stacks` for text that holds `chars`, resolved exactly as
/// [`collect_and_resolve_font_chains_covering`] resolves the stacks of a DOM's
/// text: a stack that the text of the page furniture (the header, the footer,
/// the page numbers) names gets the chain the same stack has in the document.
#[must_use]
pub(crate) fn resolve_font_stacks_covering<T: ParsedFontTrait>(
    stacks: Vec<Vec<FontSelector>>,
    chars: &std::collections::BTreeSet<char>,
    fc_cache: &FcFontCache,
    font_manager: &crate::text3::cache::FontManager<T>,
) -> ResolvedFontChains {
    let collected = CollectedFontStacks {
        font_stacks: stacks,
        hash_to_index: HashMap::new(),
        font_refs: HashMap::new(),
    };
    await_system_fonts(font_manager, &collected, || chars.clone());
    resolve_collected_stacks_covering(
        &collected,
        fc_cache,
        font_manager,
        || scripts_present_in_chars(chars.iter().copied()),
        || {
            chars
                .iter()
                .map(|c| u32::from(*c))
                .filter(|cp| *cp >= 0x80)
                .collect()
        },
    )
}

/// The chain resolution both [`collect_and_resolve_font_chains_covering`] (the
/// stacks of a DOM) and [`resolve_font_stacks_covering`] (given stacks) end in.
///
/// What the text holds is asked for by closure: `scripts` the fallback scripts it
/// is set in and `prune_chars` the characters from U+0080 on (and those the
/// caller keeps covered) the resolver trims its chains to.
fn resolve_collected_stacks_covering<T: ParsedFontTrait>(
    collected: &CollectedFontStacks,
    fc_cache: &FcFontCache,
    font_manager: &crate::text3::cache::FontManager<T>,
    scripts: impl FnOnce() -> Vec<UnicodeRange>,
    prune_chars: impl FnOnce() -> std::collections::BTreeSet<u32>,
) -> ResolvedFontChains {
    // The faces the app registered while it runs match by family like the
    // manager's own (`text3::fontreg`), put into this cache first.
    let memory_families = {
        let _span = crate::probe::Probe::span("font_chain_memory_faces");
        font_manager
            .registered_fonts
            .with_runtime_faces(&font_manager.memory_families, fc_cache)
    };

    // The resolver over the window's snapshot of the registry's cache: the one every layout takes.
    let scripts = {
        let _span = crate::probe::Probe::span("font_chain_scripts");
        scripts()
    };
    let mut resolved = resolve_font_chains_with_memory_faces(
        collected,
        fc_cache,
        Some(&scripts),
        &memory_families,
        &font_manager.settings,
    );

    let used_chars = {
        let _span = crate::probe::Probe::span("font_chain_used_chars");
        prune_chars()
    };
    {
        let _span = crate::probe::Probe::span("font_chain_prune");
        for chain in resolved.chains.values_mut() {
            prune_chain_to_used_chars(chain, &used_chars);
        }
    }
    // AFTER the prune (the prune keeps faces for the chars the DOM uses; this
    // adds faces for the chars nothing in the chain covers — Hebrew, Thai,
    // anything outside the seven `scripts_present_in_styled_dom` blocks).
    let used_chars: std::collections::BTreeSet<char> = used_chars
        .iter()
        .filter_map(|cp| char::from_u32(*cp))
        .collect();
    {
        let _span = crate::probe::Probe::span("font_chain_extend");
        extend_chains_to_cover(&mut resolved, &used_chars, fc_cache);
    }
    // No last-resort step here: the resolver already applied
    // `ensure_chains_nonempty`, and the face it added sits on
    // `last_resort`, which the prune above never touches.
    resolved
}

/// Give every chain a face for each of the DOM's codepoints it cannot draw.
///
/// The resolver leaves gaps. It attaches script fallbacks only for the
/// blocks `scripts_present_in_styled_dom` reports (and prunes the chain to
/// the characters of the text), so a codepoint outside those scripts that no
/// listed family covers is a miss for the shaper's .notdef - Hebrew or Thai
/// in a Latin `sans-serif` stack, on a machine whose sans list has no such
/// face. [`faces_covering`] runs the script-aware lookup for exactly the
/// chars left uncovered and what it finds is appended as one more
/// unicode-fallback group; the steady state for a document in a script its
/// stack covers is no work at all.
///
/// Coverage is judged by [`covering_font`], which does NOT count the
/// last-resort face: that face is there so SOMETHING draws, not because it
/// has the glyph. Whitespace, controls and default-ignorables are not asked
/// for (see `needs_own_glyph`); a face's coverage is judged by the
/// `unicode_ranges` its match carries, since nothing is loaded yet at this
/// point. Under rust-fontconfig 5 those ranges are the font's exact cmap
/// segments - OS/2's `ulUnicodeRange` is no longer consulted, and the block
/// probes that used to round a single glyph up to its whole Unicode block
/// are gone.
fn extend_chains_to_cover(
    resolved: &mut ResolvedFontChains,
    used_chars: &std::collections::BTreeSet<char>,
    fc_cache: &FcFontCache,
) {
    use crate::text3::cache::{
        append_coverage_faces, covering_font, faces_covering, needs_own_glyph,
    };

    let wanted: Vec<char> = used_chars
        .iter()
        .copied()
        .filter(|c| needs_own_glyph(*c))
        .collect();
    if wanted.is_empty() {
        return;
    }
    for (key, chain) in &mut resolved.chains {
        let FontChainKeyOrRef::Chain(key) = key else {
            continue;
        };
        // Apart from the lookup's own spans (`faces_covering`): the question of each wanted character to each face of the chain.
        let uncovered: std::collections::BTreeSet<char> = {
            let _span = crate::probe::Probe::span("font_chain_extend_uncovered");
            wanted
                .iter()
                .copied()
                .filter(|c| covering_font(chain, *c).is_none())
                .collect()
        };
        if uncovered.is_empty() {
            continue;
        }
        let added = faces_covering(key, chain, uncovered, fc_cache, &|_, _| None);
        append_coverage_faces(chain, added);
    }
}

/// Log every family the resolver could not match, ONCE per process per
/// family name.
///
/// This is the diagnostic that was missing. Before this, a stylesheet
/// asking for `font-family: Arial` on a box with no Arial installed got a
/// system fallback and said nothing — so eight different families rendering
/// identically looked like correct behaviour to every test we had.
fn report_unresolved_families(resolved: &ResolvedFontChains) {
    use core::hash::{Hash, Hasher};

    for family in &resolved.unresolved_families {
        let stack = resolved.unresolved_stacks.get(family);
        // Only ever a later alternative of a stack that has its text in
        // another family: nothing the author would meet.
        if stack.is_none() && resolved.spare_families.contains(family) {
            continue;
        }
        let mut key = std::collections::hash_map::DefaultHasher::new();
        "unresolved font-family".hash(&mut key);
        family.hash(&mut key);
        // Through the diagnostics sink, like every other azul warning:
        // `eprintln!` PANICS when stderr has gone away (piping a running
        // app into `head` is enough), and a bare print is invisible to the
        // ring, so nothing could assert that a missing family was reported.
        // Once per family: the sink remembers the keys it printed, bounded
        // (`azul_core::diagnostics::emit_once`), and forgets them with its ring.
        azul_core::diagnostics::emit_once(key.finish(), || {
            let asked_in = stack.map_or_else(String::new, |stack| {
                alloc::format!(" (asked in `font-family: {stack}`, and no family before it there matched)")
            });
            alloc::format!(
                "[azul][font] UNRESOLVED font-family {family:?}{asked_in}: no font file and no \
                 registered in-memory font matches this family. Text that asks for it renders in \
                 a FALLBACK font. Register it with FontManager::register_named_font(), or install \
                 it."
            )
        });
    }
}

/// A font stack as a `font-family` value reads: the names that hold a space in single quotes.
fn font_stack_text(families: &[String]) -> String {
    families
        .iter()
        .map(|family| {
            if family.contains(' ') {
                alloc::format!("'{family}'")
            } else {
                family.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Legacy wrapper: collect + resolve without registration. Kept for
/// backward compatibility; defaults to the full 7-script unicode
/// fallback set.
#[must_use]
pub fn collect_and_resolve_font_chains(
    styled_dom: &StyledDom,
    fc_cache: &FcFontCache,
    platform: &azul_css::system::Platform,
) -> ResolvedFontChains {
    let collected = collect_font_stacks_from_styled_dom(styled_dom, platform);
    resolve_font_chains(&collected, fc_cache, None)
}

/// Legacy wrapper: register only. Prefer `collect_and_resolve_font_chains_with_registration`.
pub fn register_embedded_fonts_from_styled_dom<T: ParsedFontTrait>(
    styled_dom: &StyledDom,
    font_manager: &crate::text3::cache::FontManager<T>,
    platform: &azul_css::system::Platform,
) {
    let collected = collect_font_stacks_from_styled_dom(styled_dom, platform);
    for font_ref in collected.font_refs.values() {
        font_manager.register_embedded_font(font_ref);
    }
}

// Font Loading Functions

use std::collections::HashSet;

use rust_fontconfig::FontId;

/// Extract all unique `FontIds` from resolved font chains
///
/// This function collects all `FontIds` that are referenced in the font chains,
/// which represents the complete set of fonts that may be needed for rendering.
#[must_use]
pub fn collect_font_ids_from_chains(chains: &ResolvedFontChains) -> HashSet<FontId> {
    let mut font_ids = HashSet::new();

    // M12.7: hashbrown's RawIterRange (the .values() iterator below) mis-lifts
    // to wasm and loops forever on an empty map; is_empty() is len-based, so
    // bail out before iterating when there are no chains (web bare-body case).
    if chains.chains.is_empty() {
        return font_ids;
    }

    for chain in chains.chains.values() {
        // Every tier: css groups (+ their script fonts), unicode fallbacks,
        // last resort. `fonts()` dedups within a chain; the set dedups across.
        for font in chain.fonts() {
            font_ids.insert(font.id);
        }
    }

    font_ids
}

/// Compute which fonts need to be loaded (diff with already loaded fonts)
///
/// # Arguments
/// * `required_fonts` - Set of `FontIds` that are needed
/// * `already_loaded` - Set of `FontIds` that are already loaded
///
/// # Returns
/// Set of `FontIds` that need to be loaded
#[allow(clippy::implicit_hasher)] // internal helper; only ever called with the default-hasher HashMap/HashSet
#[must_use]
pub fn compute_fonts_to_load(
    required_fonts: &HashSet<FontId>,
    already_loaded: &HashSet<FontId>,
) -> HashSet<FontId> {
    // M12.7: `.difference()` drives hashbrown's RawIterRange, which mis-lifts
    // to wasm and loops on an empty map. Nothing required → nothing to load.
    if required_fonts.is_empty() {
        return HashSet::new();
    }
    required_fonts.difference(already_loaded).copied().collect()
}

/// Result of loading fonts
#[derive(Debug)]
pub struct FontLoadResult<T> {
    /// Successfully loaded fonts
    pub loaded: HashMap<FontId, T>,
    /// `FontIds` that failed to load, with error messages
    pub failed: Vec<(FontId, String)>,
}

/// Load fonts from disk using the provided loader function
///
/// This is a generic function that works with any font loading implementation.
/// The `load_fn` parameter should be a function that takes font bytes and an index,
/// and returns a parsed font or an error.
///
/// # Arguments
/// * `font_ids` - Set of `FontIds` to load
/// * `fc_cache` - The fontconfig cache to get font paths from
/// * `load_fn` - Function to load and parse font bytes
///
/// # Returns
/// A `FontLoadResult` containing successfully loaded fonts and any failures
#[allow(clippy::implicit_hasher)] // internal helper; only ever called with the default-hasher
                                  // HashMap/HashSet
pub fn load_fonts_from_disk<T, F>(
    font_ids: &HashSet<FontId>,
    fc_cache: &FcFontCache,
    load_fn: F,
) -> FontLoadResult<T>
where
    // Bytes come in as `Arc<FontBytes>` so the loader can retain
    // them cheaply (one `Arc::clone` per retained copy). On disk the
    // backing is an mmap, so untouched glyf/CFF pages don't count
    // toward RSS — the layout shaper only faults in pages it reads.
    F: Fn(
        std::sync::Arc<rust_fontconfig::FontBytes>,
        usize,
    ) -> Result<T, crate::text3::cache::LayoutError>,
{
    let mut loaded = HashMap::new();
    let mut failed = Vec::new();

    for font_id in font_ids {
        // Get font bytes from fc_cache as a shared mmap. Faces backed
        // by the same .ttc all observe the same `Arc<FontBytes>` via
        // rust_fontconfig's `shared_bytes` dedup. A face registered at
        // runtime is in the cache under its id (`RegisteredFonts::ensure_in`), which hands out
        // the registry's own allocation of its bytes (rust-fontconfig 5.1).
        let Some(font_bytes) = fc_cache.get_font_bytes(font_id) else {
            failed.push((
                *font_id,
                format!("Could not get font bytes for {font_id:?}"),
            ));
            continue;
        };

        // Get font index (for font collections like .ttc files); a runtime
        // face is index 0 (`RegisteredFonts::ensure_in`).
        let font_index = fc_cache
            .get_font_by_id(font_id)
            .map_or(0, |source| match source {
                rust_fontconfig::OwnedFontSource::Disk(path) => path.font_index,
                rust_fontconfig::OwnedFontSource::Memory(font) => font.font_index,
            });

        // Load the font using the provided function
        match load_fn(font_bytes, font_index) {
            Ok(font) => {
                loaded.insert(*font_id, font);
            }
            Err(e) => {
                failed.push((*font_id, format!("Failed to parse font {font_id:?}: {e:?}")));
            }
        }
    }

    FontLoadResult { loaded, failed }
}

/// Convenience function to load all required fonts for a styled DOM
///
/// This function:
/// 1. Collects all font stacks from the DOM
/// 2. Resolves them to font chains
/// 3. Extracts all required `FontIds`
/// 4. Computes which fonts need to be loaded (diff with already loaded)
/// 5. Loads the missing fonts
///
/// # Arguments
/// * `styled_dom` - The styled DOM to extract font requirements from
/// * `fc_cache` - The fontconfig cache
/// * `already_loaded` - Set of `FontIds` that are already loaded
/// * `load_fn` - Function to load and parse font bytes
/// * `platform` - The current platform for resolving system font types
///
/// # Returns
/// A tuple of (`ResolvedFontChains`, `FontLoadResult`)
#[allow(clippy::implicit_hasher)] // internal helper; only ever called with the default-hasher
                                  // HashMap/HashSet
pub fn resolve_and_load_fonts<T, F>(
    styled_dom: &StyledDom,
    fc_cache: &FcFontCache,
    already_loaded: &HashSet<FontId>,
    load_fn: F,
    platform: &azul_css::system::Platform,
) -> (ResolvedFontChains, FontLoadResult<T>)
where
    F: Fn(
        std::sync::Arc<rust_fontconfig::FontBytes>,
        usize,
    ) -> Result<T, crate::text3::cache::LayoutError>,
{
    // Step 1-2: Collect and resolve font chains
    let chains = collect_and_resolve_font_chains(styled_dom, fc_cache, platform);

    // Step 3: Extract all required FontIds
    let required_fonts = collect_font_ids_from_chains(&chains);

    // Step 4: Compute diff
    let fonts_to_load = compute_fonts_to_load(&required_fonts, already_loaded);

    // Step 5: Load missing fonts
    let load_result = load_fonts_from_disk(&fonts_to_load, fc_cache, load_fn);

    (chains, load_result)
}

// ============================================================================
// Scrollbar Style Getters
// ============================================================================

use azul_css::props::style::scrollbar::{
    LayoutScrollbarWidth, ScrollbarVisibilityMode, StyleScrollbarColor,
};

/// Computed scrollbar style for a node.
///
/// All visual defaults (colors, width) come from the UA CSS conditional rules
/// in `core/src/ua_css.rs` — individual `CssPropertyWithConditions` entries for
/// `scrollbar-color` and `scrollbar-width`, keyed on `@os` / `@theme`.
///
/// Overlay behaviour (fade timing, visibility, clip) is derived from the
/// resolved `scrollbar-width` mode:
///   - `thin`  → overlay:  fade 500/200 ms, `WhenScrolling`, clip = true
///   - `auto`  → classic:  no fade, `Always`, clip = false
///   - `none`  → hidden:   no fade, `Always`, clip = false
///
/// Per-node CSS overrides (in priority order):
///   1. `-azul-scrollbar-style`  (full `ScrollbarInfo` override)
///   2. `scrollbar-width`        (overrides width + overlay mode)
///   3. `scrollbar-color`        (overrides thumb / track colours)
#[derive(Copy, Debug, Clone)]
pub struct ComputedScrollbarStyle {
    /// The scrollbar width mode (auto/thin/none)
    pub width_mode: LayoutScrollbarWidth,
    /// Visual width in pixels — used for rendering track + thumb.
    /// Non-zero even for overlay scrollbars.
    pub visual_width_px: f32,
    /// Reserve width in pixels — layout space subtracted from content area.
    /// 0 for overlay scrollbars, equal to `visual_width_px` for legacy.
    pub reserve_width_px: f32,
    /// Thumb color
    pub thumb_color: ColorU,
    /// Track color
    pub track_color: ColorU,
    /// Button color (for scroll arrows)
    pub button_color: ColorU,
    /// Corner color (where scrollbars meet)
    pub corner_color: ColorU,
    /// Whether to clip the scrollbar to the container's border-radius
    pub clip_to_container_border: bool,
    /// Delay in ms before scrollbar starts fading out (0 = never fade)
    pub fade_delay_ms: u32,
    /// Duration of fade-out animation in ms (0 = instant)
    pub fade_duration_ms: u32,
    /// Scrollbar visibility mode (always / when-scrolling / auto)
    pub visibility: ScrollbarVisibilityMode,
    /// Whether to show top/bottom (or left/right) arrow buttons.
    /// When false, the track spans the entire scrollbar length.
    pub show_scroll_buttons: bool,
    /// Size of each arrow button in px (square: width = height).
    /// Only used when `show_scroll_buttons == true`.
    pub scroll_button_size_px: f32,
    /// How wide the HANDLE is, in logical px. `None` = fill the groove.
    /// Breeze centres a 6px handle in a 21px groove; deriving the handle from
    /// the groove made every azul scrollbar a fat pill next to a native one.
    pub handle_width_px: Option<f32>,
    /// The handle's corner radius in logical px. `None` = half the handle
    /// width (a capsule).
    pub handle_radius_px: Option<f32>,
    /// Whether to show the corner rect where V and H scrollbars meet.
    pub show_corner_rect: bool,
    /// Thumb color when hovered (None = use `thumb_color`)
    pub thumb_color_hover: Option<ColorU>,
    /// Thumb color when pressed/active (None = use `thumb_color`)
    pub thumb_color_active: Option<ColorU>,
    /// Track color when hovered (None = use `track_color`)
    pub track_color_hover: Option<ColorU>,
    /// Visual width when hovered (None = use `visual_width_px`)
    pub visual_width_px_hover: Option<f32>,
    /// Visual width when pressed (None = use `visual_width_px`)
    pub visual_width_px_active: Option<f32>,
}

impl Default for ComputedScrollbarStyle {
    fn default() -> Self {
        // Evaluate UA CSS rules with a default context (no OS info).
        // Picks the unconditional fallback: classic light, auto width.
        let ctx = azul_css::dynamic_selector::DynamicSelectorContext::default();
        let ua = azul_core::ua_css::evaluate_ua_scrollbar_css(&ctx);
        Self::from_ua_resolved(&ua)
    }
}

impl ComputedScrollbarStyle {
    /// Build from resolved UA scrollbar CSS properties.
    ///
    /// Each property is read individually from the resolved UA CSS.
    fn from_ua_resolved(ua: &azul_core::ua_css::ResolvedUaScrollbar) -> Self {
        let width_mode = ua.width;
        let visibility = ua.visibility;
        let fade_delay_ms = ua.fade_delay.ms;
        let fade_duration_ms = ua.fade_duration.ms;

        let visual_width_px = match width_mode {
            LayoutScrollbarWidth::Thin => SCROLLBAR_WIDTH_THIN,
            LayoutScrollbarWidth::Auto => SCROLLBAR_WIDTH_AUTO,
            LayoutScrollbarWidth::None => 0.0,
        };

        // Overlay scrollbars don't reserve layout space and hide buttons / corner.
        let is_overlay = visibility == ScrollbarVisibilityMode::WhenScrolling;
        let reserve_width_px = if is_overlay { 0.0 } else { visual_width_px };
        let show_scroll_buttons = !is_overlay;
        let scroll_button_size_px = if is_overlay { 0.0 } else { visual_width_px };
        let show_corner_rect = !is_overlay;

        let (thumb_color, track_color) = match ua.color {
            StyleScrollbarColor::Custom(c) => (c.thumb, c.track),
            StyleScrollbarColor::Auto => (ColorU::TRANSPARENT, ColorU::TRANSPARENT),
        };

        // Compute hover / active variants:
        // Hover: lighten thumb, widen by +SCROLLBAR_HOVER_EXPAND_PX
        // Active: darken thumb, widen by +SCROLLBAR_HOVER_EXPAND_PX
        let thumb_hover = ColorU {
            r: thumb_color.r.saturating_add(THUMB_HOVER_LIGHTEN),
            g: thumb_color.g.saturating_add(THUMB_HOVER_LIGHTEN),
            b: thumb_color.b.saturating_add(THUMB_HOVER_LIGHTEN),
            a: thumb_color.a.saturating_add(THUMB_HOVER_ALPHA_ADD),
        };
        let thumb_active = ColorU {
            r: thumb_color.r.saturating_sub(THUMB_ACTIVE_DARKEN),
            g: thumb_color.g.saturating_sub(THUMB_ACTIVE_DARKEN),
            b: thumb_color.b.saturating_sub(THUMB_ACTIVE_DARKEN),
            a: 255,
        };
        let track_hover = ColorU {
            r: track_color.r,
            g: track_color.g,
            b: track_color.b,
            a: track_color.a.saturating_add(THUMB_HOVER_ALPHA_ADD),
        };
        let hover_width = visual_width_px + SCROLLBAR_HOVER_EXPAND_PX;
        let active_width = visual_width_px + SCROLLBAR_HOVER_EXPAND_PX;

        Self {
            // The UA sheet has no handle geometry to state; the platform fills
            // these in below, and `None` keeps the renderer's derived default.
            handle_width_px: None,
            handle_radius_px: None,
            width_mode,
            visual_width_px,
            reserve_width_px,
            thumb_color,
            track_color,
            button_color: ColorU::TRANSPARENT,
            corner_color: ColorU::TRANSPARENT,
            clip_to_container_border: is_overlay,
            fade_delay_ms,
            fade_duration_ms,
            visibility,
            show_scroll_buttons,
            scroll_button_size_px,
            show_corner_rect,
            thumb_color_hover: Some(thumb_hover),
            thumb_color_active: Some(thumb_active),
            track_color_hover: Some(track_hover),
            visual_width_px_hover: Some(hover_width),
            visual_width_px_active: Some(active_width),
        }
    }
}

/// What the system's scrollbar adds to the style every node starts from
/// ([`get_scrollbar_style`]): its thumb and track colours, its handle width and
/// radius. `None` without a system scrollbar.
type ScrollbarBaseKey = Option<(Option<ColorU>, Option<ColorU>, Option<f32>, Option<f32>)>;

/// The scrollbar style of a node without scrollbar CSS of its own, for the
/// context and the system scrollbar it was last made for (compared by value on
/// every ask): made once per layout pass and kept in the pass's memo
/// (`PassMemo::scrollbar_base`), which is dropped with the pass. It was a
/// thread-local once, shared by every window that laid out on the thread.
#[derive(Debug, Default)]
pub struct ScrollbarBaseMemo {
    entry: core::cell::RefCell<
        Option<(
            azul_css::dynamic_selector::DynamicSelectorContext,
            ScrollbarBaseKey,
            ComputedScrollbarStyle,
        )>,
    >,
}

impl ScrollbarBaseMemo {
    /// The kept style when it was made for this context and this system scrollbar, else the
    /// one `make` builds (kept from then on).
    fn get_or_make(
        &self,
        ctx: &azul_css::dynamic_selector::DynamicSelectorContext,
        sys_key: ScrollbarBaseKey,
        make: impl FnOnce() -> ComputedScrollbarStyle,
    ) -> ComputedScrollbarStyle {
        let mut memo = self.entry.borrow_mut();
        let kept = match &*memo {
            Some((memo_ctx, memo_sys, kept)) if memo_ctx == ctx && *memo_sys == sys_key => {
                Some(*kept)
            }
            _ => None,
        };
        if let Some(kept) = kept {
            kept
        } else {
            let made = make();
            *memo = Some((ctx.clone(), sys_key, made));
            made
        }
    }
}

/// How often [`get_scrollbar_style`] was asked, and how often it made the
/// node-independent part of its answer, on this thread
/// (`audit_tests::a3_solver`: once per context, not once per node).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static SCROLLBAR_STYLE_ASKS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    pub(crate) static SCROLLBAR_BASE_BUILDS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Get the computed scrollbar style for a node.
///
/// Resolution order (later wins):
///   1. UA scrollbar CSS (`CssPropertyWithConditions` in `ua_css.rs`, evaluated via `@os` /
///      `@theme` conditions)
///   2. CSS `-azul-scrollbar-style` (full `ScrollbarInfo` customisation)
///   3. CSS `scrollbar-width`  (overrides width only)
///   4. CSS `scrollbar-color`  (overrides thumb / track colours)
///   5. CSS `-azul-scrollbar-visibility` (overrides visibility + clip)
///   6. CSS `-azul-scrollbar-fade-delay` (overrides fade delay)
///   7. CSS `-azul-scrollbar-fade-duration` (overrides fade duration)
///
/// When `system_style` is `None`, falls back to the unconditional UA rule
/// (classic light scrollbar).
#[must_use]
pub fn get_scrollbar_style(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    system_style: Option<&azul_css::system::SystemStyle>,
) -> ComputedScrollbarStyle {
    get_scrollbar_style_with(None, styled_dom, node_id, node_state, system_style, false)
}

/// [`get_scrollbar_style`] with the memo of the part of the answer that reads
/// no node (`base`: the pass's, [`ScrollbarBaseMemo`]); without one that part
/// is made for every ask.
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
#[must_use]
pub fn get_scrollbar_style_with(
    base: Option<&ScrollbarBaseMemo>,
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    system_style: Option<&azul_css::system::SystemStyle>,
    // Print, once, which OS the UA cascade resolved against (`SolverSettings::dump_scrollbar_os`).
    dump_os: bool,
) -> ComputedScrollbarStyle {
    #[cfg(test)]
    SCROLLBAR_STYLE_ASKS.with(|n| n.set(n.get() + 1));
    let node_data = &styled_dom.node_data.as_container()[node_id];

    // Step 1: Evaluate UA scrollbar CSS using the DynamicSelector system —
    // against the context the DOM was CASCADED under (it carries the
    // window's own theme, viewport and OS), so the scrollbar follows an
    // in-app theme switch like everything else does. A DOM no window has
    // adopted yet falls back to a system-style-only context.
    //
    // Borrowed where the DOM has one: the context was cloned here (its
    // language, container name, theme chain and system colours are heap
    // values) for every node of every layout pass that asked.
    let fallback_ctx;
    let ctx: &azul_css::dynamic_selector::DynamicSelectorContext = if let Some(cascaded) = styled_dom
        .get_css_property_cache()
        .dynamic_context
        .as_deref() { cascaded } else {
        fallback_ctx = system_style.map_or_else(
            azul_css::dynamic_selector::DynamicSelectorContext::default,
            azul_css::dynamic_selector::DynamicSelectorContext::from_system_style,
        );
        &fallback_ctx
    };
    // `SolverSettings::dump_scrollbar_os` (`AZ_DUMP_SCROLLBAR_OS`) prints, once, which OS the UA cascade actually
    // resolved against. `DynamicSelectorContext::default()` carries
    // `OsCondition::Any`, which matches NO `@os(...)` arm — so a window built
    // from `SystemStyle::default()` silently takes every fallback branch and
    // there is no way to tell from the rendering alone whether you are looking
    // at "the platform's scrollbars" or "the fallback that happens to render".
    #[cfg(feature = "std")]
    if dump_os {
        // Once: the sink remembers the key it printed.
        azul_core::diagnostics::emit_once(0x5c20_11ba_a205_0001, || {
            alloc::format!(
                "[azul][scrollbar] system_style={} os={:?} visibility={:?} width={:?}",
                if system_style.is_some() {
                    "Some"
                } else {
                    "NONE"
                },
                ctx.os,
                azul_core::ua_css::evaluate_ua_scrollbar_css(ctx).visibility,
                azul_core::ua_css::evaluate_ua_scrollbar_css(ctx).width,
            )
        });
    }
    // What follows up to the fast path reads the context and the system's
    // scrollbar and nothing of the node: the answer for every node without
    // scrollbar CSS of its own (99% of them). It is made once per context and
    // system scrollbar and kept (`ScrollbarBaseMemo`, keyed by their VALUES, so a
    // theme switch or another window's context makes it anew); it was made for
    // every node of every layout pass.
    //
    // The shape of the desktop's bar is right in either mode, its colours in the
    // desktop's own only: in a window that is dark on a light desktop the UA
    // sheet's colours for the mode stay, as `system:` colours do
    // (`SystemStyle::colors_for_theme`).
    let sys_key: ScrollbarBaseKey = system_style.and_then(|s| {
        let bar = s.scrollbar.as_deref()?;
        let (thumb, track) =
            if s.mode == ctx.mode { (bar.thumb_color, bar.track_color) } else { (None, None) };
        Some((thumb, track, bar.handle_width, bar.handle_radius))
    });
    let build_base = || {
    #[cfg(test)]
    SCROLLBAR_BASE_BUILDS.with(|n| n.set(n.get() + 1));
    let ua = azul_core::ua_css::evaluate_ua_scrollbar_css(ctx);
    let mut result = ComputedScrollbarStyle::from_ua_resolved(&ua);

    // `scrollbar-color: auto` means "the platform's own scrollbar colours",
    // and `from_ua_resolved` can only answer TRANSPARENT for it — it has no
    // system style to ask. So an app that sets no scrollbar CSS (almost all of
    // them) drew a fully transparent thumb on a fully transparent track: an
    // invisible scrollbar that only "appears" where a hover/active variant
    // happens to add alpha. `SystemStyle::scrollbar` has carried the right
    // colours the whole time (Breeze/Adwaita/Aqua/Windows presets, or whatever
    // discovery read off the desktop) and nothing consumed them.
    //
    // Applied BEFORE the author-CSS steps below, so an explicit
    // `::-webkit-scrollbar-thumb { background: … }` still wins.
    // The UA sheet carries GENERIC constants (`@theme dark { scrollbar-color:
    // #646464 #2d2d2d }`), which it emits as a `Custom` value — so gating this
    // on `Auto` meant the UA fallback silently beat the real desktop palette
    // on every themed platform, and a detected KDE/GNOME scrollbar never
    // reached the screen. A detected palette outranks a hardcoded UA constant;
    // AUTHOR css still wins, because it is applied in the steps below.
    {
        if let Some((thumb, track, handle_width, handle_radius)) = sys_key {
            if let Some(thumb) = thumb {
                result.thumb_color = thumb;
            }
            if let Some(track) = track {
                result.track_color = track;
            }
            // The buttons and the corner are part of the track furniture.
            result.button_color = result.track_color;
            result.corner_color = result.track_color;
            // The platform's HANDLE geometry — a Breeze handle is 6px in a
            // 21px groove, not a pill filling the track.
            if handle_width.is_some() {
                result.handle_width_px = handle_width;
            }
            if handle_radius.is_some() {
                result.handle_radius_px = handle_radius;
            }
        }
    }
    result
    };
    let result = base.map_or_else(build_base, |memo| memo.get_or_make(ctx, sys_key, build_base));

    // FAST PATH: 99% of nodes have no scrollbar CSS. Bail before walking 8 × cascade.
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            if !cc.has_scrollbar_css(node_id.index()) {
                return result;
            }
        }
    }
    let mut result = result;
    // Who says the colour of which part: the ends of a bar and its corner go with the track (below).
    let (mut track_is_the_apps, mut ends_say_theirs, mut corner_says_its) = (false, false, false);

    // Step 2: Check individual scrollbar part backgrounds. A part is a
    // background layer, so `system:<slot>` arrives as a `SystemColor` layer
    // (or a token) and is resolved against the context the UA pass above
    // evaluated - the cascade's own, when the DOM has one.
    let part_color = |part: &azul_css::props::style::background::StyleBackgroundContent| {
        extract_color_from_background(&part.clone().resolve_system_colors(Some(ctx)))
    };
    if let Some(track) = styled_dom
        .css_property_cache
        .ptr
        .get_scrollbar_track(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
    {
        result.track_color = part_color(track);
        track_is_the_apps = true;
    }
    if let Some(thumb) = styled_dom
        .css_property_cache
        .ptr
        .get_scrollbar_thumb(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
    {
        result.thumb_color = part_color(thumb);
    }
    if let Some(button) = styled_dom
        .css_property_cache
        .ptr
        .get_scrollbar_button(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
    {
        result.button_color = part_color(button);
        ends_say_theirs = true;
    }
    if let Some(corner) = styled_dom
        .css_property_cache
        .ptr
        .get_scrollbar_corner(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
    {
        result.corner_color = part_color(corner);
        corner_says_its = true;
    }

    // Step 3: Check for scrollbar-width (overrides width only, not overlay)
    if let Some(scrollbar_width) = styled_dom
        .css_property_cache
        .ptr
        .get_scrollbar_width(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
    {
        result.width_mode = *scrollbar_width;
        let w = match scrollbar_width {
            LayoutScrollbarWidth::Auto => SCROLLBAR_WIDTH_AUTO,
            LayoutScrollbarWidth::Thin => SCROLLBAR_WIDTH_THIN,
            LayoutScrollbarWidth::None => 0.0,
        };
        result.visual_width_px = w;
        if result.visibility != ScrollbarVisibilityMode::WhenScrolling {
            result.reserve_width_px = w;
        }
    }

    // Step 4: Check for scrollbar-color (overrides thumb/track colors)
    if let Some(scrollbar_color) = styled_dom
        .css_property_cache
        .ptr
        .get_scrollbar_color(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
    {
        // `system:` keywords resolve against the same context as the parts.
        match (*scrollbar_color).resolve_system_colors(Some(ctx)) {
            StyleScrollbarColor::Auto => { /* keep */ }
            StyleScrollbarColor::Custom(custom) => {
                result.thumb_color = custom.thumb;
                result.track_color = custom.track;
                track_is_the_apps = true;
            }
        }
    }
    // The square ends and the corner are the track's furniture, here as where the system gives its colours: with
    // the system's light track left on them, a dark bar had a white square at both ends.
    if track_is_the_apps {
        if !ends_say_theirs && result.button_color.a > 0 {
            result.button_color = result.track_color;
        }
        if !corner_says_its && result.corner_color.a > 0 {
            result.corner_color = result.track_color;
        }
    }

    // Step 5: Check for -azul-scrollbar-visibility
    if let Some(vis) = styled_dom
        .css_property_cache
        .ptr
        .get_scrollbar_visibility(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
    {
        result.visibility = *vis;
        result.clip_to_container_border = *vis == ScrollbarVisibilityMode::WhenScrolling;
        // Overlay mode: no reserved layout space, hide buttons and corner
        let is_overlay = *vis == ScrollbarVisibilityMode::WhenScrolling;
        if is_overlay {
            result.reserve_width_px = 0.0;
            result.show_scroll_buttons = false;
            result.scroll_button_size_px = 0.0;
            result.show_corner_rect = false;
        } else {
            result.reserve_width_px = result.visual_width_px;
        }
    }

    // Step 6: Check for -azul-scrollbar-fade-delay
    if let Some(delay) = styled_dom
        .css_property_cache
        .ptr
        .get_scrollbar_fade_delay(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
    {
        result.fade_delay_ms = delay.ms;
    }

    // Step 7: Check for -azul-scrollbar-fade-duration
    if let Some(dur) = styled_dom
        .css_property_cache
        .ptr
        .get_scrollbar_fade_duration(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
    {
        result.fade_duration_ms = dur.ms;
    }

    result
}

/// Cached wrapper for [`get_scrollbar_style`] that reuses the
/// memo stored on `LayoutContext`.
///
/// The underlying call performs
/// 9 cascade walks per node (track/thumb/button/corner/width/
/// color/visibility/fade-delay/fade-duration). The BFC, Taffy,
/// and display-list callers all hit the same node many times
/// inside a single layout pass, so caching turns ~21 rebuilds per
/// node into one.
///
/// Falls back to the uncached `get_scrollbar_style` when no ctx
/// is available (shouldn't happen in the current code paths).
pub fn get_scrollbar_style_cached<T: ParsedFontTrait>(
    ctx: &crate::solver3::LayoutContext<'_, T>,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> ComputedScrollbarStyle {
    if let Some(s) = ctx.scrollbar_style_cache.borrow().get(&node_id) {
        return *s;
    }
    let style = get_scrollbar_style_with(
        Some(&ctx.pass_memo.scrollbar_base),
        ctx.styled_dom,
        node_id,
        node_state,
        ctx.system_style.as_deref(),
        ctx.settings().dump_scrollbar_os,
    );
    ctx.scrollbar_style_cache
        .borrow_mut()
        .insert(node_id, style);
    style
}

/// Helper to extract a solid color from a `StyleBackgroundContent`
const fn extract_color_from_background(
    bg: &azul_css::props::style::background::StyleBackgroundContent,
) -> ColorU {
    use azul_css::props::style::background::StyleBackgroundContent;
    match bg {
        StyleBackgroundContent::Color(c) => *c,
        _ => ColorU::TRANSPARENT,
    }
}

/// Check if a node should clip its scrollbar to the container's border-radius
#[must_use]
pub fn should_clip_scrollbar_to_border(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> bool {
    let style = get_scrollbar_style(styled_dom, node_id, node_state, None);
    style.clip_to_container_border
}

/// Get the scrollbar visual width in pixels for a node (used for rendering)
#[must_use]
pub fn get_scrollbar_width_px(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> f32 {
    let style = get_scrollbar_style(styled_dom, node_id, node_state, None);
    style.visual_width_px
}

/// Whether the text of a node can be selected: the used value of CSS `user-select` (CSS UI 4, section 6.1).
///
/// - `text` and `all` can, `none` cannot; the property is inherited.
/// - `auto` takes the parent's answer, also where it is written below a `none`; at the root of a document it is
///   what the document inherits (`AppConfig::user_select`, the host of a view), and without that it can.
/// - Editable text can: an editing host has `user-select: text` as its default (`ua_css`).
#[must_use]
pub fn is_text_selectable(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> bool {
    let nodes = styled_dom.node_data.as_container();
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let states = styled_dom.styled_nodes.as_container();
    let cache = &styled_dom.css_property_cache.ptr;
    let mut at = Some((node_id, node_state));
    while let Some((node, state)) = at {
        // Nobody above said anything either: the property is inherited.
        let Some(said) = cache.get_user_select(&nodes[node], &node, state) else {
            return true;
        };
        match said.get_property() {
            Some(StyleUserSelect::None) => return false,
            Some(StyleUserSelect::Text | StyleUserSelect::All) => return true,
            // `initial` is `auto`.
            Some(StyleUserSelect::Auto) | None => {}
        }
        at = hierarchy[node]
            .parent_id()
            .map(|parent| (parent, &states[parent].styled_node_state));
    }
    !cache.inherited_from_host.iter().any(|(_, value)| {
        value
            .property
            .as_user_select()
            .and_then(|v| v.get_property())
            .is_some_and(|us| *us == StyleUserSelect::None)
    })
}

/// The cursor over the letters of a text node: the one its cascade says. The text cursor is the default of letters
/// that can be selected; over the ones that cannot it is the arrow, so that what lies behind them (a text field around
/// its hint, a row that opens something) shows its own.
#[must_use]
pub fn text_cursor_or_arrow(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    cursor: StyleCursor,
) -> StyleCursor {
    match cursor {
        StyleCursor::Text | StyleCursor::VerticalText
            if !is_text_selectable(styled_dom, node_id, node_state) =>
        {
            StyleCursor::Default
        }
        other => other,
    }
}

/// Checks if a node has the `contenteditable` attribute set directly.
///
/// Returns `true` if:
/// - The node has `contenteditable: true` set via `.set_contenteditable(true)`
/// - OR the node has `contenteditable` attribute set to `true`
///
/// This does NOT check inheritance - use `is_node_contenteditable_inherited` for that.
#[must_use]
pub fn is_node_contenteditable(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    use azul_core::{dom::AttributeType, layout_inputs::LayoutAttribute};

    let nodes = styled_dom.node_data.as_container();
    let node_data = &nodes[node_id];

    // First check the direct contenteditable field (primary method)
    if node_data.is_contenteditable() {
        return true;
    }

    // Also check the attribute for backwards compatibility
    // Only return true if the attribute value is explicitly true
    let declared = node_data
        .layout_attributes(LayoutAttribute::ContentEditable)
        .any(|attr| matches!(attr, AttributeType::ContentEditable(true)));
    declared
}
// =============================================================================
// Additional ExtractPropertyValue impls (not in compact cache tier 1/2)
// =============================================================================

use azul_css::props::{
    layout::{
        overflow::StyleTextOverflow,
        table::{LayoutTableLayout, StyleBorderCollapse, StyleCaptionSide, StyleEmptyCells},
        text::LayoutTextJustify,
    },
    style::{
        effects::{
            StyleAspectRatio, StyleCursor, StyleObjectFit, StyleObjectPosition,
            StyleTextOrientation,
        },
        text::{
            StyleHyphens, StyleLineBreak, StyleOverflowWrap, StyleTextAlignLast, StyleWordBreak,
        },
    },
};

impl ExtractPropertyValue<LayoutTextJustify> for CssProperty {
    fn extract(&self) -> Option<LayoutTextJustify> {
        match self {
            Self::TextJustify(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleHyphens> for CssProperty {
    fn extract(&self) -> Option<StyleHyphens> {
        match self {
            Self::Hyphens(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleWordBreak> for CssProperty {
    fn extract(&self) -> Option<StyleWordBreak> {
        match self {
            Self::WordBreak(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleOverflowWrap> for CssProperty {
    fn extract(&self) -> Option<StyleOverflowWrap> {
        match self {
            Self::OverflowWrap(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleLineBreak> for CssProperty {
    fn extract(&self) -> Option<StyleLineBreak> {
        match self {
            Self::LineBreak(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleTextAlignLast> for CssProperty {
    fn extract(&self) -> Option<StyleTextAlignLast> {
        match self {
            Self::TextAlignLast(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleObjectFit> for CssProperty {
    fn extract(&self) -> Option<StyleObjectFit> {
        match self {
            Self::ObjectFit(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleTextOverflow> for CssProperty {
    fn extract(&self) -> Option<StyleTextOverflow> {
        match self {
            Self::TextOverflow(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleTextOrientation> for CssProperty {
    fn extract(&self) -> Option<StyleTextOrientation> {
        match self {
            Self::TextOrientation(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleObjectPosition> for CssProperty {
    fn extract(&self) -> Option<StyleObjectPosition> {
        match self {
            Self::ObjectPosition(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleAspectRatio> for CssProperty {
    fn extract(&self) -> Option<StyleAspectRatio> {
        match self {
            Self::AspectRatio(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<LayoutTableLayout> for CssProperty {
    fn extract(&self) -> Option<LayoutTableLayout> {
        match self {
            Self::TableLayout(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleBorderCollapse> for CssProperty {
    fn extract(&self) -> Option<StyleBorderCollapse> {
        match self {
            Self::BorderCollapse(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleCaptionSide> for CssProperty {
    fn extract(&self) -> Option<StyleCaptionSide> {
        match self {
            Self::CaptionSide(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleEmptyCells> for CssProperty {
    fn extract(&self) -> Option<StyleEmptyCells> {
        match self {
            Self::EmptyCells(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

impl ExtractPropertyValue<StyleCursor> for CssProperty {
    fn extract(&self) -> Option<StyleCursor> {
        match self {
            Self::Cursor(CssPropertyValue::Exact(v)) => Some(*v),
            _ => None,
        }
    }
}

// =============================================================================
// Additional macro-based getters (not covered by compact cache fast-path getters)
// =============================================================================

get_css_property!(
    get_text_justify,
    get_text_justify,
    LayoutTextJustify,
    CssPropertyType::TextJustify
);

get_css_property!(
    get_hyphens,
    get_hyphens,
    StyleHyphens,
    CssPropertyType::Hyphens
);

get_css_property!(
    get_word_break,
    get_word_break,
    StyleWordBreak,
    CssPropertyType::WordBreak
);

get_css_property!(
    get_overflow_wrap,
    get_overflow_wrap,
    StyleOverflowWrap,
    CssPropertyType::OverflowWrap
);

get_css_property!(
    get_line_break,
    get_line_break,
    StyleLineBreak,
    CssPropertyType::LineBreak
);

get_css_property!(
    get_text_align_last,
    get_text_align_last,
    StyleTextAlignLast,
    CssPropertyType::TextAlignLast
);

get_css_property!(
    get_table_layout,
    get_table_layout,
    LayoutTableLayout,
    CssPropertyType::TableLayout
);

get_css_property!(
    get_border_collapse,
    get_border_collapse,
    StyleBorderCollapse,
    CssPropertyType::BorderCollapse,
    compact = get_border_collapse
);

get_css_property!(
    get_caption_side,
    get_caption_side,
    StyleCaptionSide,
    CssPropertyType::CaptionSide
);

get_css_property!(
    get_empty_cells,
    get_empty_cells,
    StyleEmptyCells,
    CssPropertyType::EmptyCells
);

get_css_property!(
    get_cursor_property,
    get_cursor,
    StyleCursor,
    CssPropertyType::Cursor
);

// `overscroll-behavior-x` / `-y` — read by `register_scroll_nodes` when a node
// becomes a scroll box, so the physics can stop scroll CHAINING (`contain`) or
// suppress the bounce entirely (`none`). The enum and every physics branch that
// consumes it already existed; nothing ever SET it, so `contain`/`none` were
// unreachable until these getters were wired.
// Handwritten rather than `get_css_property!`: that macro resolves the UA
// sheet through `ExtractPropertyValue<T>`, which is keyed on the VALUE type —
// and `overscroll-behavior-x` and `-y` share one value type, so a single
// `extract()` could not tell them apart. No UA rule declares either property
// anyway (the initial value is `auto`, which is what absence means), so the
// author-CSS lookup is the whole cascade here.
#[must_use]
pub fn get_overscroll_behavior_x(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<azul_css::props::style::scrollbar::OverscrollBehavior> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_overscroll_behavior_x(node_data, &node_id, node_state)
        .and_then(|v| v.get_property().copied())
        .map_or(MultiValue::Auto, MultiValue::Exact)
}

#[must_use]
pub fn get_overscroll_behavior_y(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> MultiValue<azul_css::props::style::scrollbar::OverscrollBehavior> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_overscroll_behavior_y(node_data, &node_id, node_state)
        .and_then(|v| v.get_property().copied())
        .map_or(MultiValue::Auto, MultiValue::Exact)
}

// `-azul-app-region: drag` — read by the event dispatcher to decide whether a
// drag on this node moves the WINDOW. See `node_is_window_drag_region`.
get_css_property!(
    get_app_region,
    get_app_region,
    azul_css::props::style::transform::StyleAppRegion,
    CssPropertyType::AppRegion
);

// CSS Spatial Navigation Level 1 — read by the arrow-key decision, not by
// layout or paint. See `default_actions.rs`.
get_css_property!(
    get_spatial_navigation_action,
    get_spatial_navigation_action,
    azul_css::props::style::spatial_nav::StyleSpatialNavigationAction,
    CssPropertyType::SpatialNavigationAction
);
get_css_property!(
    get_spatial_navigation_contain,
    get_spatial_navigation_contain,
    azul_css::props::style::spatial_nav::StyleSpatialNavigationContain,
    CssPropertyType::SpatialNavigationContain
);
get_css_property!(
    get_spatial_navigation_function,
    get_spatial_navigation_function,
    azul_css::props::style::spatial_nav::StyleSpatialNavigationFunction,
    CssPropertyType::SpatialNavigationFunction
);

// =============================================================================
// Handwritten getters (Option<T>, special logic, or non-standard returns)
// =============================================================================

/// Get height property value for IFC text layout height reference.
#[must_use]
pub fn get_height_value(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<LayoutHeight> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_height(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .cloned()
}

/// Get shape-inside property. Returns Option<ShapeInside> (cloned).
#[must_use]
pub fn get_shape_inside(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::layout::shape::ShapeInside> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_shape_inside(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .cloned()
}

/// Get shape-outside property. Returns Option<ShapeOutside> (cloned).
#[must_use]
pub fn get_shape_outside(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::layout::shape::ShapeOutside> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_shape_outside(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .cloned()
}

/// The used `line-height` of `dom_id` in `node_state`, as text3 takes it -
/// THE one reader every consumer goes through (each run's style, the IFC
/// root's strut through its style, an empty inline box, the editing-host
/// strut and caret, `vertical-align: <percentage>`).
///
/// `normal` stays [`LineHeight::Normal`](crate::text3::cache::LineHeight)
/// (the font's own metrics decide it); everything else is px: a number
/// times `font_size_px`, a length against `font_size_px` (`em`), the root's
/// font size (`rem`) and `viewport` (vw / vh / vmin / vmax). An `em` or a
/// percentage the node INHERITED arrives already computed to the length of
/// the element that declared it (the cascade and the compact builder compute
/// it there), so it is not re-resolved against this node's font size. The
/// compact cache answers for the resting state, the cascade for the other
/// states and for what the cache cannot hold (the viewport units).
#[must_use]
pub fn get_used_line_height(
    styled_dom: &StyledDom,
    dom_id: NodeId,
    node_state: &StyledNodeState,
    font_size_px: f32,
    viewport: PhysicalSize,
) -> crate::text3::cache::LineHeight {
    use azul_css::compact_cache::CompactLineHeight;

    use crate::text3::cache::LineHeight;

    let cache = &styled_dom.css_property_cache.ptr;
    // CSS `zoom` (LAYOUT7): a number or a percentage is of the (zoomed)
    // `font_size_px` already; a length scales by the zoom rule - the compact
    // cache's px are computed lengths (an em the cascade computed against the
    // UNZOOMED font size included), so they take the node's zoom whole.
    // The window's text scale joins it: the line height is a length of TEXT.
    let zoom = get_effective_text_zoom(styled_dom, dom_id);
    if node_state.is_normal() {
        if let Some(ref cc) = cache.compact_cache {
            match cc.get_line_height(dom_id.index()) {
                CompactLineHeight::Normal => return LineHeight::Normal,
                CompactLineHeight::Factor(factor) => {
                    return LineHeight::Px(azul_css::props::basic::pixel::capped_length_px(factor * font_size_px, font_size_px))
                }
                CompactLineHeight::Px(px) => return LineHeight::Px(px * zoom),
                CompactLineHeight::Uncached => {}
            }
        }
    }
    let node_data = &styled_dom.node_data.as_container()[dom_id];
    cache
        .get_line_height(node_data, &dom_id, node_state)
        .and_then(|v| v.get_property().copied())
        .and_then(|lh| {
            let resolved = lh.resolve_px(
                font_size_px,
                get_root_font_size(styled_dom, node_state),
                viewport.width,
                viewport.height,
            )?;
            Some(match lh {
                azul_css::props::style::text::StyleLineHeight::Length(length) => {
                    text_zoomed_length(styled_dom, dom_id, length.metric, resolved)
                }
                _ => resolved,
            })
        })
        .map_or(LineHeight::Normal, LineHeight::Px)
}

/// Whether the text of `node_id` is shown in other letters than it is written in (`text-transform`).
pub(crate) fn changes_its_letters(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    let cache = &styled_dom.css_property_cache.ptr;
    // (A DOM that declares it nowhere has nothing to find.)
    let declared = cache
        .compact_cache
        .as_ref()
        .is_none_or(|cc| cc.dom_declared(azul_css::compact_cache::DOM_HAS_TEXT_TRANSFORM));
    let (Some(data), Some(styled)) = (
        styled_dom.node_data.as_ref().get(node_id.index()),
        styled_dom.styled_nodes.as_ref().get(node_id.index()),
    ) else {
        return false;
    };
    declared
        && cache
            .get_text_transform(data, &node_id, &styled.styled_node_state)
            .and_then(|v| v.get_property())
            .is_some_and(|transform| *transform != azul_css::props::style::text::StyleTextTransform::None)
}

/// Get text-indent as the full `StyleTextIndent` value for caller resolution.
#[must_use]
pub fn get_text_indent_value(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::text::StyleTextIndent> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_text_indent(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .copied()
}

/// The resolved `text-indent` of an inline formatting context's root, for
/// text3: `(indent in px, each-line, hanging)` (CSS Text 3 section 8.1).
///
/// A length resolves against the node's font sizes and the viewport, a
/// percentage against `containing_block_width` - or as 0 when `intrinsic`:
/// "Percentages must be treated as 0 for the purpose of calculating intrinsic
/// size contributions, but are always resolved normally when performing
/// layout." The ONE resolution of the layout pass
/// (`fc::translate_to_text3_constraints`) and the intrinsic-size scan
/// (`sizing`, which must count the indent: it narrows the first line box).
#[must_use]
pub fn resolve_text_indent(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
    containing_block_width: f32,
    viewport_size: LogicalSize,
    intrinsic: bool,
) -> (f32, bool, bool) {
    TextIndent::of(styled_dom, node_id, node_state, viewport_size)
        .map_or((0.0, false, false), |indent| {
            indent.at(containing_block_width, intrinsic)
        })
}

/// The `text-indent` of an inline formatting context's root, resolved as
/// far as it goes without the containing block: a length is in px already
/// (its font sizes and the viewport read), a percentage waits for the width
/// it is a share of ([`TextIndent::at`]). Two equal values indent alike at
/// every width, which is what the IFC root's line style compares
/// (`fc::LineStyle`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextIndent {
    /// The declared value: its keywords, and a percentage's share.
    declared: azul_css::props::style::text::StyleTextIndent,
    /// The declared length in px; `None` for a percentage.
    length_px: Option<f32>,
}

impl TextIndent {
    /// The `text-indent` of `node_id`; `None` when it has none.
    #[must_use]
    pub fn of(
        styled_dom: &StyledDom,
        node_id: NodeId,
        node_state: &StyledNodeState,
        viewport_size: LogicalSize,
    ) -> Option<Self> {
        // No node of this DOM declares it: the cascade walk would find nothing.
        let declared_in_dom = styled_dom
            .css_property_cache
            .ptr
            .compact_cache
            .as_ref()
            .is_none_or(|cc| {
                cc.dom_declared_flags & azul_css::compact_cache::DOM_HAS_TEXT_INDENT != 0
            });
        if !declared_in_dom {
            return None;
        }
        let declared = get_text_indent_value(styled_dom, node_id, node_state)?;
        let length_px = declared.inner.to_percent().is_none().then(|| {
            let context = ResolutionContext {
                vertical_writing_mode: false,
                element_font_size: get_element_font_size(styled_dom, node_id, node_state),
                parent_font_size: get_parent_font_size(styled_dom, node_id, node_state),
                root_font_size: get_root_font_size(styled_dom, node_state),
                containing_block_size: PhysicalSize::new(0.0, 0.0),
                element_size: None,
                viewport_size: PhysicalSize::new(viewport_size.width, viewport_size.height),
            };
            declared
                .inner
                .resolve_with_context(&context, PropertyContext::Other)
        });
        Some(Self {
            declared,
            length_px,
        })
    }

    /// `(indent in px, each-line, hanging)` in a containing block
    /// `containing_block_width` wide. A percentage counts as 0 when
    /// `intrinsic` (CSS Text 3 section 8.1).
    #[must_use]
    pub fn at(&self, containing_block_width: f32, intrinsic: bool) -> (f32, bool, bool) {
        let px = match self.length_px {
            Some(px) => px,
            None if intrinsic => 0.0,
            None => {
                let context = ResolutionContext {
                    containing_block_size: PhysicalSize::new(containing_block_width, 0.0),
                    ..ResolutionContext::default()
                };
                self.declared
                    .inner
                    .resolve_with_context(&context, PropertyContext::Other)
            }
        };
        (px, self.declared.each_line, self.declared.hanging)
    }
}

/// Get column-count property. Returns Option<ColumnCount>.
#[must_use]
pub fn get_column_count(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::layout::column::ColumnCount> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_column_count(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .copied()
}

/// Get initial-letter property. Returns Option<StyleInitialLetter>.
#[must_use]
pub fn get_initial_letter(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::text::StyleInitialLetter> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_initial_letter(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .copied()
}

/// Get line-clamp property. Returns Option<StyleLineClamp>.
#[must_use]
pub fn get_line_clamp(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::text::StyleLineClamp> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_line_clamp(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .copied()
}

/// Get hanging-punctuation property. Returns Option<StyleHangingPunctuation>.
#[must_use]
pub fn get_hanging_punctuation(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::text::StyleHangingPunctuation> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_hanging_punctuation(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .copied()
}

/// Get text-combine-upright property. Returns Option<StyleTextCombineUpright>.
#[must_use]
pub fn get_text_combine_upright(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::text::StyleTextCombineUpright> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_text_combine_upright(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .copied()
}

/// Get exclusion-margin value. Returns f32 (default 0.0).
#[must_use]
pub fn get_exclusion_margin(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> f32 {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_exclusion_margin(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map_or(0.0, |v| v.inner.get())
}

/// Get hyphenation-language property. Returns Option<StyleHyphenationLanguage>.
#[must_use]
pub fn get_hyphenation_language(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::exclusion::StyleHyphenationLanguage> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_hyphenation_language(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .cloned()
}

/// Get border-spacing property.
#[must_use]
pub fn get_border_spacing(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> azul_css::props::layout::table::LayoutBorderSpacing {
    use azul_css::props::basic::pixel::PixelValue;

    // FAST PATH: compact cache for normal state
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            let h_raw = cc.get_border_spacing_h_raw(node_id.index());
            let v_raw = cc.get_border_spacing_v_raw(node_id.index());
            // Both 0 means no border-spacing set (default)
            // Sentinel means non-px unit → slow path
            if h_raw < azul_css::compact_cache::I16_SENTINEL_THRESHOLD
                && v_raw < azul_css::compact_cache::I16_SENTINEL_THRESHOLD
            {
                return azul_css::props::layout::table::LayoutBorderSpacing {
                    horizontal: PixelValue::px(f32::from(h_raw) / 10.0),
                    vertical: PixelValue::px(f32::from(v_raw) / 10.0),
                };
            }
        }
    }

    // SLOW PATH
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_border_spacing(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .copied()
        .unwrap_or_default()
}

/// Get opacity value. Returns f32 (default 1.0).
///
/// GPU fast path: the compact cache encodes opacity as a u8 (0-254, 255 = unset).
/// Avoids the 4-pseudo-state × 6-layer cascade walk for animations reading opacity
/// across every node each frame.
#[must_use]
pub fn get_opacity(styled_dom: &StyledDom, node_id: NodeId, node_state: &StyledNodeState) -> f32 {
    // FAST PATH: compact cache for normal state
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            let raw = cc.get_opacity_raw(node_id.index());
            if raw == azul_css::compact_cache::OPACITY_SENTINEL {
                return 1.0;
            }
            return f32::from(raw) / 254.0;
        }
    }
    // SLOW PATH: fall back to cascade walk (state != normal, or no compact cache)
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_opacity(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map_or(1.0, |v| v.inner.normalized())
}

/// Get filter property. Returns Option with cloned filter list, its
/// `system:` colours (`flood()`, `drop-shadow()`) resolved.
#[must_use]
pub fn get_filter(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::filter::StyleFilterVec> {
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            if !cc.has_filter(node_id.index()) {
                return None;
            }
        }
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_filter(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .cloned()
        .map(|filters| system_colors_resolved(styled_dom, filters))
}

/// Get backdrop-filter property. Returns Option with cloned filter list, its
/// `system:` colours resolved. `None` while the user has the transparency effects off: a frosted
/// surface paints no blur then (and an opaque fill, `solver3::presentation`).
#[must_use]
pub fn get_backdrop_filter(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::filter::StyleFilterVec> {
    if super::presentation::Presentation::of(styled_dom).opaque {
        return None;
    }
    get_backdrop_filter_declared(styled_dom, node_id, node_state)
}

/// [`get_backdrop_filter`] as the page declared it: the user's settings not applied.
#[must_use]
pub fn get_backdrop_filter_declared(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::filter::StyleFilterVec> {
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            if !cc.has_backdrop_filter(node_id.index()) {
                return None;
            }
        }
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_backdrop_filter(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .cloned()
        .map(|filters| system_colors_resolved(styled_dom, filters))
}

/// Compact-cache negative fast path for all 4 box-shadow sides.
/// Most nodes have no shadow; cheap to check one bit vs. 4 cascade walks.
#[inline]
fn box_shadow_fast_bail(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> bool {
    if !node_state.is_normal() {
        return false;
    }
    if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
        return !cc.has_box_shadow(node_id.index());
    }
    false
}

/// Get box-shadow for left side. Returns Option<StyleBoxShadow> (cloned),
/// its `system:` colour resolved.
#[must_use]
pub fn get_box_shadow_left(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::box_shadow::StyleBoxShadow> {
    if box_shadow_fast_bail(styled_dom, node_id, node_state) {
        return None;
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_box_shadow_left(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map(|v| system_colors_resolved(styled_dom, **v))
}

/// Get box-shadow for right side. Returns Option<StyleBoxShadow> (cloned),
/// its `system:` colour resolved.
#[must_use]
pub fn get_box_shadow_right(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::box_shadow::StyleBoxShadow> {
    if box_shadow_fast_bail(styled_dom, node_id, node_state) {
        return None;
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_box_shadow_right(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map(|v| system_colors_resolved(styled_dom, **v))
}

/// Get box-shadow for top side. Returns Option<StyleBoxShadow> (cloned),
/// its `system:` colour resolved.
#[must_use]
pub fn get_box_shadow_top(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::box_shadow::StyleBoxShadow> {
    if box_shadow_fast_bail(styled_dom, node_id, node_state) {
        return None;
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_box_shadow_top(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map(|v| system_colors_resolved(styled_dom, **v))
}

/// Get box-shadow for bottom side. Returns Option<StyleBoxShadow> (cloned),
/// its `system:` colour resolved.
#[must_use]
pub fn get_box_shadow_bottom(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::box_shadow::StyleBoxShadow> {
    if box_shadow_fast_bail(styled_dom, node_id, node_state) {
        return None;
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_box_shadow_bottom(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map(|v| system_colors_resolved(styled_dom, **v))
}

/// The shadows a node PAINTS: every distinct shadow of its four side slots,
/// each once, in slot order (left, right, top, bottom - the last paints on
/// top), `system:` colours resolved.
///
/// The engine keeps a shadow in four per-side slots, and the `box-shadow`
/// shorthand writes the SAME shadow into all four: they hold one shadow, not
/// four. Read as four, every `box-shadow` was painted four times on top of
/// itself (a 50% black ring came out ~94% black). A node that declares
/// different shadows in different slots (`-azul-box-shadow-top: ..;
/// -azul-box-shadow-bottom: ..`) still paints each of them.
#[must_use]
pub fn get_box_shadows(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Vec<azul_css::props::style::box_shadow::StyleBoxShadow> {
    if box_shadow_fast_bail(styled_dom, node_id, node_state) {
        return Vec::new();
    }
    let mut shadows: Vec<azul_css::props::style::box_shadow::StyleBoxShadow> = Vec::new();
    for shadow in [
        get_box_shadow_left(styled_dom, node_id, node_state),
        get_box_shadow_right(styled_dom, node_id, node_state),
        get_box_shadow_top(styled_dom, node_id, node_state),
        get_box_shadow_bottom(styled_dom, node_id, node_state),
    ]
    .into_iter()
    .flatten()
    {
        if !shadows.contains(&shadow) {
            shadows.push(shadow);
        }
    }
    // Increased contrast: a ring (a focus halo, a border drawn as a shadow) is seen at 4.5:1.
    if super::presentation::Presentation::of(styled_dom).more_contrast {
        for shadow in &mut shadows {
            *shadow = super::presentation::present_shadow(styled_dom, node_id, *shadow);
        }
    }
    // CSS `zoom` (LAYOUT7): a shadow's lengths are paint lengths.
    if !shadows.is_empty() {
        if let Some(zoom) = PaintZoom::of(styled_dom, node_id, node_state) {
            for s in &mut shadows {
                *s = zoom.box_shadow(*s);
            }
        }
    }
    shadows
}

/// The pseudo-state whose custom properties a node in `state` shows (to a
/// render callback, to the light-following shadows): the most specific one
/// it is in - a pressed button is `:active` before it is `:hover`, a
/// disabled one `:disabled` before all.
#[must_use]
pub const fn custom_property_state(
    state: &StyledNodeState,
) -> azul_css::dynamic_selector::PseudoStateType {
    use azul_css::dynamic_selector::PseudoStateType;

    if state.disabled {
        PseudoStateType::Disabled
    } else if state.active {
        PseudoStateType::Active
    } else if state.focused {
        PseudoStateType::Focus
    } else if state.hover {
        PseudoStateType::Hover
    } else if state.checked {
        PseudoStateType::CheckedTrue
    } else {
        PseudoStateType::Normal
    }
}

/// The gap of a MARGIN NOTE: `Some` when `node_id` sees the custom property
/// `--azul-margin-note: outside` (an extension of this engine, see
/// `positioning::margin_note_place`), with the distance it keeps from the
/// multi-column container it stands beside - `--azul-margin-note-gap`, a
/// length in px (`12px`, or the bare number `12`), 12px when that is not set
/// or anything else (a choice). Custom properties inherit: set on a
/// container, its absolutely positioned boxes are margin notes.
#[must_use]
pub fn margin_note_gap(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<f32> {
    /// A choice: no specification gives a margin note's distance.
    const DEFAULT_MARGIN_NOTE_GAP_PX: f32 = 12.0;
    let envs = &styled_dom.get_css_property_cache().custom_property_envs;
    if envs.is_empty() {
        return None;
    }
    let map = envs.map_for(node_id.index(), custom_property_state(node_state));
    if !map
        .get("azul-margin-note")?
        .trim()
        .eq_ignore_ascii_case("outside")
    {
        return None;
    }
    let gap = map
        .get("azul-margin-note-gap")
        .map(str::trim)
        .and_then(|v| v.strip_suffix("px").unwrap_or(v).trim().parse::<f32>().ok())
        .filter(|g| g.is_finite() && *g >= 0.0)
        .unwrap_or(DEFAULT_MARGIN_NOTE_GAP_PX);
    Some(gap)
}

/// Which of `node`'s shadows follow the app's light: `--azul-follow-light:
/// box-shadow`, `text-shadow`, both (`box-shadow text-shadow`, `all`) or
/// `none` (the default). A custom property, so it inherits: set on an area,
/// every box and word inside it follows; a button inside opts out with
/// `none`. Answers (box-shadows, text-shadows).
#[must_use]
pub fn light_followers(styled_dom: &StyledDom, node_id: NodeId, node_state: &StyledNodeState) -> (bool, bool) {
    let map = styled_dom
        .get_css_property_cache()
        .custom_property_envs
        .map_for(node_id.index(), custom_property_state(node_state));
    let Some(value) = map.get("azul-follow-light") else {
        return (false, false);
    };
    let (mut boxes, mut texts) = (false, false);
    for word in value.split(|c: char| c.is_whitespace() || c == ',') {
        match word.trim().to_ascii_lowercase().as_str() {
            "box-shadow" | "shadow" => boxes = true,
            "text-shadow" | "text" => texts = true,
            "all" | "both" | "1" | "true" => {
                boxes = true;
                texts = true;
            }
            _ => {}
        }
    }
    (boxes, texts)
}

/// `shadow`, written for a light from straight above, turned to fall away
/// from `light` at desktop point `at` (a box's shadow also lengthens as the
/// light sinks: `stretch`). Offsets other than px stay as written.
#[must_use]
pub fn shadow_following_light(
    shadow: azul_css::props::style::box_shadow::StyleBoxShadow,
    light: &azul_core::light::Light,
    at: [f32; 2],
    stretch: bool,
) -> azul_css::props::style::box_shadow::StyleBoxShadow {
    use azul_css::props::basic::{
        length::SizeMetric,
        pixel::{PixelValue, PixelValueNoPercent},
    };
    let px = |v: &PixelValueNoPercent| (v.inner.metric == SizeMetric::Px).then(|| v.inner.number.get());
    let (Some(x), Some(y)) = (px(&shadow.offset_x), px(&shadow.offset_y)) else {
        return shadow;
    };
    let o = light.follow_offset([x, y], at, stretch);
    let mut out = shadow;
    out.offset_x = PixelValueNoPercent {
        inner: PixelValue::px(o[0]),
    };
    out.offset_y = PixelValueNoPercent {
        inner: PixelValue::px(o[1]),
    };
    out
}

/// Get text-shadow property. Returns Option<StyleBoxShadow> (cloned),
/// its `system:` colour resolved.
#[must_use]
pub fn get_text_shadow(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::box_shadow::StyleBoxShadow> {
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            if !cc.has_text_shadow(node_id.index()) {
                return None;
            }
        }
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_text_shadow(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .map(|v| system_colors_resolved(styled_dom, **v))
}

/// Get transform property. Returns Option (non-empty transform list, cloned).
///
/// GPU fast path: the compact cache keeps a `has_transform` flag. If unset,
/// skips the cascade walk entirely — which is the overwhelming case since most
/// nodes have no transform. Only nodes that actually have a transform pay the
/// slow-walk cost to retrieve the parsed value.
#[must_use]
pub fn get_transform(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::transform::StyleTransformVec> {
    // FAST PATH: bit check in compact cache
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            if !cc.has_transform(node_id.index()) {
                return None;
            }
            // has_transform set → fall through to cascade walk for the value
        }
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_transform(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .cloned()
}

/// Get counter-reset property. Returns Option<CounterReset> (cloned).
#[must_use]
pub fn get_counter_reset(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::content::CounterReset> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_counter_reset(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .cloned()
}

/// Get counter-increment property. Returns Option<CounterIncrement> (cloned).
#[must_use]
pub fn get_counter_increment(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::style::content::CounterIncrement> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_counter_increment(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .cloned()
}

/// W3C-conformant contenteditable inheritance check.
///
/// In the W3C model, the `contenteditable` attribute is **inherited**:
/// - A node is editable if it has `contenteditable="true"` set directly
/// - OR if its parent has `isContentEditable` as true
/// - UNLESS the node explicitly sets `contenteditable="false"`
///
/// This function traverses up the DOM tree to determine editability.
///
/// # Returns
///
/// - `true` if the node is editable (either directly or via inheritance)
/// - `false` if the node is not editable or has `contenteditable="false"`
///
/// # Example
///
/// ```html
/// <div contenteditable="true">
///   A                              <!-- editable (inherited) -->
///   <div contenteditable="false">
///     B                            <!-- NOT editable (explicitly false) -->
///   </div>
///   C                              <!-- editable (inherited) -->
/// </div>
/// ```
#[must_use]
pub fn is_node_contenteditable_inherited(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    let node_data_container = styled_dom.node_data.as_container();
    let hierarchy = styled_dom.node_hierarchy.as_container();

    let mut current_node_id = Some(node_id);

    while let Some(nid) = current_node_id {
        // An explicit `false` stops the inheritance, as `true` begins it.
        if let Some(is_editable) = declared_contenteditable(&node_data_container[nid]) {
            return is_editable;
        }

        // No explicit setting on this node, check parent for inheritance
        current_node_id = hierarchy
            .get(nid)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
    }

    // Reached root without finding contenteditable - not editable
    false
}

/// Whether `node_id` ITSELF has a callback for `filter` - the focus that
/// listens for paste (`Focus(Paste)`: a terminal) and so gets the paste
/// chord as the engine's paste (`InputInterpreterState::focus_hears_paste`).
#[must_use]
pub fn node_has_callback_for(
    styled_dom: &StyledDom,
    node_id: NodeId,
    filter: azul_core::dom::EventFilter,
) -> bool {
    styled_dom.node_data.as_container()[node_id]
        .get_callbacks()
        .as_ref()
        .iter()
        .any(|c| c.event == filter)
}

/// Whether `host` or anything INSIDE it holds focus.
///
/// The companion to [`is_focus_on_an_editor_around`], and the other half of the
/// same question. Focus can land above the prompt-carrying line (on the
/// editable container) or below it (on the exact line the pointer hit), and
/// which one happens is a function of where the value line ends up — so a
/// purely upward walk answered "unfocused" for a field the user was plainly
/// typing in as soon as the line moved. Centring a text input's value line
/// inside its `min-height` did exactly that, and the focused empty field
/// started painting its placeholder again.
///
/// Mirrors the emptiness walk in `maybe_paint_placeholder_prompt`, which
/// already asks its question of the whole host subtree.
pub(crate) fn is_focus_within_subtree(styled_dom: &StyledDom, host: NodeId) -> bool {
    let styled = styled_dom.styled_nodes.as_container();
    if styled
        .get(host)
        .is_some_and(|n| n.styled_node_state.focused)
    {
        return true;
    }
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let mut stack = hierarchy
        .get(host)
        .and_then(|h| h.first_child_id(host))
        .into_iter()
        .collect::<Vec<_>>();
    while let Some(n) = stack.pop() {
        if styled.get(n).is_some_and(|s| s.styled_node_state.focused) {
            return true;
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
    false
}

/// What a node says about being editable itself: `Some(true)` for an editing host,
/// `Some(false)` for a part that is not edited, `None` when it takes what is around it.
fn declared_contenteditable(node_data: &azul_core::dom::NodeData) -> Option<bool> {
    use azul_core::{dom::AttributeType, layout_inputs::LayoutAttribute};

    // The flag set through the API comes before the attribute.
    if node_data.is_contenteditable() {
        return Some(true);
    }
    node_data
        .layout_attributes(LayoutAttribute::ContentEditable)
        .find_map(|attr| match attr {
            AttributeType::ContentEditable(is_editable) => Some(*is_editable),
            _ => None,
        })
}

/// Whether the focus lies on `node_id` or on a node above it, up to the OUTERMOST editor
/// `node_id` is part of.
///
/// The engine placeholder's hide rule: widget focus lands on the editable
/// CONTAINER above the prompt-carrying line, so "the host is focused" means
/// "me or an editor above me is focused". Recomputed per display-list build,
/// which makes the rule latch-free by construction (the 2026-08-31
/// whack-a-mole class: imperative show/hide overrides stuck forever).
///
/// The walk counts nothing above that editor: a focused box AROUND a field (the window of a
/// dialog, a form, a row of a list) edits none of the fields in it. It used to go on to the
/// root of the document, and a press beside the fields of a dialog, which focuses the
/// dialog's window, hid the prompts of all of them.
///
/// See [`is_focus_within_subtree`] for the downward half of the question.
pub(crate) fn is_focus_on_an_editor_around(styled_dom: &StyledDom, node_id: NodeId) -> bool {
    let styled = styled_dom.styled_nodes.as_container();
    let node_data = styled_dom.node_data.as_container();
    let hierarchy = styled_dom.node_hierarchy.as_container();
    // A focused node on the way counts once an editor is found at or above it.
    let mut focus_seen = false;
    let mut cur = Some(node_id);
    while let Some(node) = cur {
        focus_seen |= styled.get(node).is_some_and(|n| n.styled_node_state.focused);
        match node_data.get(node).and_then(declared_contenteditable) {
            Some(true) if focus_seen => return true,
            Some(false) => return false,
            Some(true) | None => {}
        }
        cur = hierarchy
            .get(node)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
    }
    false
}

/// Find the contenteditable ancestor of a node.
///
/// When focus lands on a text node inside a contenteditable container,
/// we need to find the actual container that has the `contenteditable` attribute.
///
/// # Returns
///
/// - `Some(node_id)` of the contenteditable ancestor (may be the node itself)
/// - `None` if no contenteditable ancestor exists
#[must_use]
pub fn find_contenteditable_ancestor(styled_dom: &StyledDom, node_id: NodeId) -> Option<NodeId> {
    use azul_core::{dom::AttributeType, layout_inputs::LayoutAttribute};

    let node_data_container = styled_dom.node_data.as_container();
    let hierarchy = styled_dom.node_hierarchy.as_container();

    let mut current_node_id = Some(node_id);

    while let Some(nid) = current_node_id {
        let node_data = &node_data_container[nid];

        // First check the direct contenteditable field (set via set_contenteditable())
        if node_data.is_contenteditable() {
            return Some(nid);
        }

        // Then check for contenteditable attribute on this node
        for attr in node_data.layout_attributes(LayoutAttribute::ContentEditable) {
            if let AttributeType::ContentEditable(is_editable) = attr {
                if *is_editable {
                    return Some(nid);
                }
                // Explicitly not editable - stop search
                return None;
            }
        }

        // Check parent
        current_node_id = hierarchy
            .get(nid)
            .and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
    }

    None
}

// --- Taffy bridge property getters ---
//
// These getters return `Option<CssPropertyValue<T>>` (cloned from cache) for use
// by taffy_bridge.rs. The conversion from CssPropertyValue to taffy types is done
// in taffy_bridge.rs itself. Routing access through these functions centralizes
// all CSS property lookups for future cache optimizations (e.g., FxHash migration).

macro_rules! get_css_property_value {
    ($fn_name:ident, $cache_method:ident, $ret_type:ty) => {
        #[must_use]
        pub fn $fn_name(
            styled_dom: &StyledDom,
            node_id: NodeId,
            node_state: &StyledNodeState,
        ) -> Option<$ret_type> {
            let node_data = &styled_dom.node_data.as_container()[node_id];
            styled_dom
                .css_property_cache
                .ptr
                .$cache_method(node_data, &node_id, node_state)
                .cloned()
        }
    };
}

// Flexbox properties
get_css_property_value!(
    get_flex_direction_prop,
    get_flex_direction,
    LayoutFlexDirectionValue
);
get_css_property_value!(get_flex_wrap_prop, get_flex_wrap, LayoutFlexWrapValue);
get_css_property_value!(get_flex_grow_prop, get_flex_grow, LayoutFlexGrowValue);
get_css_property_value!(get_flex_shrink_prop, get_flex_shrink, LayoutFlexShrinkValue);
get_css_property_value!(get_flex_basis_prop, get_flex_basis, LayoutFlexBasisValue);

// Alignment properties
get_css_property_value!(get_align_items_prop, get_align_items, LayoutAlignItemsValue);
get_css_property_value!(get_align_self_prop, get_align_self, LayoutAlignSelfValue);
get_css_property_value!(
    get_align_content_prop,
    get_align_content,
    LayoutAlignContentValue
);
get_css_property_value!(
    get_justify_content_prop,
    get_justify_content,
    LayoutJustifyContentValue
);
get_css_property_value!(
    get_justify_items_prop,
    get_justify_items,
    LayoutJustifyItemsValue
);
get_css_property_value!(
    get_justify_self_prop,
    get_justify_self,
    LayoutJustifySelfValue
);

// Gap
get_css_property_value!(get_gap_prop, get_gap, LayoutGapValue);

// Grid properties
get_css_property_value!(
    get_grid_template_rows_prop,
    get_grid_template_rows,
    LayoutGridTemplateRowsValue
);
get_css_property_value!(
    get_grid_template_columns_prop,
    get_grid_template_columns,
    LayoutGridTemplateColumnsValue
);
get_css_property_value!(
    get_grid_auto_rows_prop,
    get_grid_auto_rows,
    LayoutGridAutoRowsValue
);
get_css_property_value!(
    get_grid_auto_columns_prop,
    get_grid_auto_columns,
    LayoutGridAutoColumnsValue
);
get_css_property_value!(
    get_grid_auto_flow_prop,
    get_grid_auto_flow,
    LayoutGridAutoFlowValue
);
get_css_property_value!(get_grid_column_prop, get_grid_column, LayoutGridColumnValue);
get_css_property_value!(get_grid_row_prop, get_grid_row, LayoutGridRowValue);

/// Get grid-template-areas property.
///
/// Uses the generic `get_property()` since `CssPropertyCache` lacks a specific getter.
/// Returns the inner `GridTemplateAreas` value (already unwrapped from `CssPropertyValue`).
#[must_use]
pub fn get_grid_template_areas_prop(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<GridTemplateAreas> {
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_property(
            node_data,
            &node_id,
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
}

/// Get clip-path property. Returns the `ClipPath` value for the node.
///
/// CSS Masking Module Level 1, section 3:
/// The clip-path property creates a clipping region that determines which parts
/// of an element are visible. Returns None for `clip-path: none` (default).
#[must_use]
pub fn get_clip_path(
    styled_dom: &StyledDom,
    node_id: NodeId,
    node_state: &StyledNodeState,
) -> Option<azul_css::props::layout::shape::ClipPath> {
    // Negative fast path: most nodes have `clip-path: none`.
    if node_state.is_normal() {
        if let Some(ref cc) = styled_dom.css_property_cache.ptr.compact_cache {
            if !cc.has_clip_path(node_id.index()) {
                return None;
            }
        }
    }
    let node_data = &styled_dom.node_data.as_container()[node_id];
    styled_dom
        .css_property_cache
        .ptr
        .get_clip_path(node_data, &node_id, node_state)
        .and_then(|v| v.get_property())
        .cloned()
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::too_many_lines)]
mod autotest_generated {
    use azul_core::{dom::Dom, ua_css::ResolvedUaScrollbar};
    use azul_css::{
        css::Css,
        props::style::{
            background::StyleBackgroundContent,
            scrollbar::{ScrollbarColorCustom, ScrollbarFadeDelay, ScrollbarFadeDuration},
        },
    };
    use rust_fontconfig::{CssFallbackGroup, FontMatch, ScriptFallbackGroup};

    use super::*;

    // ---------------------------------------------------------------------
    // helpers
    // ---------------------------------------------------------------------

    /// Every `LayoutOverflow` variant.
    const ALL_OVERFLOW: [LayoutOverflow; 5] = [
        LayoutOverflow::Scroll,
        LayoutOverflow::Auto,
        LayoutOverflow::Hidden,
        LayoutOverflow::Visible,
        LayoutOverflow::Clip,
    ];

    /// Every `LayoutDisplay` variant.
    const ALL_DISPLAY: [LayoutDisplay; 23] = [
        LayoutDisplay::None,
        LayoutDisplay::Block,
        LayoutDisplay::Inline,
        LayoutDisplay::InlineBlock,
        LayoutDisplay::Flex,
        LayoutDisplay::InlineFlex,
        LayoutDisplay::Table,
        LayoutDisplay::InlineTable,
        LayoutDisplay::TableRowGroup,
        LayoutDisplay::TableHeaderGroup,
        LayoutDisplay::TableFooterGroup,
        LayoutDisplay::TableRow,
        LayoutDisplay::TableColumnGroup,
        LayoutDisplay::TableColumn,
        LayoutDisplay::TableCell,
        LayoutDisplay::TableCaption,
        LayoutDisplay::FlowRoot,
        LayoutDisplay::ListItem,
        LayoutDisplay::RunIn,
        LayoutDisplay::Marker,
        LayoutDisplay::Grid,
        LayoutDisplay::InlineGrid,
        LayoutDisplay::Contents,
    ];

    /// Every `PageBreak` variant.
    const ALL_PAGE_BREAK: [PageBreak; 12] = [
        PageBreak::Auto,
        PageBreak::Avoid,
        PageBreak::Always,
        PageBreak::All,
        PageBreak::Page,
        PageBreak::AvoidPage,
        PageBreak::Left,
        PageBreak::Right,
        PageBreak::Recto,
        PageBreak::Verso,
        PageBreak::Column,
        PageBreak::AvoidColumn,
    ];

    /// Every `BreakInside` variant.
    const ALL_BREAK_INSIDE: [BreakInside; 4] = [
        BreakInside::Auto,
        BreakInside::Avoid,
        BreakInside::AvoidPage,
        BreakInside::AvoidColumn,
    ];

    /// Every `LayoutScrollbarWidth` variant.
    const ALL_SCROLLBAR_WIDTH: [LayoutScrollbarWidth; 3] = [
        LayoutScrollbarWidth::Auto,
        LayoutScrollbarWidth::Thin,
        LayoutScrollbarWidth::None,
    ];

    /// Every `ScrollbarVisibilityMode` variant.
    const ALL_VISIBILITY: [ScrollbarVisibilityMode; 3] = [
        ScrollbarVisibilityMode::Always,
        ScrollbarVisibilityMode::WhenScrolling,
        ScrollbarVisibilityMode::Auto,
    ];

    fn parse(css: &str) -> Css {
        azul_css::parser2::new_from_str(css).0
    }

    /// `<body>` with `n` `<div>` children, cascaded against `css`.
    /// Node ids are pre-order: `0` = body, `1..=n` = the children.
    fn body_with_divs(n: usize, css: &str) -> StyledDom {
        let children: Vec<Dom> = (0..n).map(|_| Dom::create_div()).collect();
        let mut dom = Dom::create_body().with_children(children.into());
        StyledDom::create(&mut dom, parse(css))
    }

    /// `<body>` with a single text child.
    fn body_with_text(text: &str) -> StyledDom {
        let mut dom = Dom::create_body().with_children(
            vec![Dom::create_text_do_not_use_without_block_level_wrapper(
                text,
            )]
            .into(),
        );
        StyledDom::create(&mut dom, Css::empty())
    }

    fn normal() -> StyledNodeState {
        StyledNodeState::default()
    }

    /// A non-`Normal` pseudo-state; forces every getter off its compact-cache
    /// fast path and onto the full cascade walk.
    fn hovered() -> StyledNodeState {
        StyledNodeState {
            hover: true,
            ..StyledNodeState::default()
        }
    }

    fn state_of(sd: &StyledDom, id: NodeId) -> StyledNodeState {
        sd.get_styled_node_state(&id)
    }

    fn empty_chains() -> ResolvedFontChains {
        ResolvedFontChains {
            chains: HashMap::new(),
            ..Default::default()
        }
    }

    fn chain_key(family: &str) -> FontChainKey {
        FontChainKey {
            font_families: vec![family.to_string()],
            request: FontRequest::default(),
        }
    }

    /// A `FontMatch` covering exactly `ranges`.
    fn font_match(id: u128, ranges: &[(u32, u32)]) -> FontMatch {
        FontMatch {
            id: FontId(id),
            unicode_ranges: ranges
                .iter()
                .map(|&(start, end)| UnicodeRange { start, end })
                .collect(),
            fallbacks: Vec::new(),
        }
    }

    /// A chain with `groups` as its css tier and `unicode` as ONE
    /// full-range unicode-fallback group (none when `unicode` is empty).
    fn chain_with(groups: Vec<CssFallbackGroup>, unicode: Vec<FontMatch>) -> FontFallbackChain {
        FontFallbackChain {
            css_fallbacks: groups,
            unicode_fallbacks: if unicode.is_empty() {
                Vec::new()
            } else {
                vec![ScriptFallbackGroup {
                    range: UnicodeRange {
                        start: 0,
                        end: 0x10FFFF,
                    },
                    fonts: unicode,
                }]
            },
            last_resort: Vec::new(),
            original_stack: Vec::new(),
        }
    }

    /// A `LayoutNode` carrying nothing but the `scrollbar_info` under test.
    fn bare_layout_node(scrollbar_info: Option<ScrollbarRequirements>) -> LayoutNode {
        use azul_core::{diff::NodeDataFingerprint, dom::FormattingContext};

        use crate::solver3::{
            geometry::{BoxProps, UnresolvedBoxProps},
            layout_tree::{ComputedLayoutStyle, DirtyFlag, SubtreeHash},
        };

        LayoutNode {
            box_props: BoxProps::default(),
            dom_node_id: None,
            children: Vec::new(),
            used_size: None,
            formatting_context: FormattingContext::Inline,
            parent: None,
            intrinsic_sizes: None,
            baseline: None,
            inline_layout_result: None,
            inline_measure_layouts: None,
            inline_content_cache: None,
            scrollbar_info,
            relative_position: None,
            overflow_content_size: None,
            taffy_cache: taffy::Cache::new(),
            measured_content_sizes: (None, None),
            computed_style: ComputedLayoutStyle::default(),
            pseudo_element: None,
            escaped_top_margin: None,
            escaped_bottom_margin: None,
            parent_formatting_context: None,
            ifc_membership: None,
            containing_block_index: None,
            anonymous_type: None,
            preview_byte_range: None,
            node_data_fingerprint: NodeDataFingerprint::default(),
            subtree_hash: SubtreeHash(0),
            dirty_flag: DirtyFlag::Layout,
            unresolved_box_props: UnresolvedBoxProps::default(),
            ifc_id: None,
            text_style: None,
            line_style: None,
        }
    }

    // =====================================================================
    // MultiValue<T> — generic predicates and combinators
    // =====================================================================

    #[test]
    fn multivalue_default_is_auto() {
        let v: MultiValue<i32> = MultiValue::default();
        assert!(v.is_auto());
        assert!(!v.is_exact());
    }

    #[test]
    fn multivalue_is_auto_and_is_exact_are_mutually_exclusive() {
        let cases: [MultiValue<i32>; 4] = [
            MultiValue::Auto,
            MultiValue::Initial,
            MultiValue::Inherit,
            MultiValue::Exact(7),
        ];
        for v in cases {
            assert!(
                !(v.is_auto() && v.is_exact()),
                "a value cannot be both Auto and Exact: {v:?}"
            );
        }
        assert!(MultiValue::<i32>::Auto.is_auto());
        assert!(!MultiValue::<i32>::Initial.is_auto());
        assert!(!MultiValue::<i32>::Inherit.is_auto());
        assert!(!MultiValue::Exact(7).is_auto());

        assert!(MultiValue::Exact(7).is_exact());
        assert!(!MultiValue::<i32>::Auto.is_exact());
        assert!(!MultiValue::<i32>::Initial.is_exact());
        assert!(!MultiValue::<i32>::Inherit.is_exact());
    }

    #[test]
    fn multivalue_exact_returns_some_only_for_the_exact_variant() {
        assert_eq!(MultiValue::Exact(42_i32).exact(), Some(42));
        assert_eq!(MultiValue::<i32>::Auto.exact(), None);
        assert_eq!(MultiValue::<i32>::Initial.exact(), None);
        assert_eq!(MultiValue::<i32>::Inherit.exact(), None);
    }

    #[test]
    fn multivalue_exact_round_trips_extreme_payloads() {
        // Boundary integers survive Exact() → exact() unchanged.
        for probe in [i32::MIN, -1, 0, 1, i32::MAX] {
            assert_eq!(MultiValue::Exact(probe).exact(), Some(probe));
        }
        // NaN is not equal to itself: assert the *shape*, not equality.
        let nan = MultiValue::Exact(f32::NAN).exact().unwrap();
        assert!(nan.is_nan());
        assert_eq!(
            MultiValue::Exact(f32::INFINITY).exact(),
            Some(f32::INFINITY)
        );
        assert_eq!(
            MultiValue::Exact(f32::NEG_INFINITY).exact(),
            Some(f32::NEG_INFINITY)
        );
    }

    #[test]
    fn multivalue_unwrap_or_uses_the_default_for_every_non_exact_variant() {
        assert_eq!(MultiValue::Exact(5_i32).unwrap_or(99), 5);
        assert_eq!(MultiValue::<i32>::Auto.unwrap_or(99), 99);
        assert_eq!(MultiValue::<i32>::Initial.unwrap_or(99), 99);
        assert_eq!(MultiValue::<i32>::Inherit.unwrap_or(99), 99);
        // The default is returned verbatim, even when it is a degenerate float.
        assert!(MultiValue::<f32>::Auto.unwrap_or(f32::NAN).is_nan());
    }

    #[test]
    fn multivalue_unwrap_or_default_falls_back_to_t_default() {
        assert_eq!(MultiValue::Exact(5_i32).unwrap_or_default(), 5);
        assert_eq!(MultiValue::<i32>::Auto.unwrap_or_default(), 0);
        assert_eq!(MultiValue::<i32>::Initial.unwrap_or_default(), 0);
        assert_eq!(MultiValue::<i32>::Inherit.unwrap_or_default(), 0);
        // T = LayoutOverflow → Default is Visible (the CSS initial value).
        assert_eq!(
            MultiValue::<LayoutOverflow>::Inherit.unwrap_or_default(),
            LayoutOverflow::Visible
        );
    }

    #[test]
    fn multivalue_map_transforms_exact_and_preserves_the_keyword_variants() {
        assert_eq!(
            MultiValue::Exact(2_i32).map(|v| v * 2),
            MultiValue::Exact(4)
        );
        assert_eq!(MultiValue::<i32>::Auto.map(|v| v * 2), MultiValue::Auto);
        assert_eq!(
            MultiValue::<i32>::Initial.map(|v| v * 2),
            MultiValue::Initial
        );
        assert_eq!(
            MultiValue::<i32>::Inherit.map(|v| v * 2),
            MultiValue::Inherit
        );
    }

    #[test]
    fn multivalue_map_never_invokes_the_closure_for_keyword_variants() {
        // A keyword variant carries no T, so the mapper must not be called at all.
        let auto: MultiValue<i32> = MultiValue::Auto;
        let _ = auto.map(|_| -> i32 { panic!("map() called f() on MultiValue::Auto") });
        let initial: MultiValue<i32> = MultiValue::Initial;
        let _ = initial.map(|_| -> i32 { panic!("map() called f() on MultiValue::Initial") });
        let inherit: MultiValue<i32> = MultiValue::Inherit;
        let _ = inherit.map(|_| -> i32 { panic!("map() called f() on MultiValue::Inherit") });
    }

    #[test]
    fn multivalue_map_can_change_the_payload_type() {
        let mapped: MultiValue<usize> = MultiValue::Exact("hello").map(str::len);
        assert_eq!(mapped, MultiValue::Exact(5));
        // Overflow-adjacent payload: i32::MIN mapped to its (wrapping) absolute value
        // must not debug-panic inside map itself.
        let abs: MultiValue<i32> = MultiValue::Exact(i32::MIN).map(i32::wrapping_abs);
        assert_eq!(abs, MultiValue::Exact(i32::MIN));
    }

    // =====================================================================
    // MultiValue<LayoutOverflow> — overflow predicates
    // =====================================================================

    #[test]
    fn overflow_predicates_match_the_spec_for_every_exact_variant() {
        for o in ALL_OVERFLOW {
            let v = MultiValue::Exact(o);
            assert_eq!(
                v.is_clipped(),
                o != LayoutOverflow::Visible,
                "is_clipped is every value except Visible ({o:?})"
            );
            assert_eq!(
                v.is_scroll(),
                matches!(o, LayoutOverflow::Scroll | LayoutOverflow::Auto),
                "is_scroll ({o:?})"
            );
            assert_eq!(
                v.is_auto_overflow(),
                o == LayoutOverflow::Auto,
                "is_auto_overflow ({o:?})"
            );
            assert_eq!(
                v.is_hidden(),
                o == LayoutOverflow::Hidden,
                "is_hidden ({o:?})"
            );
            assert_eq!(
                v.is_hidden_or_clip(),
                matches!(o, LayoutOverflow::Hidden | LayoutOverflow::Clip),
                "is_hidden_or_clip ({o:?})"
            );
            assert_eq!(
                v.is_scroll_explicit(),
                o == LayoutOverflow::Scroll,
                "is_scroll_explicit ({o:?})"
            );
            assert_eq!(v.is_clip(), o == LayoutOverflow::Clip, "is_clip ({o:?})");
            assert_eq!(
                v.is_visible_or_clip(),
                matches!(o, LayoutOverflow::Visible | LayoutOverflow::Clip),
                "is_visible_or_clip ({o:?})"
            );
            assert_eq!(
                v.establishes_bfc(),
                matches!(
                    o,
                    LayoutOverflow::Hidden | LayoutOverflow::Scroll | LayoutOverflow::Auto
                ),
                "establishes_bfc ({o:?})"
            );
        }
    }

    #[test]
    fn overflow_predicates_are_false_for_every_keyword_variant() {
        // Gotcha guard: MultiValue::Auto is the CSS *keyword* `auto`, which is NOT
        // the same thing as Exact(LayoutOverflow::Auto). None of the LayoutOverflow
        // predicates may fire for a keyword variant.
        let keywords: [MultiValue<LayoutOverflow>; 3] =
            [MultiValue::Auto, MultiValue::Initial, MultiValue::Inherit];
        for v in keywords {
            assert!(!v.is_clipped(), "{v:?}");
            assert!(!v.is_scroll(), "{v:?}");
            assert!(!v.is_auto_overflow(), "{v:?}");
            assert!(!v.is_hidden(), "{v:?}");
            assert!(!v.is_hidden_or_clip(), "{v:?}");
            assert!(!v.is_scroll_explicit(), "{v:?}");
            assert!(!v.is_clip(), "{v:?}");
            assert!(!v.is_visible_or_clip(), "{v:?}");
            // The unset/initial/inherit sentinel is `visible` (initial) => no BFC.
            assert!(!v.establishes_bfc(), "{v:?}");
        }
    }

    #[test]
    fn overflow_scroll_implies_clipped_and_clip_implies_hidden_or_clip() {
        for o in ALL_OVERFLOW {
            let v = MultiValue::Exact(o);
            assert!(
                !v.is_scroll() || v.is_clipped(),
                "anything that scrolls also clips ({o:?})"
            );
            assert!(
                !v.is_clip() || v.is_hidden_or_clip(),
                "clip is a subset of hidden_or_clip ({o:?})"
            );
            assert!(
                !v.is_scroll_explicit() || v.is_scroll(),
                "explicit scroll is a subset of scroll ({o:?})"
            );
        }
    }

    /// Exercises the rule tagged `+spec:overflow:833078` on `resolve_computed`.
    #[test]
    fn overflow_resolve_computed_matches_css_overflow_3_section_3_1() {
        for this in ALL_OVERFLOW {
            for other in ALL_OVERFLOW {
                let got = MultiValue::Exact(this).resolve_computed(&MultiValue::Exact(other));
                let other_is_scrollable =
                    !matches!(other, LayoutOverflow::Visible | LayoutOverflow::Clip);
                let want = if other_is_scrollable {
                    match this {
                        LayoutOverflow::Visible => LayoutOverflow::Auto,
                        LayoutOverflow::Clip => LayoutOverflow::Hidden,
                        keep => keep,
                    }
                } else {
                    this
                };
                assert_eq!(
                    got,
                    MultiValue::Exact(want),
                    "resolve_computed({this:?}, {other:?})"
                );
            }
        }
    }

    #[test]
    fn overflow_resolve_computed_treats_unset_as_the_initial_visible() {
        let keywords: [MultiValue<LayoutOverflow>; 3] =
            [MultiValue::Auto, MultiValue::Initial, MultiValue::Inherit];
        // css-overflow-3 §3.1 applies to the UNSET sentinel too (it means
        // the initial `visible`): an unset axis computes to `auto` when the
        // other axis is scrollable, and stays the sentinel otherwise.
        for v in keywords {
            for other in ALL_OVERFLOW {
                let resolved = v.resolve_computed(&MultiValue::Exact(other));
                let expected_upgrade =
                    !matches!(other, LayoutOverflow::Visible | LayoutOverflow::Clip);
                if expected_upgrade {
                    assert_eq!(
                        resolved,
                        MultiValue::Exact(LayoutOverflow::Auto),
                        "unset + scrollable {other:?} computes to auto"
                    );
                } else {
                    assert_eq!(resolved, v, "unset + {other:?} stays unset");
                }
            }
            assert_eq!(v.resolve_computed(&MultiValue::Auto), v);
        }
        // An unset OTHER axis acts as the initial `visible`: an Exact self
        // resolves exactly as it would against Exact(Visible).
        for this in ALL_OVERFLOW {
            let v = MultiValue::Exact(this);
            for other in keywords {
                assert_eq!(
                    v.resolve_computed(&other),
                    v.resolve_computed(&MultiValue::Exact(LayoutOverflow::Visible)),
                    "{this:?} vs unset {other:?}"
                );
            }
        }
    }

    #[test]
    fn overflow_resolve_computed_is_idempotent() {
        for this in ALL_OVERFLOW {
            for other in ALL_OVERFLOW {
                let other_mv = MultiValue::Exact(other);
                let once = MultiValue::Exact(this).resolve_computed(&other_mv);
                let twice = once.resolve_computed(&other_mv);
                assert_eq!(once, twice, "resolve_computed({this:?}, {other:?}) twice");
            }
        }
    }

    // =====================================================================
    // MultiValue<LayoutPosition> / MultiValue<LayoutFloat>
    // =====================================================================

    #[test]
    fn position_is_absolute_or_fixed_only_for_absolute_and_fixed() {
        let all = [
            LayoutPosition::Static,
            LayoutPosition::Relative,
            LayoutPosition::Absolute,
            LayoutPosition::Fixed,
            LayoutPosition::Sticky,
        ];
        for p in all {
            assert_eq!(
                MultiValue::Exact(p).is_absolute_or_fixed(),
                matches!(p, LayoutPosition::Absolute | LayoutPosition::Fixed),
                "{p:?}"
            );
        }
        // Keyword variants carry no position → never out-of-flow.
        assert!(!MultiValue::<LayoutPosition>::Auto.is_absolute_or_fixed());
        assert!(!MultiValue::<LayoutPosition>::Initial.is_absolute_or_fixed());
        assert!(!MultiValue::<LayoutPosition>::Inherit.is_absolute_or_fixed());
    }

    #[test]
    fn float_is_none_treats_every_keyword_variant_as_not_floated() {
        assert!(MultiValue::Exact(LayoutFloat::None).is_none());
        assert!(!MultiValue::Exact(LayoutFloat::Left).is_none());
        assert!(!MultiValue::Exact(LayoutFloat::Right).is_none());
        // Unlike the overflow predicates, `is_none` deliberately folds the keyword
        // variants in: an unset float is not a float.
        assert!(MultiValue::<LayoutFloat>::Auto.is_none());
        assert!(MultiValue::<LayoutFloat>::Initial.is_none());
        assert!(MultiValue::<LayoutFloat>::Inherit.is_none());
        assert!(MultiValue::<LayoutFloat>::default().is_none());
    }

    // =====================================================================
    // blockify_display / get_computed_display
    // =====================================================================

    #[test]
    fn blockify_display_follows_the_css_display_3_table() {
        for d in ALL_DISPLAY {
            let want = match d {
                LayoutDisplay::Inline | LayoutDisplay::InlineBlock => LayoutDisplay::Block,
                LayoutDisplay::InlineFlex => LayoutDisplay::Flex,
                LayoutDisplay::InlineTable => LayoutDisplay::Table,
                LayoutDisplay::InlineGrid => LayoutDisplay::Grid,
                LayoutDisplay::TableRowGroup
                | LayoutDisplay::TableColumn
                | LayoutDisplay::TableColumnGroup
                | LayoutDisplay::TableHeaderGroup
                | LayoutDisplay::TableFooterGroup
                | LayoutDisplay::TableRow
                | LayoutDisplay::TableCell
                | LayoutDisplay::TableCaption => LayoutDisplay::Block,
                // css-display-3 §2.7: run-in blockifies to block.
                LayoutDisplay::RunIn => LayoutDisplay::Block,
                other => other,
            };
            assert_eq!(blockify_display(d), want, "blockify_display({d:?})");
        }
    }

    #[test]
    fn blockify_display_is_idempotent_and_never_produces_an_inline_level_value() {
        for d in ALL_DISPLAY {
            let once = blockify_display(d);
            assert_eq!(
                blockify_display(once),
                once,
                "blockify_display is not idempotent for {d:?}"
            );
            assert!(
                !matches!(
                    once,
                    LayoutDisplay::Inline
                        | LayoutDisplay::InlineBlock
                        | LayoutDisplay::InlineFlex
                        | LayoutDisplay::InlineTable
                        | LayoutDisplay::InlineGrid
                ),
                "blockified {d:?} is still inline-level: {once:?}"
            );
        }
    }

    #[test]
    fn get_computed_display_keeps_none_regardless_of_the_flags() {
        // display:none boxes are never generated, so no flag may resurrect them.
        for flags in 0_u8..16 {
            let got = get_computed_display(
                LayoutDisplay::None,
                flags & 1 != 0,
                flags & 2 != 0,
                flags & 4 != 0,
                flags & 8 != 0,
            );
            assert_eq!(got, LayoutDisplay::None, "flags={flags:#06b}");
        }
    }

    #[test]
    fn get_computed_display_is_the_identity_when_no_flag_is_set() {
        for d in ALL_DISPLAY {
            assert_eq!(
                get_computed_display(d, false, false, false, false),
                d,
                "an in-flow, non-root, non-flex-child box keeps its specified display ({d:?})"
            );
        }
    }

    #[test]
    fn get_computed_display_blockifies_whenever_any_flag_is_set() {
        for d in ALL_DISPLAY {
            if d == LayoutDisplay::None {
                continue; // covered by the dedicated None test
            }
            // Each of the four flags on its own must blockify, and so must every
            // combination of them.
            for flags in 1_u8..16 {
                let got = get_computed_display(
                    d,
                    flags & 1 != 0,
                    flags & 2 != 0,
                    flags & 4 != 0,
                    flags & 8 != 0,
                );
                assert_eq!(
                    got,
                    blockify_display(d),
                    "get_computed_display({d:?}, flags={flags:#06b})"
                );
            }
        }
    }

    // =====================================================================
    // Fragmentation predicates
    // =====================================================================

    #[test]
    fn is_forced_page_break_covers_exactly_the_forcing_keywords() {
        for pb in ALL_PAGE_BREAK {
            let want = matches!(
                pb,
                PageBreak::Always
                    | PageBreak::Page
                    | PageBreak::Left
                    | PageBreak::Right
                    | PageBreak::Recto
                    | PageBreak::Verso
                    | PageBreak::All
            );
            assert_eq!(is_forced_page_break(pb), want, "{pb:?}");
        }
        // `column` forces a *column* break, not a page break.
        assert!(!is_forced_page_break(PageBreak::Column));
        assert!(!is_forced_page_break(PageBreak::Auto));
        assert!(!is_forced_page_break(PageBreak::default()));
    }

    #[test]
    fn is_avoid_page_break_covers_exactly_avoid_and_avoid_page() {
        for pb in ALL_PAGE_BREAK {
            let want = matches!(pb, PageBreak::Avoid | PageBreak::AvoidPage);
            assert_eq!(is_avoid_page_break(&pb), want, "{pb:?}");
        }
        // `avoid-column` avoids a column break, not a page break.
        assert!(!is_avoid_page_break(&PageBreak::AvoidColumn));
    }

    #[test]
    fn forced_and_avoid_page_break_are_never_both_true() {
        for pb in ALL_PAGE_BREAK {
            assert!(
                !(is_forced_page_break(pb) && is_avoid_page_break(&pb)),
                "{pb:?} is simultaneously forced and avoided"
            );
        }
    }

    #[test]
    fn is_avoid_break_inside_is_true_for_every_variant_except_auto() {
        for bi in ALL_BREAK_INSIDE {
            assert_eq!(
                is_avoid_break_inside(&bi),
                bi != BreakInside::Auto,
                "{bi:?}"
            );
        }
        assert!(!is_avoid_break_inside(&BreakInside::default()));
    }

    // =====================================================================
    // ComputedScrollbarStyle::from_ua_resolved
    // =====================================================================

    fn ua(
        width: LayoutScrollbarWidth,
        visibility: ScrollbarVisibilityMode,
        color: StyleScrollbarColor,
        delay_ms: u32,
        duration_ms: u32,
    ) -> ResolvedUaScrollbar {
        ResolvedUaScrollbar {
            color,
            width,
            visibility,
            fade_delay: ScrollbarFadeDelay { ms: delay_ms },
            fade_duration: ScrollbarFadeDuration { ms: duration_ms },
        }
    }

    #[test]
    fn from_ua_resolved_holds_its_invariants_across_the_whole_width_visibility_matrix() {
        for width in ALL_SCROLLBAR_WIDTH {
            for visibility in ALL_VISIBILITY {
                let s = ComputedScrollbarStyle::from_ua_resolved(&ua(
                    width,
                    visibility,
                    StyleScrollbarColor::Auto,
                    0,
                    0,
                ));

                assert_eq!(s.width_mode, width);
                assert_eq!(s.visibility, visibility);

                let expected_visual = match width {
                    LayoutScrollbarWidth::Thin => SCROLLBAR_WIDTH_THIN,
                    LayoutScrollbarWidth::Auto => SCROLLBAR_WIDTH_AUTO,
                    LayoutScrollbarWidth::None => 0.0,
                };
                assert_eq!(s.visual_width_px, expected_visual, "{width:?}");

                // Only `WhenScrolling` is an overlay scrollbar. `Auto` is NOT.
                let is_overlay = visibility == ScrollbarVisibilityMode::WhenScrolling;
                assert_eq!(s.clip_to_container_border, is_overlay);
                assert_eq!(s.show_scroll_buttons, !is_overlay);
                assert_eq!(s.show_corner_rect, !is_overlay);
                if is_overlay {
                    assert_eq!(s.reserve_width_px, 0.0, "overlay reserves no layout space");
                    assert_eq!(s.scroll_button_size_px, 0.0);
                } else {
                    assert_eq!(s.reserve_width_px, s.visual_width_px);
                    assert_eq!(s.scroll_button_size_px, s.visual_width_px);
                }

                // Hover/active widths are always the visual width plus the expand delta.
                assert_eq!(
                    s.visual_width_px_hover,
                    Some(s.visual_width_px + SCROLLBAR_HOVER_EXPAND_PX)
                );
                assert_eq!(
                    s.visual_width_px_active,
                    Some(s.visual_width_px + SCROLLBAR_HOVER_EXPAND_PX)
                );
                assert!(s.reserve_width_px <= s.visual_width_px);
                assert!(s.visual_width_px.is_finite());
            }
        }
    }

    #[test]
    fn from_ua_resolved_saturates_the_hover_and_active_colour_maths_at_the_u8_boundaries() {
        // Max channels: +30 lighten / +40 alpha must saturate, not wrap or panic.
        let white = ColorU {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        };
        let s = ComputedScrollbarStyle::from_ua_resolved(&ua(
            LayoutScrollbarWidth::Auto,
            ScrollbarVisibilityMode::Always,
            StyleScrollbarColor::Custom(ScrollbarColorCustom {
                thumb: white,
                track: white,
            }),
            0,
            0,
        ));
        let hover = s.thumb_color_hover.expect("hover thumb colour");
        assert_eq!((hover.r, hover.g, hover.b, hover.a), (255, 255, 255, 255));
        let track_hover = s.track_color_hover.expect("hover track colour");
        assert_eq!(track_hover.a, 255);

        // Min channels: -15 darken must saturate at 0, and the active alpha is pinned
        // to 255 regardless of the source alpha.
        let black0 = ColorU {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        };
        let s = ComputedScrollbarStyle::from_ua_resolved(&ua(
            LayoutScrollbarWidth::Auto,
            ScrollbarVisibilityMode::Always,
            StyleScrollbarColor::Custom(ScrollbarColorCustom {
                thumb: black0,
                track: black0,
            }),
            0,
            0,
        ));
        let active = s.thumb_color_active.expect("active thumb colour");
        assert_eq!((active.r, active.g, active.b), (0, 0, 0));
        assert_eq!(active.a, 255, "the active thumb is always fully opaque");
        let hover = s.thumb_color_hover.expect("hover thumb colour");
        assert_eq!(
            (hover.r, hover.g, hover.b, hover.a),
            (
                THUMB_HOVER_LIGHTEN,
                THUMB_HOVER_LIGHTEN,
                THUMB_HOVER_LIGHTEN,
                THUMB_HOVER_ALPHA_ADD
            )
        );
    }

    #[test]
    fn from_ua_resolved_passes_extreme_fade_timings_through_without_overflow() {
        let s = ComputedScrollbarStyle::from_ua_resolved(&ua(
            LayoutScrollbarWidth::Thin,
            ScrollbarVisibilityMode::WhenScrolling,
            StyleScrollbarColor::Auto,
            u32::MAX,
            u32::MAX,
        ));
        assert_eq!(s.fade_delay_ms, u32::MAX);
        assert_eq!(s.fade_duration_ms, u32::MAX);

        let s = ComputedScrollbarStyle::from_ua_resolved(&ua(
            LayoutScrollbarWidth::Thin,
            ScrollbarVisibilityMode::WhenScrolling,
            StyleScrollbarColor::Auto,
            0,
            0,
        ));
        assert_eq!(s.fade_delay_ms, 0);
        assert_eq!(s.fade_duration_ms, 0);
    }

    #[test]
    fn from_ua_resolved_maps_scrollbar_color_auto_to_transparent() {
        let s = ComputedScrollbarStyle::from_ua_resolved(&ua(
            LayoutScrollbarWidth::Auto,
            ScrollbarVisibilityMode::Always,
            StyleScrollbarColor::Auto,
            0,
            0,
        ));
        assert_eq!(s.thumb_color, ColorU::TRANSPARENT);
        assert_eq!(s.track_color, ColorU::TRANSPARENT);
        assert_eq!(s.button_color, ColorU::TRANSPARENT);
        assert_eq!(s.corner_color, ColorU::TRANSPARENT);
    }

    #[test]
    fn computed_scrollbar_style_default_is_internally_consistent() {
        let d = ComputedScrollbarStyle::default();
        assert!(d.visual_width_px.is_finite() && d.visual_width_px >= 0.0);
        assert!(d.reserve_width_px.is_finite() && d.reserve_width_px >= 0.0);
        assert!(d.reserve_width_px <= d.visual_width_px);
        let overlay = d.visibility == ScrollbarVisibilityMode::WhenScrolling;
        assert_eq!(d.show_scroll_buttons, !overlay);
        assert_eq!(d.clip_to_container_border, overlay);
    }

    // =====================================================================
    // extract_color_from_background
    // =====================================================================

    #[test]
    fn extract_color_from_background_returns_the_solid_colour_verbatim() {
        for probe in [
            ColorU::TRANSPARENT,
            ColorU::BLACK,
            ColorU::WHITE,
            ColorU {
                r: 1,
                g: 2,
                b: 3,
                a: 4,
            },
            ColorU {
                r: 255,
                g: 0,
                b: 255,
                a: 0,
            },
        ] {
            assert_eq!(
                extract_color_from_background(&StyleBackgroundContent::Color(probe)),
                probe
            );
        }
    }

    #[test]
    fn extract_color_from_background_falls_back_to_transparent_for_non_colour_layers() {
        // An image layer has no solid colour to extract → transparent, not a panic.
        let img = StyleBackgroundContent::Image("does-not-exist.png".into());
        assert_eq!(extract_color_from_background(&img), ColorU::TRANSPARENT);
        // Empty / unicode image names are still just "not a colour".
        let empty = StyleBackgroundContent::Image(String::new().into());
        assert_eq!(extract_color_from_background(&empty), ColorU::TRANSPARENT);
        let unicode = StyleBackgroundContent::Image("картинка-🎉.png".into());
        assert_eq!(extract_color_from_background(&unicode), ColorU::TRANSPARENT);
    }

    // =====================================================================
    // get_scrollbar_info_from_layout
    // =====================================================================

    #[test]
    fn get_scrollbar_info_from_layout_defaults_to_no_scrollbars_when_layout_never_set_it() {
        let node = bare_layout_node(None);
        let got = get_scrollbar_info_from_layout(&node);
        assert!(!got.needs_horizontal);
        assert!(!got.needs_vertical);
        assert_eq!(got.scrollbar_width, 0.0);
        assert_eq!(got.scrollbar_height, 0.0);
        assert_eq!(got.visual_width_px, 0.0);
    }

    #[test]
    fn get_scrollbar_info_from_layout_returns_whatever_layout_stored_including_degenerate_floats() {
        let stored = ScrollbarRequirements {
            needs_horizontal: true,
            needs_vertical: true,
            bar_kind: crate::solver3::scrollbar::ScrollbarKind::Classic,
            scrollbar_width: f32::NAN,
            scrollbar_height: f32::INFINITY,
            visual_width_px: -1.0,
        };
        let got = get_scrollbar_info_from_layout(&bare_layout_node(Some(stored)));
        assert!(got.needs_horizontal && got.needs_vertical);
        assert!(got.scrollbar_width.is_nan(), "the getter must not sanitise");
        assert_eq!(got.scrollbar_height, f32::INFINITY);
        assert_eq!(got.visual_width_px, -1.0);
    }

    // =====================================================================
    // ResolvedFontChains
    // =====================================================================

    #[test]
    fn resolved_font_chains_empty_instance_answers_every_query_with_none() {
        let r = empty_chains();
        assert_eq!(r.len(), 0);
        assert!(r.is_empty());
        assert_eq!(r.font_refs_len(), 0);

        assert!(r.get(&FontChainKeyOrRef::Ref(0)).is_none());
        assert!(r.get_by_chain_key(&chain_key("Arial")).is_none());
        assert!(r.get_for_font_stack(&[]).is_none());
        assert!(r.get_for_font_ref(0).is_none());
        assert!(r.get_for_font_ref(usize::MAX).is_none());
        assert!(r.get_for_font_ref(usize::MAX / 2).is_none());

        assert!(r.clone().into_inner().is_empty());
        assert!(r.into_fontconfig_chains().is_empty());
    }

    #[test]
    fn resolved_font_chains_get_by_chain_key_round_trips_the_inserted_key() {
        let key = chain_key("Iosevka");
        let mut chains = HashMap::new();
        chains.insert(
            FontChainKeyOrRef::Chain(key.clone()),
            chain_with(Vec::new(), Vec::new()),
        );
        let r = ResolvedFontChains {
            chains,
            ..Default::default()
        };

        assert!(r.get_by_chain_key(&key).is_some());
        assert!(r.get(&FontChainKeyOrRef::Chain(key.clone())).is_some());
        // A key that differs only in weight is a different key.
        let heavier = FontChainKey {
            request: key.request.clone().with_weight_bucket(FcWeight::Bold),
            ..key.clone()
        };
        assert!(r.get_by_chain_key(&heavier).is_none());
        // …and so is one that differs only in the weight within a bucket (350 is not 400).
        let between = FontChainKey {
            request: key.request.clone().with_weight(350.0),
            ..key.clone()
        };
        assert!(r.get_by_chain_key(&between).is_none());
        // …and so is one that differs only in the italic flag.
        let italic = FontChainKey {
            request: key.request.clone().with_style(FontStyle::Italic),
            ..key
        };
        assert!(r.get_by_chain_key(&italic).is_none());
    }

    #[test]
    fn resolved_font_chains_counts_and_filters_ref_entries() {
        let mut chains = HashMap::new();
        chains.insert(
            FontChainKeyOrRef::Chain(chain_key("Arial")),
            chain_with(Vec::new(), Vec::new()),
        );
        chains.insert(
            FontChainKeyOrRef::Ref(0xDEAD_BEEF),
            chain_with(Vec::new(), Vec::new()),
        );
        chains.insert(
            FontChainKeyOrRef::Ref(usize::MAX),
            chain_with(Vec::new(), Vec::new()),
        );
        let r = ResolvedFontChains {
            chains,
            ..Default::default()
        };

        assert_eq!(r.len(), 3);
        assert!(!r.is_empty());
        assert_eq!(r.font_refs_len(), 2, "two Ref keys, one Chain key");
        assert!(r.get_for_font_ref(0xDEAD_BEEF).is_some());
        assert!(r.get_for_font_ref(usize::MAX).is_some());
        assert!(r.get_for_font_ref(0).is_none());

        // into_fontconfig_chains drops every Ref entry.
        let fc_only = r.into_fontconfig_chains();
        assert_eq!(fc_only.len(), 1);
        assert!(fc_only.contains_key(&chain_key("Arial")));
    }

    #[test]
    fn resolved_font_chains_get_for_font_stack_uses_the_canonical_selector_key() {
        let selectors = vec![FontSelector {
            family: "Arial".to_string(),
            request: FontRequest::default(),
            unicode_ranges: Vec::new(),
        }];
        let key = FontChainKey::from_selectors(&selectors);
        let mut chains = HashMap::new();
        chains.insert(
            FontChainKeyOrRef::Chain(key),
            chain_with(Vec::new(), Vec::new()),
        );
        let r = ResolvedFontChains {
            chains,
            ..Default::default()
        };

        assert!(r.get_for_font_stack(&selectors).is_some());
        // An empty stack must not accidentally alias the "Arial" key.
        assert!(r.get_for_font_stack(&[]).is_none());
    }

    // =====================================================================
    // collect_font_ids_from_chains / compute_fonts_to_load
    // =====================================================================

    #[test]
    fn collect_font_ids_from_chains_dedupes_across_groups_and_unicode_fallbacks() {
        let mut chains = HashMap::new();
        chains.insert(
            FontChainKeyOrRef::Chain(chain_key("Arial")),
            chain_with(
                vec![
                    CssFallbackGroup {
                        css_name: "Arial".to_string(),
                        fonts: vec![font_match(1, &[]), font_match(2, &[])],
                        script_fonts: Vec::new(),
                    },
                    CssFallbackGroup {
                        css_name: "sans-serif".to_string(),
                        // FontId(1) also appears in the first group.
                        fonts: vec![font_match(1, &[]), font_match(3, &[])],
                        script_fonts: Vec::new(),
                    },
                ],
                vec![font_match(3, &[]), font_match(u128::MAX, &[])],
            ),
        );
        let ids = collect_font_ids_from_chains(&ResolvedFontChains {
            chains,
            ..Default::default()
        });
        assert_eq!(ids.len(), 4, "ids 1, 2, 3 and u128::MAX, each exactly once");
        for probe in [1_u128, 2, 3, u128::MAX] {
            assert!(ids.contains(&FontId(probe)), "missing FontId({probe})");
        }
        assert!(!ids.contains(&FontId(0)));
    }

    #[test]
    fn collect_font_ids_from_chains_returns_empty_for_an_empty_or_fontless_chain_set() {
        assert!(collect_font_ids_from_chains(&empty_chains()).is_empty());

        // A chain that exists but carries no fonts at all (the empty-fc_cache result).
        let mut chains = HashMap::new();
        chains.insert(
            FontChainKeyOrRef::Chain(chain_key("Nonexistent")),
            chain_with(
                vec![CssFallbackGroup {
                    css_name: "Nonexistent".to_string(),
                    fonts: Vec::new(),
                    script_fonts: Vec::new(),
                }],
                Vec::new(),
            ),
        );
        assert!(collect_font_ids_from_chains(&ResolvedFontChains {
            chains,
            ..Default::default()
        })
        .is_empty());
    }

    #[test]
    fn compute_fonts_to_load_is_the_set_difference_and_bails_early_on_an_empty_requirement() {
        let a = FontId(0);
        let b = FontId(1);
        let c = FontId(u128::MAX);

        let empty: HashSet<FontId> = HashSet::new();
        let all: HashSet<FontId> = [a, b, c].into_iter().collect();
        let loaded_b: HashSet<FontId> = [b].into_iter().collect();

        // Nothing required → nothing to load, regardless of what is loaded.
        assert!(compute_fonts_to_load(&empty, &empty).is_empty());
        assert!(compute_fonts_to_load(&empty, &all).is_empty());

        // Nothing loaded → load everything.
        assert_eq!(compute_fonts_to_load(&all, &empty), all);

        // Partial overlap → only the missing ones.
        let todo = compute_fonts_to_load(&all, &loaded_b);
        assert_eq!(todo.len(), 2);
        assert!(todo.contains(&a) && todo.contains(&c));
        assert!(!todo.contains(&b));

        // Already-loaded is a superset → nothing to do (and no underflow).
        assert!(compute_fonts_to_load(&loaded_b, &all).is_empty());
        assert!(compute_fonts_to_load(&all, &all).is_empty());
    }

    // =====================================================================
    // prune_chain_to_used_chars
    // =====================================================================

    #[test]
    fn prune_chain_to_used_chars_keeps_the_first_match_of_every_group_when_nothing_is_needed() {
        let mut chain = chain_with(
            vec![
                CssFallbackGroup {
                    css_name: "A".to_string(),
                    fonts: vec![
                        font_match(1, &[(0, 0x10_FFFF)]),
                        font_match(2, &[]),
                        font_match(3, &[]),
                    ],
                    script_fonts: Vec::new(),
                },
                CssFallbackGroup {
                    css_name: "B".to_string(),
                    fonts: vec![font_match(4, &[]), font_match(5, &[])],
                    script_fonts: Vec::new(),
                },
            ],
            vec![font_match(6, &[(0x4E00, 0x9FFF)])],
        );

        prune_chain_to_used_chars(&mut chain, &std::collections::BTreeSet::new());

        // Nothing to cover → every group collapses to its single best match…
        assert_eq!(chain.css_fallbacks[0].fonts.len(), 1);
        assert_eq!(chain.css_fallbacks[0].fonts[0].id, FontId(1));
        assert_eq!(chain.css_fallbacks[1].fonts.len(), 1);
        assert_eq!(chain.css_fallbacks[1].fonts[0].id, FontId(4));
        // …and no unicode fallback can intersect an empty codepoint set.
        assert!(chain.unicode_fallbacks.is_empty());
    }

    #[test]
    fn prune_chain_to_used_chars_keeps_walking_until_every_codepoint_is_covered() {
        // 'é' (U+00E9) is only covered by the *second* font in the group.
        let mut chain = chain_with(
            vec![CssFallbackGroup {
                css_name: "A".to_string(),
                fonts: vec![
                    font_match(1, &[(0x20, 0x7F)]),     // ASCII only
                    font_match(2, &[(0x80, 0x24F)]),    // Latin-1 supplement + extended
                    font_match(3, &[(0x0, 0x10_FFFF)]), // everything (must be dropped)
                ],
                script_fonts: Vec::new(),
            }],
            Vec::new(),
        );
        let used: std::collections::BTreeSet<u32> = [0xE9_u32].into_iter().collect();

        prune_chain_to_used_chars(&mut chain, &used);

        assert_eq!(
            chain.css_fallbacks[0].fonts.len(),
            2,
            "walk stops as soon as the needed codepoints are covered"
        );
        assert_eq!(chain.css_fallbacks[0].fonts[1].id, FontId(2));
    }

    /// A face with the cmap of a big font (four thousand ranges) is asked the way the prune asks it: with a binary search over its
    /// sorted ranges, at the first and last code point of a range, one before the first and one after the last.
    #[test]
    fn prune_chain_to_used_chars_asks_the_ranges_of_a_face_with_a_big_cmap_exactly() {
        // 10 * i ..= 10 * i + 4 for i in 0..4000: a code point is drawn when its last digit is 0 to 4 and it is below 40_000.
        let big: Vec<(u32, u32)> = (0..4000).map(|i| (10 * i, 10 * i + 4)).collect();
        let drawn = |cp: u32| cp < 40_000 && cp % 10 <= 4;
        let group = || {
            chain_with(
                vec![CssFallbackGroup {
                    css_name: "A".to_string(),
                    fonts: vec![font_match(1, &big), font_match(2, &[(0, 0x10_FFFF)])],
                    script_fonts: Vec::new(),
                }],
                Vec::new(),
            )
        };
        for cp in [0, 4, 5, 9, 10, 13, 39_990, 39_994, 39_995, 40_000, 0x10_FFFF] {
            let mut chain = group();
            let used: std::collections::BTreeSet<u32> = [cp].into_iter().collect();
            prune_chain_to_used_chars(&mut chain, &used);
            // The first face keeps the group at one face when it draws the code point; otherwise the walk goes on to the second.
            let kept = chain.css_fallbacks[0].fonts.len();
            assert_eq!(kept, if drawn(cp) { 1 } else { 2 }, "U+{cp:04X}: the faces kept");
        }
    }

    #[test]
    fn prune_chain_to_used_chars_keeps_the_whole_group_when_nothing_ever_covers_the_codepoint() {
        let mut chain = chain_with(
            vec![CssFallbackGroup {
                css_name: "A".to_string(),
                fonts: vec![
                    font_match(1, &[(0x20, 0x7F)]),
                    font_match(2, &[(0x20, 0x7F)]),
                ],
                script_fonts: Vec::new(),
            }],
            vec![font_match(3, &[(0x20, 0x7F)])],
        );
        // A codepoint no font claims — and the numeric boundary of the u32 space.
        let used: std::collections::BTreeSet<u32> = [u32::MAX].into_iter().collect();

        prune_chain_to_used_chars(&mut chain, &used);

        assert_eq!(
            chain.css_fallbacks[0].fonts.len(),
            2,
            "an uncoverable codepoint must not silently drop CSS fonts"
        );
        assert!(
            chain.unicode_fallbacks.is_empty(),
            "no unicode fallback intersects U+FFFFFFFF"
        );
    }

    #[test]
    fn prune_chain_to_used_chars_treats_unicode_ranges_as_inclusive_on_both_ends() {
        for probe in [0x4E00_u32, 0x9FFF] {
            let mut chain = chain_with(
                Vec::new(),
                vec![
                    font_match(1, &[(0x4E00, 0x9FFF)]),
                    font_match(2, &[(0x20, 0x7F)]),
                ],
            );
            let used: std::collections::BTreeSet<u32> = [probe].into_iter().collect();
            prune_chain_to_used_chars(&mut chain, &used);
            assert_eq!(
                chain.unicode_fallbacks.len(),
                1,
                "U+{probe:04X} is inside the inclusive CJK range"
            );
            assert_eq!(chain.unicode_fallbacks[0].fonts.len(), 1);
            assert_eq!(chain.unicode_fallbacks[0].fonts[0].id, FontId(1));
        }
        // One past each end of the range → no intersection.
        for probe in [0x4DFF_u32, 0xA000] {
            let mut chain = chain_with(Vec::new(), vec![font_match(1, &[(0x4E00, 0x9FFF)])]);
            let used: std::collections::BTreeSet<u32> = [probe].into_iter().collect();
            prune_chain_to_used_chars(&mut chain, &used);
            assert!(chain.unicode_fallbacks.is_empty(), "U+{probe:04X}");
        }
    }

    #[test]
    fn prune_chain_to_used_chars_survives_empty_chains_and_empty_groups() {
        let mut empty = chain_with(Vec::new(), Vec::new());
        prune_chain_to_used_chars(&mut empty, &std::collections::BTreeSet::new());
        assert!(empty.css_fallbacks.is_empty());
        assert!(empty.unicode_fallbacks.is_empty());

        // A group with zero fonts is skipped rather than truncated to a phantom entry.
        let mut fontless = chain_with(
            vec![CssFallbackGroup {
                css_name: "A".to_string(),
                fonts: Vec::new(),
                script_fonts: Vec::new(),
            }],
            Vec::new(),
        );
        let used: std::collections::BTreeSet<u32> = [0x1F389_u32].into_iter().collect();
        prune_chain_to_used_chars(&mut fontless, &used);
        assert_eq!(fontless.css_fallbacks.len(), 1);
        assert!(fontless.css_fallbacks[0].fonts.is_empty());
    }

    // =====================================================================
    // build_font_selector_stack
    // =====================================================================

    #[test]
    fn build_font_selector_stack_always_appends_the_three_generic_fallbacks() {
        let families = StyleFontFamilyVec::from_vec(Vec::new());
        let stack = build_font_selector_stack(&families, None, FcWeight::Normal, FontStyle::Normal);

        let names: Vec<&str> = stack.iter().map(|s| s.family.as_str()).collect();
        assert_eq!(names, ["sans-serif", "serif", "monospace"]);
        for s in &stack {
            assert_eq!(s.request.fc_weight(), FcWeight::Normal);
            assert_eq!(s.request.style, FontStyle::Normal);
        }
    }

    /// Two DIFFERENT documents must not share a style answer for the same
    /// `NodeId`.
    ///
    /// This exists because of a bug it would have caught. An
    /// `Arc<StyleProperties>` memo (worth a measured 6.3 MB of peak heap)
    /// was written keyed on `ptr::from_ref(styled_dom) as usize` as the
    /// document identity. A pointer address is not an identity: a
    /// `StyledDom` is created, rendered, dropped, and the next one lands at
    /// the same address — so the second document was served the first
    /// one's cached styles. Sixteen reftests went red.
    ///
    /// Every per-node style cache added here must keep this green. It
    /// asserts CONCRETE VALUES (11px, 29px) rather than mere inequality, so
    /// it cannot pass by both sides being equally wrong.
    ///
    /// Its control is the incident itself rather than a synthetic break:
    /// the pointer-keyed memo really was written, really did compile and
    /// pass every lib test, and really did turn sixteen reftests red. This
    /// asserts the axis those reftests were the only thing watching.
    #[test]
    fn two_documents_do_not_share_a_style_answer_for_the_same_node_id() {
        use azul_core::dom::Dom;
        use azul_css::props::basic::PhysicalSize;

        fn resolve(css: &str) -> f32 {
            let mut dom = Dom::create_body().with_child(Dom::create_div());
            let styled = StyledDom::create(&mut dom, Css::from_string(css.into()));
            get_style_properties(
                &styled,
                NodeId::new(1),
                None,
                PhysicalSize::new(800.0, 600.0),
            )
            .font_size_px
            // `styled` is dropped here on purpose: the NEXT call may well
            // reuse this exact allocation, which is the aliasing hazard.
        }

        let a = resolve("div { font-size: 11px; }");
        let b = resolve("div { font-size: 29px; }");
        assert!(
            (a - 11.0).abs() < 0.5,
            "first document must resolve to its OWN 11px, got {a}"
        );
        assert!(
            (b - 29.0).abs() < 0.5,
            "second document must resolve to its OWN 29px, got {b} — if this is 11 the second \
             document was served the first one's cached style, which is what a pointer-address \
             cache key does once the allocator reuses the address"
        );
    }

    #[test]
    fn build_font_selector_stack_puts_the_authored_families_first() {
        let families = StyleFontFamilyVec::from_vec(vec![
            StyleFontFamily::System("Iosevka".to_string().into()),
            StyleFontFamily::System("Menlo".to_string().into()),
        ]);
        let stack = build_font_selector_stack(&families, None, FcWeight::Bold, FontStyle::Italic);

        assert_eq!(stack.len(), 5, "2 authored + 3 generic fallbacks");
        assert_eq!(stack[0].family, "Iosevka");
        assert_eq!(stack[1].family, "Menlo");
        // Authored families carry the requested weight/style…
        assert_eq!(stack[0].request.fc_weight(), FcWeight::Bold);
        assert_eq!(stack[0].request.style, FontStyle::Italic);
        // …while the appended generics are always the neutral Normal/Normal.
        assert_eq!(stack[4].family, "monospace");
        assert_eq!(stack[4].request.fc_weight(), FcWeight::Normal);
        assert_eq!(stack[4].request.style, FontStyle::Normal);
    }

    #[test]
    fn font_stack_memo_returns_what_the_builder_would_have_built() {
        let families = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System(
            "Iosevka".to_string().into(),
        )]);
        let direct =
            build_font_selector_stack(&families, None, FcWeight::Normal, FontStyle::Normal);
        // Twice: the first call fills the memo, the second must be served
        // from it — and both must equal the unmemoised build.
        let mut memo = FontStackMemo::default();
        for _ in 0..2 {
            let memoed = build_font_selector_stack_memo(
                &mut memo,
                &families,
                None,
                FcWeight::Normal,
                FontStyle::Normal,
            );
            assert_eq!(memoed, direct, "the memo must not alter the stack");
        }
    }

    /// NEGATIVE CONTROL for the memo key.
    ///
    /// A memo whose key omits an input silently serves the previous
    /// document's fonts — the same class of defect as the font-resolver
    /// skip (see `changing_the_font_family_still_resolves_after_the_skip`).
    /// Each case below changes exactly ONE input and requires the result to
    /// change; if the key ever loses a field, the corresponding case fails.
    #[test]
    fn font_stack_memo_is_keyed_on_every_input_it_reads() {
        let iosevka = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System(
            "Iosevka".to_string().into(),
        )]);
        let menlo =
            StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System("Menlo".to_string().into())]);

        // ONE memo for every case: what each case asks must not be answered from the entry of
        // another.
        let mut memo = FontStackMemo::default();
        let base = build_font_selector_stack_memo(
            &mut memo,
            &iosevka,
            None,
            FcWeight::Normal,
            FontStyle::Normal,
        );
        assert_eq!(base[0].family, "Iosevka");

        // 1. different FAMILY
        let other_family = build_font_selector_stack_memo(
            &mut memo,
            &menlo,
            None,
            FcWeight::Normal,
            FontStyle::Normal,
        );
        assert_eq!(
            other_family[0].family, "Menlo",
            "a different family must not be served the memoised stack"
        );

        // 2. different WEIGHT
        let bold = build_font_selector_stack_memo(
            &mut memo,
            &iosevka,
            None,
            FcWeight::Bold,
            FontStyle::Normal,
        );
        assert_eq!(
            bold[0].request.fc_weight(),
            FcWeight::Bold,
            "weight is part of every FontSelector, so it must be part of the key"
        );

        // 3. different STYLE
        let italic = build_font_selector_stack_memo(
            &mut memo,
            &iosevka,
            None,
            FcWeight::Normal,
            FontStyle::Italic,
        );
        assert_eq!(
            italic[0].request.style,
            FontStyle::Italic,
            "style is part of every FontSelector, so it must be part of the key"
        );

        // 4. different PLATFORM — only observable through a system font, whose fallback chain is
        //    platform-specific (`system:monospace`: `system:ui` is the `system-ui` generic on
        //    every platform, the font cache resolves it).
        let sys = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System(
            "system:monospace".to_string().into(),
        )]);
        let mac = build_font_selector_stack_memo(
            &mut memo,
            &sys,
            Some(&azul_css::system::Platform::MacOs),
            FcWeight::Normal,
            FontStyle::Normal,
        );
        let win = build_font_selector_stack_memo(
            &mut memo,
            &sys,
            Some(&azul_css::system::Platform::Windows),
            FcWeight::Normal,
            FontStyle::Normal,
        );
        assert_ne!(
            mac[0].family, win[0].family,
            "the platform selects the system fallback chain, so it must be part of the key — got \
             {:?} for both",
            mac[0].family
        );
    }

    #[test]
    fn build_font_selector_stack_expands_the_system_magic_string_like_the_typed_variant() {
        // "system:ui" as a plain family STRING (the widget const-table idiom)
        // must expand to the same platform chain as SystemType(Ui) — no
        // fontconfig database knows a family literally called "system:ui".
        let typed = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::SystemType(
            azul_css::system::SystemFontType::Ui,
        )]);
        let magic = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System(
            "system:ui".to_string().into(),
        )]);

        let typed_stack =
            build_font_selector_stack(&typed, None, FcWeight::Normal, FontStyle::Normal);
        let magic_stack =
            build_font_selector_stack(&magic, None, FcWeight::Normal, FontStyle::Normal);

        let typed_families: Vec<&str> = typed_stack.iter().map(|s| s.family.as_str()).collect();
        let magic_families: Vec<&str> = magic_stack.iter().map(|s| s.family.as_str()).collect();
        assert_eq!(
            magic_families, typed_families,
            "both spellings expand identically"
        );
        assert!(
            !magic_families.contains(&"system:ui"),
            "the literal magic string must never reach fontconfig: {magic_families:?}"
        );

        // "system:ui:bold" carries the bold weight exactly like the variant.
        let bold = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System(
            "system:ui:bold".to_string().into(),
        )]);
        let bold_stack =
            build_font_selector_stack(&bold, None, FcWeight::Normal, FontStyle::Normal);
        assert_eq!(bold_stack[0].request.fc_weight(), FcWeight::Bold);
    }

    /// The OS UI font is ONE generic (SYSUI8): the widgets' `system:ui`
    /// role (both spellings, and the bold one at 700), CSS `system-ui`, and
    /// on Apple platforms `BlinkMacSystemFont` (Chrome) and `-apple-system`
    /// (Safari) all become the `system-ui` selector, which the font cache
    /// resolves to the OS UI font (`font::loading::browser_generic_families`).
    /// Elsewhere the two Apple names are ordinary (missing) families, as in
    /// Chrome.
    #[test]
    fn the_system_ui_font_is_one_generic_whatever_its_spelling() {
        let mac = azul_css::system::Platform::MacOs;
        let stack_of = |name: &str, platform: &azul_css::system::Platform| {
            let families = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System(
                name.to_string().into(),
            )]);
            build_font_selector_stack(
                &families,
                Some(platform),
                FcWeight::Normal,
                FontStyle::Normal,
            )
        };
        for name in [
            "system:ui",
            "system-ui",
            "BlinkMacSystemFont",
            "-apple-system",
        ] {
            let stack = stack_of(name, &mac);
            assert_eq!(stack[0].family, "system-ui", "{name}: {stack:?}");
            assert_eq!(stack[0].request.fc_weight(), FcWeight::Normal, "{name}");
            assert!(
                stack[1..].iter().all(|s| s.family != "system-ui"),
                "{name}: one selector: {stack:?}"
            );
        }
        let typed = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::SystemType(
            azul_css::system::SystemFontType::UiBold,
        )]);
        let bold =
            build_font_selector_stack(&typed, Some(&mac), FcWeight::Normal, FontStyle::Normal);
        assert_eq!(bold[0].family, "system-ui");
        assert_eq!(
            bold[0].request.fc_weight(),
            FcWeight::Bold,
            "system:ui:bold is the UI font at 700"
        );
        assert_eq!(bold[0].request.weight.to_f32(), 700.0);

        let windows = azul_css::system::Platform::Windows;
        assert_eq!(stack_of("system:ui", &windows)[0].family, "system-ui");
        assert_eq!(
            stack_of("BlinkMacSystemFont", &windows)[0].family,
            "BlinkMacSystemFont",
            "an Apple name is a plain family elsewhere"
        );
    }

    /// Under the app theme flora the `system:` TEXT roles - the UI, a title,
    /// a menu, a caption, the serif - are set in flora's hand: EB Garamond
    /// (the bundled face, `text3::ui_fonts`), then Georgia. Monospace keeps
    /// the platform's face and a named family stays the author's; flat keeps
    /// the OS UI font. A styled DOM carries the context it was cascaded
    /// under, so the stack a run shapes with follows that theme - and the
    /// stack memo must not hand one theme's stack to the other.
    #[test]
    fn under_flora_the_system_text_roles_are_set_in_eb_garamond() {
        use azul_css::dynamic_selector::DynamicSelectorContext;
        let first_family = |theme: &str, family: &str| -> String {
            let css = format!("font-family: {family};");
            let dom = Dom::create_body().with_child(
                Dom::create_p()
                    .with_css(&css)
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("Aa")),
            );
            let ctx = DynamicSelectorContext::default().with_app_theme(theme);
            let sd = StyledDom::create_from_dom_with_context(dom, Some(ctx));
            // body > p > "Aa": the text node inherits the paragraph's family.
            let props =
                get_style_properties(&sd, NodeId::new(2), None, PhysicalSize::new(800.0, 600.0));
            match props.font_stack {
                FontStack::Stack(stack) => stack[0].family.clone(),
                FontStack::Ref(_) => panic!("{family}: a font reference, not a stack"),
            }
        };
        assert_eq!(first_family("flat", "system:ui"), "system-ui", "flat keeps the OS UI font");
        for role in [
            "system:ui",
            "system:ui:bold",
            "system:serif",
            "system:serif:bold",
            "system:title",
            "system:title:bold",
            "system:menu",
            "system:small",
        ] {
            assert_eq!(first_family("flora", role), "EB Garamond", "{role} under flora");
            assert_eq!(first_family("flora:green", role), "EB Garamond", "{role} under a spin");
        }
        assert_eq!(
            first_family("flat", "system:ui"),
            "system-ui",
            "the memo keeps flat's stack apart from flora's"
        );
        assert_ne!(
            first_family("flora", "system:monospace"),
            "EB Garamond",
            "code keeps a monospace face"
        );
        assert_eq!(first_family("flora", "Menlo"), "Menlo", "a named family is the author's");
    }

    /// A UA's default serif is the UA's to choose (a browser's "serif font"
    /// setting), and flora's is its reading hand: under flora a generic
    /// `serif` - what a feed article, a book page or a mail names, and the
    /// default of text that names nothing - is set in EB Garamond, then
    /// Georgia. Flat keeps the platform's serif; `sans-serif` and
    /// `monospace` stay what they are under every theme.
    #[test]
    fn under_flora_the_generic_serif_is_eb_garamond() {
        use azul_css::dynamic_selector::DynamicSelectorContext;
        let stack = |theme: &str, family: &str| -> Vec<String> {
            let css = format!("font-family: {family};");
            let dom = Dom::create_body().with_child(
                Dom::create_p()
                    .with_css(&css)
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("Aa")),
            );
            let ctx = DynamicSelectorContext::default().with_app_theme(theme);
            let sd = StyledDom::create_from_dom_with_context(dom, Some(ctx));
            let props =
                get_style_properties(&sd, NodeId::new(2), None, PhysicalSize::new(800.0, 600.0));
            match props.font_stack {
                FontStack::Stack(stack) => stack.into_iter().map(|s| s.family).collect(),
                FontStack::Ref(_) => panic!("{family}: a font reference, not a stack"),
            }
        };
        assert_eq!(stack("flat", "serif")[0], "serif", "flat keeps the platform's serif");
        let flora = stack("flora", "serif");
        assert_eq!(flora[0], "EB Garamond", "{flora:?}");
        assert_eq!(flora[1], "Georgia", "{flora:?}");
        assert_eq!(stack("flora:gold", "serif")[0], "EB Garamond", "a spin");
        let article = stack("flora", "Charter, serif");
        assert_eq!(article[0], "Charter", "a named family first: {article:?}");
        assert_eq!(article[1], "EB Garamond", "then flora's serif: {article:?}");
        assert_eq!(stack("flora", "sans-serif")[0], "sans-serif", "a sans stays a sans");
        assert_eq!(stack("flora", "monospace")[0], "monospace");
        assert_eq!(stack("flat", "serif")[0], "serif", "the memo keeps the themes apart");
    }

    #[test]
    fn build_font_selector_stack_does_not_duplicate_a_generic_the_author_already_listed() {
        // Case-insensitive: "MONOSPACE" must suppress the "monospace" fallback.
        let families = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System(
            "MONOSPACE".to_string().into(),
        )]);
        let stack = build_font_selector_stack(&families, None, FcWeight::Normal, FontStyle::Normal);

        assert_eq!(stack.len(), 3, "MONOSPACE + sans-serif + serif");
        assert_eq!(stack[0].family, "MONOSPACE");
        let lower: Vec<String> = stack.iter().map(|s| s.family.to_lowercase()).collect();
        assert_eq!(
            lower.iter().filter(|f| f.as_str() == "monospace").count(),
            1,
            "the generic must appear exactly once"
        );

        // All three generics authored → nothing is appended.
        let families = StyleFontFamilyVec::from_vec(vec![
            StyleFontFamily::System("serif".to_string().into()),
            StyleFontFamily::System("Sans-Serif".to_string().into()),
            StyleFontFamily::System("monospace".to_string().into()),
        ]);
        let stack = build_font_selector_stack(&families, None, FcWeight::Normal, FontStyle::Normal);
        assert_eq!(stack.len(), 3);
    }

    #[test]
    fn build_font_selector_stack_passes_hostile_family_names_through_untouched() {
        let huge = "A".repeat(10_000);
        let families = StyleFontFamilyVec::from_vec(vec![
            StyleFontFamily::System(String::new().into()),
            StyleFontFamily::System("  \t\n  ".to_string().into()),
            StyleFontFamily::System("Ｍ🎉 ǝɔɐɟdʎʇ — «Шрифт»".to_string().into()),
            StyleFontFamily::System(huge.clone().into()),
        ]);
        let stack = build_font_selector_stack(&families, None, FcWeight::Normal, FontStyle::Normal);

        assert_eq!(stack.len(), 7, "4 authored + 3 generic fallbacks");
        assert_eq!(stack[0].family, "");
        assert_eq!(stack[2].family, "Ｍ🎉 ǝɔɐɟdʎʇ — «Шрифт»");
        assert_eq!(stack[3].family.len(), huge.len());
        assert_eq!(stack[6].family, "monospace");
    }

    // =====================================================================
    // Font chain resolution against an empty FcFontCache
    // =====================================================================

    #[test]
    fn resolve_font_chains_yields_nothing_for_an_empty_or_degenerate_collection() {
        let fc = FcFontCache::default();

        let collected = CollectedFontStacks {
            font_stacks: Vec::new(),
            hash_to_index: HashMap::new(),
            font_refs: HashMap::new(),
        };
        assert!(resolve_font_chains(&collected, &fc, Some(&[])).is_empty());

        // An empty *inner* stack is skipped, not turned into a phantom chain.
        let collected = CollectedFontStacks {
            font_stacks: vec![Vec::new()],
            hash_to_index: HashMap::new(),
            font_refs: HashMap::new(),
        };
        assert!(resolve_font_chains(&collected, &fc, Some(&[])).is_empty());
    }

    // =====================================================================
    // Font-size resolution against a real StyledDom
    // =====================================================================

    #[test]
    fn font_size_getters_return_the_default_for_an_unstyled_dom() {
        let sd = StyledDom::default();
        let root = NodeId::new(0);
        let st = normal();

        assert_eq!(get_element_font_size(&sd, root, &st), DEFAULT_FONT_SIZE);
        assert_eq!(get_root_font_size(&sd, &st), DEFAULT_FONT_SIZE);
        // The root has no parent → the parent size falls back to the default.
        assert_eq!(get_parent_font_size(&sd, root, &st), DEFAULT_FONT_SIZE);
        assert_eq!(
            resolve_font_size_slow(&sd, root, &st),
            DEFAULT_FONT_SIZE,
            "the slow path must agree with the memoised one"
        );
    }

    #[test]
    fn font_size_resolution_is_identical_on_the_normal_and_the_pseudo_state_paths() {
        // A non-normal state skips every compact-cache fast path; with no :hover rule
        // in the stylesheet it must still land on exactly the same pixel value.
        let sd = body_with_divs(1, "body { font-size: 32px; }");
        let child = NodeId::new(1);
        assert_eq!(
            get_element_font_size(&sd, child, &normal()),
            get_element_font_size(&sd, child, &hovered()),
        );
    }

    #[test]
    fn font_size_em_resolves_against_the_parent_and_not_the_default() {
        let sd = body_with_divs(1, "body { font-size: 32px; } div { font-size: 2em; }");
        let root = NodeId::new(0);
        let child = NodeId::new(1);

        assert_eq!(get_element_font_size(&sd, root, &state_of(&sd, root)), 32.0);
        assert_eq!(
            get_element_font_size(&sd, child, &state_of(&sd, child)),
            64.0,
            "2em under a 32px parent is 64px — resolving against DEFAULT_FONT_SIZE would give 32"
        );
        assert_eq!(
            get_parent_font_size(&sd, child, &state_of(&sd, child)),
            32.0
        );
        assert_eq!(get_root_font_size(&sd, &state_of(&sd, child)), 32.0);
    }

    #[test]
    fn font_size_getters_stay_finite_for_hostile_stylesheet_values() {
        // Zero, huge and negative authored font sizes must not produce NaN/inf, and
        // must not panic on the em-inheritance walk.
        for css in [
            "body { font-size: 0px; }",
            "body { font-size: 0; }",
            "body { font-size: 999999px; }",
            "body { font-size: -10px; }",
            "body { font-size: 1e30px; }",
            "div { font-size: 1000em; }",
            "div { font-size: 0em; }",
        ] {
            let sd = body_with_divs(1, css);
            for id in [NodeId::new(0), NodeId::new(1)] {
                let st = state_of(&sd, id);
                let px = get_element_font_size(&sd, id, &st);
                assert!(
                    px.is_finite(),
                    "{css:?} produced a non-finite font-size ({px}) on node {id:?}"
                );
                assert_eq!(
                    px,
                    resolve_font_size_slow(&sd, id, &st),
                    "memoised and slow paths disagree for {css:?}"
                );
            }
        }
    }

    #[test]
    fn font_size_resolution_walks_a_deep_ancestor_chain_without_recursing() {
        // resolve_font_size_slow used to self-recurse up the parent chain and blow the
        // stack. Build a 64-deep chain and check the iterative walk survives it.
        const DEPTH: usize = 64;
        let mut dom = Dom::create_div();
        for _ in 0..DEPTH {
            dom = Dom::create_div().with_children(vec![dom].into());
        }
        let mut root = Dom::create_body().with_children(vec![dom].into());
        let sd = StyledDom::create(&mut root, parse("body { font-size: 20px; }"));

        let deepest = NodeId::new(sd.node_data.len() - 1);
        let st = state_of(&sd, deepest);
        let px = get_element_font_size(&sd, deepest, &st);
        assert!(px.is_finite() && px > 0.0);
        assert_eq!(px, resolve_font_size_slow(&sd, deepest, &st));
    }

    /// The memoised font sizes (one top-down pass, restored for native
    /// builds) agree with the walk up the ancestor chain for every node of a
    /// page that nests px, em, rem and % sizes; a page with a viewport unit in
    /// a font size takes the walk until it knows the size it is laid out in.
    #[test]
    fn memoised_font_sizes_agree_with_the_ancestor_walk() {
        let mut dom = Dom::create_body().with_children(
            vec![Dom::create_div()
                .with_class("a".into())
                .with_children(
                    vec![
                        Dom::create_div().with_class("b".into()).with_children(
                            vec![Dom::create_div().with_class("c".into())].into(),
                        ),
                        Dom::create_div().with_class("d".into()),
                    ]
                    .into(),
                )]
            .into(),
        );
        let sd = StyledDom::create(
            &mut dom,
            parse(
                "body { font-size: 20px; } .a { font-size: 1.5em; } .b { font-size: 50%; } \
                 .c { font-size: 2rem; } .d { font-size: 13px; }",
            ),
        );
        for i in 0..sd.node_data.len() {
            let id = NodeId::new(i);
            let st = state_of(&sd, id);
            assert_eq!(
                get_element_font_size(&sd, id, &st),
                resolve_font_size_slow(&sd, id, &st) * get_effective_zoom(&sd, id),
                "node {i}"
            );
        }
        let by_class = |sd: &StyledDom, class: &str| {
            NodeId::new(
                sd.node_data
                    .as_container()
                    .internal
                    .iter()
                    .position(|n| n.has_class(class))
                    .expect("the node"),
            )
        };
        let b = by_class(&sd, "b");
        assert_eq!(get_element_font_size(&sd, b, &state_of(&sd, b)), 15.0, "50% of 1.5em of 20px");
        let c = by_class(&sd, "c");
        assert_eq!(
            get_element_font_size(&sd, c, &state_of(&sd, c)),
            40.0,
            "2rem of the root's 20px, whatever the parent's size"
        );

        let mut vw = Dom::create_body()
            .with_children(vec![Dom::create_div().with_class("v".into())].into());
        let sd = StyledDom::create(&mut vw, parse(".v { font-size: 2vw; }"));
        let v = by_class(&sd, "v");
        let viewport = PhysicalSize::new(1000.0, 500.0);
        assert_eq!(
            get_element_font_size_in_viewport(&sd, v, &state_of(&sd, v), viewport),
            20.0,
            "2vw of a 1000 px viewport, not the memo's zero viewport"
        );
        // ... and one that knows its size has it in pixels, for every reader.
        let mut sized = sd.clone();
        let named = sized.set_document_size(azul_core::geom::LogicalSize::new(1000.0, 500.0));
        assert!(named.contains(&v), "the node whose text has another size is named: {named:?}");
        assert_eq!(get_element_font_size(&sized, v, &state_of(&sized, v)), 20.0);
        assert!(
            sized
                .set_document_size(azul_core::geom::LogicalSize::new(1000.0, 900.0))
                .is_empty(),
            "no text of it is measured by the height"
        );
    }

    #[test]
    fn resolve_font_size_one_is_stable_under_nan_and_infinite_context_sizes() {
        // parent/root font sizes are f32 inputs the caller supplies; degenerate values
        // must not panic, and (with no authored font-size) must not leak into the result.
        let sd = StyledDom::default();
        let root = NodeId::new(0);
        let st = normal();
        for (parent, rootsz) in [
            (0.0_f32, 0.0_f32),
            (f32::NAN, f32::NAN),
            (f32::INFINITY, f32::NEG_INFINITY),
            (f32::MAX, f32::MIN),
            (-1.0, -1.0),
        ] {
            let px = resolve_font_size_one(
                &sd,
                root,
                &st,
                parent,
                rootsz,
                PhysicalSize::new(0.0, 0.0),
            );
            assert_eq!(
                px, DEFAULT_FONT_SIZE,
                "an unstyled node ignores the context and falls back to the default \
                 (parent={parent}, root={rootsz})"
            );
        }
    }

    // =====================================================================
    // Option<NodeId> getters — the None branch
    // =====================================================================

    #[test]
    fn optional_node_getters_return_their_documented_defaults_for_none() {
        let sd = StyledDom::default();

        assert_eq!(get_z_index(&sd, None), 0);
        assert!(is_z_index_auto(&sd, None));
        assert_eq!(get_break_before(&sd, None), PageBreak::Auto);
        assert_eq!(get_break_after(&sd, None), PageBreak::Auto);
        assert_eq!(get_break_inside(&sd, None), BreakInside::Auto);
        assert_eq!(get_orphans(&sd, None), 2);
        assert_eq!(get_widows(&sd, None), 2);
        assert_eq!(
            get_box_decoration_break(&sd, None),
            BoxDecorationBreak::Slice
        );
        assert_eq!(
            get_display_property(&sd, None),
            MultiValue::Exact(LayoutDisplay::Inline),
            "a missing node is treated as anonymous inline content"
        );
        assert_eq!(
            get_list_style_type(&sd, None),
            StyleListStyleType::default()
        );
        assert_eq!(
            get_list_style_position(&sd, None),
            StyleListStylePosition::default()
        );
        assert_eq!(get_caret_style(&sd, None).width, DEFAULT_CARET_WIDTH_PX);
        assert_eq!(
            get_caret_style(&sd, None).animation_duration,
            CssDuration::from_millis(DEFAULT_CARET_BLINK_MS)
        );
        let sel = get_selection_style(&sd, None, None);
        assert_eq!(sel.radius, 0.0);
        assert_eq!(sel.text_color, None);
    }

    /// `caret-animation-duration` has to reach the caret style in the UNIT the
    /// stylesheet used. A `5t` that arrived here as 5 *milliseconds* would blink
    /// ~16x too fast and would be indistinguishable, at this layer, from a
    /// deliberate wall-clock value.
    #[test]
    fn caret_animation_duration_preserves_the_unit_the_stylesheet_used() {
        let child = Some(NodeId::new(1));

        let sd = body_with_divs(1, "div { caret-animation-duration: 5t; }");
        assert_eq!(
            get_caret_style(&sd, child).animation_duration,
            CssDuration::from_ticks(5)
        );

        let sd = body_with_divs(1, "div { caret-animation-duration: 250ms; }");
        assert_eq!(
            get_caret_style(&sd, child).animation_duration,
            CssDuration::from_millis(250)
        );

        let sd = body_with_divs(1, "div { caret-animation-duration: 1s; }");
        assert_eq!(
            get_caret_style(&sd, child).animation_duration,
            CssDuration::from_millis(1000)
        );

        // 60 frames and 1000ms are the same span but NOT the same value: the
        // unit is preserved, not normalised.
        let sd = body_with_divs(1, "div { caret-animation-duration: 60t; }");
        assert_ne!(
            get_caret_style(&sd, child).animation_duration,
            CssDuration::from_millis(1000)
        );
    }

    /// `text_color` is the `::selection` colour the text pass must paint
    /// selected glyphs in. Both authorities have to arrive intact — a stylesheet
    /// `-azul-selection-color`, and the OS highlight colour when the stylesheet
    /// is silent — because the alternative (leaving glyphs their normal colour
    /// under an OPAQUE highlight) is dark-on-dark.
    #[test]
    fn selection_style_carries_the_css_text_colour_and_the_system_fallback() {
        let child = Some(NodeId::new(1));
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let green = ColorU {
            r: 0,
            g: 255,
            b: 0,
            a: 255,
        };

        let sd = body_with_divs(
            1,
            "div { -azul-selection-color: #ff0000; -azul-selection-background-color: #00ff00; }",
        );
        let sel = get_selection_style(&sd, child, None);
        assert_eq!(
            sel.text_color,
            Some(red),
            "the stylesheet is the top authority"
        );
        assert_eq!(sel.bg_color, green);
        assert_eq!(sel.text_color_or(ColorU::BLACK), red);

        // No stylesheet opinion: the system style answers for BOTH halves.
        let system = std::sync::Arc::new(azul_css::system::defaults::windows_11_light());
        let sd = body_with_divs(1, "");
        let sel = get_selection_style(&sd, child, Some(&system));
        assert_eq!(
            sel.text_color,
            Some(ColorU::new_rgb(255, 255, 255)),
            "the OS highlight text colour"
        );
        assert_eq!(sel.bg_color, ColorU::new_rgb(0, 120, 215));

        // The stylesheet still wins over the system style.
        let sd = body_with_divs(1, "div { -azul-selection-color: #ff0000; }");
        assert_eq!(
            get_selection_style(&sd, child, Some(&system)).text_color,
            Some(red)
        );
    }

    /// No authority at all ⇒ `None`, and the painter must leave the glyph's own
    /// colour untouched rather than substituting a default.
    #[test]
    fn selection_style_without_any_text_colour_keeps_the_normal_glyph_colour() {
        let sd = body_with_divs(1, "");
        let sel = get_selection_style(&sd, Some(NodeId::new(1)), None);
        assert_eq!(sel.text_color, None);

        let normal = ColorU {
            r: 17,
            g: 34,
            b: 51,
            a: 255,
        };
        assert_eq!(sel.text_color_or(normal), normal);
    }

    #[test]
    fn z_index_defaults_to_auto_and_reads_back_explicit_integers() {
        let sd = body_with_divs(1, "");
        let root = NodeId::new(0);
        assert_eq!(get_z_index(&sd, Some(root)), 0);
        assert!(is_z_index_auto(&sd, Some(root)));

        for (css, want) in [
            ("div { z-index: 0; }", 0_i32),
            ("div { z-index: 7; }", 7),
            ("div { z-index: -7; }", -7),
        ] {
            let sd = body_with_divs(1, css);
            let child = Some(NodeId::new(1));
            assert_eq!(get_z_index(&sd, child), want, "{css:?}");
            assert!(
                !is_z_index_auto(&sd, child),
                "an explicit integer is not auto ({css:?})"
            );
        }

        // `z-index: auto` reads back as 0 but is still reported as auto.
        let sd = body_with_divs(1, "div { z-index: auto; }");
        let child = Some(NodeId::new(1));
        assert_eq!(get_z_index(&sd, child), 0);
        assert!(is_z_index_auto(&sd, child));
    }

    #[test]
    fn z_index_reads_back_the_i16_encoding_boundaries_and_falls_through_above_them() {
        // The compact cache packs z-index into an i16 whose top four values are
        // sentinels (I16_SENTINEL_THRESHOLD = 32764). Values at or above the threshold
        // must be stored as the sentinel and re-read via the cascade, NOT truncated.
        for (css, want) in [
            ("div { z-index: 32763; }", 32_763_i32), // largest directly encodable
            ("div { z-index: -32768; }", -32_768),   // i16 lower bound
            ("div { z-index: 32764; }", 32_764),     // == threshold → sentinel → cascade
            ("div { z-index: 99999; }", 99_999),     // far above → sentinel → cascade
            ("div { z-index: 2147483647; }", i32::MAX),
        ] {
            let sd = body_with_divs(1, css);
            let child = Some(NodeId::new(1));
            assert_eq!(
                get_z_index(&sd, child),
                want,
                "{css:?} must survive the i16 compact encoding"
            );
            assert!(
                !is_z_index_auto(&sd, child),
                "an explicit (if huge) integer is not auto ({css:?})"
            );
        }
    }

    // =====================================================================
    // Border radius
    // =====================================================================

    #[test]
    fn border_radius_is_zero_by_default_for_every_degenerate_element_and_viewport_size() {
        let sd = StyledDom::default();
        let root = NodeId::new(0);
        let st = normal();

        let sizes = [
            (0.0_f32, 0.0_f32),
            (-100.0, -100.0),
            (f32::NAN, f32::NAN),
            (f32::INFINITY, f32::INFINITY),
            (f32::MAX, f32::MAX),
            (f32::MIN_POSITIVE, f32::MIN_POSITIVE),
        ];
        for (w, h) in sizes {
            let element = PhysicalSizeImport {
                width: w,
                height: h,
            };
            let viewport = LogicalSize::new(w, h);
            let r = get_border_radius(&sd, root, &st, element, viewport);
            assert_eq!(r.top_left, 0.0, "element=({w}, {h})");
            assert_eq!(r.top_right, 0.0, "element=({w}, {h})");
            assert_eq!(r.bottom_left, 0.0, "element=({w}, {h})");
            assert_eq!(r.bottom_right, 0.0, "element=({w}, {h})");
        }
    }

    #[test]
    fn border_radius_resolves_authored_pixels_on_both_the_normal_and_the_pseudo_path() {
        let sd = body_with_divs(1, "div { border-radius: 12px; }");
        let child = NodeId::new(1);
        let element = PhysicalSizeImport {
            width: 100.0,
            height: 50.0,
        };
        let viewport = LogicalSize::new(800.0, 600.0);

        for st in [normal(), hovered()] {
            let r = get_border_radius(&sd, child, &st, element, viewport);
            for corner in [r.top_left, r.top_right, r.bottom_left, r.bottom_right] {
                assert!(corner.is_finite(), "corner must stay finite");
                assert_eq!(corner, 12.0);
            }
        }

        let raw = get_style_border_radius(&sd, child, &normal());
        assert!(raw.top_left.number.get().is_finite());
    }

    #[test]
    fn border_radius_percentages_stay_finite_for_zero_and_infinite_element_sizes() {
        let sd = body_with_divs(1, "div { border-radius: 50%; }");
        let child = NodeId::new(1);
        let viewport = LogicalSize::new(0.0, 0.0);

        for (w, h) in [
            (0.0_f32, 0.0_f32),
            (f32::MAX, f32::MAX),
            (-10.0, -10.0),
            (f32::INFINITY, 1.0),
        ] {
            let element = PhysicalSizeImport {
                width: w,
                height: h,
            };
            // Only the pseudo-state path actually resolves the % (the compact cache
            // stores pre-resolved px), so exercise it explicitly.
            let r = get_border_radius(&sd, child, &hovered(), element, viewport);
            for corner in [r.top_left, r.top_right, r.bottom_left, r.bottom_right] {
                assert!(
                    !corner.is_nan(),
                    "a {w}x{h} element produced a NaN corner radius"
                );
            }
        }
    }

    /// CSS `zoom` scales every absolute length of the zoomed subtree (Chrome):
    /// the corner radii and the box shadow too, not only the box's size. (The
    /// outline's lengths are zoomed as well: `outline_test.rs`.)
    #[test]
    fn css_zoom_scales_border_radius_and_box_shadows() {
        let sd = body_with_divs(
            1,
            "div { zoom: 2; border-radius: 6px; box-shadow: 1px 2px 3px 4px black; }",
        );
        let child = NodeId::new(1);
        let element = PhysicalSizeImport {
            width: 100.0,
            height: 50.0,
        };
        let viewport = LogicalSize::new(800.0, 600.0);

        // The compact-cache fast path (normal state) and the cascade (hover).
        for st in [normal(), hovered()] {
            let r = get_border_radius(&sd, child, &st, element, viewport);
            for corner in [r.top_left, r.top_right, r.bottom_left, r.bottom_right] {
                assert_eq!(corner, 12.0, "a 6px radius under zoom: 2 is 12px");
            }
        }

        let shadows = get_box_shadows(&sd, child, &normal());
        assert_eq!(shadows.len(), 1, "one distinct shadow");
        let px = |v: &azul_css::props::basic::pixel::PixelValueNoPercent| {
            v.inner.to_pixels_internal(0.0, 16.0, 16.0)
        };
        let s = shadows[0];
        assert_eq!(
            [
                px(&s.offset_x),
                px(&s.offset_y),
                px(&s.blur_radius),
                px(&s.spread_radius)
            ],
            [2.0, 4.0, 6.0, 8.0],
            "a 1px 2px 3px 4px shadow under zoom: 2 is 2px 4px 6px 8px"
        );

        // An unzoomed sibling document keeps its lengths as they are.
        let plain = body_with_divs(
            1,
            "div { border-radius: 6px; box-shadow: 1px 2px 3px 4px black; }",
        );
        let r = get_border_radius(&plain, child, &normal(), element, viewport);
        assert_eq!(r.top_left, 6.0);
        let s = get_box_shadows(&plain, child, &normal())[0];
        assert_eq!(px(&s.spread_radius), 4.0);
    }

    // =====================================================================
    // Smoke coverage for the remaining StyledDom getters
    // =====================================================================

    #[test]
    fn optional_style_getters_are_all_none_on_an_unstyled_node() {
        let sd = body_with_divs(1, "");
        let id = NodeId::new(1);

        for st in [normal(), hovered()] {
            assert!(get_shape_inside(&sd, id, &st).is_none());
            assert!(get_shape_outside(&sd, id, &st).is_none());
            assert!(get_line_clamp(&sd, id, &st).is_none());
            assert!(get_initial_letter(&sd, id, &st).is_none());
            assert!(get_hanging_punctuation(&sd, id, &st).is_none());
            assert!(get_text_combine_upright(&sd, id, &st).is_none());
            assert!(get_hyphenation_language(&sd, id, &st).is_none());
            assert!(get_column_count(&sd, id, &st).is_none());
            assert!(get_filter(&sd, id, &st).is_none());
            assert!(get_backdrop_filter(&sd, id, &st).is_none());
            assert!(get_box_shadow_left(&sd, id, &st).is_none());
            assert!(get_box_shadow_right(&sd, id, &st).is_none());
            assert!(get_box_shadow_top(&sd, id, &st).is_none());
            assert!(get_box_shadow_bottom(&sd, id, &st).is_none());
            assert!(get_text_shadow(&sd, id, &st).is_none());
            assert!(get_transform(&sd, id, &st).is_none());
            assert!(get_counter_reset(&sd, id, &st).is_none());
            assert!(get_counter_increment(&sd, id, &st).is_none());
            assert!(get_clip_path(&sd, id, &st).is_none());
            assert!(get_grid_template_areas_prop(&sd, id, &st).is_none());
        }
    }

    #[test]
    fn numeric_style_getters_use_their_documented_defaults() {
        let sd = body_with_divs(1, "");
        let id = NodeId::new(1);

        for st in [normal(), hovered()] {
            assert_eq!(get_opacity(&sd, id, &st), 1.0, "opacity defaults to 1.0");
            assert_eq!(
                get_exclusion_margin(&sd, id, &st),
                0.0,
                "exclusion-margin defaults to 0.0"
            );
            assert!(get_scrollbar_width_px(&sd, id, &st).is_finite());
            assert!(get_scrollbar_width_px(&sd, id, &st) >= 0.0);
        }
    }

    #[test]
    fn opacity_in_range_agrees_on_the_compact_and_the_cascade_path() {
        for css in [
            "div { opacity: 0; }",
            "div { opacity: 1; }",
            "div { opacity: 0.5; }",
        ] {
            let sd = body_with_divs(1, css);
            let id = NodeId::new(1);
            let fast = get_opacity(&sd, id, &normal()); // compact-cache u8 path
            let slow = get_opacity(&sd, id, &hovered()); // full cascade path
            assert!(fast.is_finite() && slow.is_finite(), "{css:?}");
            assert!(
                (0.0..=1.0).contains(&fast),
                "{css:?} read back out of range on the compact path: {fast}"
            );
            assert!(
                (fast - slow).abs() < 0.01,
                "{css:?}: compact path says {fast}, cascade path says {slow}"
            );
        }

        // A mid-range value must actually take effect (i.e. differ from the 1.0 default).
        let half = get_opacity(
            &body_with_divs(1, "div { opacity: 0.5; }"),
            NodeId::new(1),
            &normal(),
        );
        assert!(half < 1.0 && half > 0.0, "opacity: 0.5 read back as {half}");
    }

    #[test]
    fn opacity_never_returns_nan_or_infinity_for_out_of_range_authored_values() {
        // NOTE: CSS Color 3 clamps opacity to [0,1]. The compact-cache encoder does
        // clamp (`normalized().clamp(0.0, 1.0)`), but `get_opacity`'s cascade path
        // returns `inner.normalized()` unclamped — so a non-Normal pseudo-state can
        // report an out-of-range opacity. That divergence is reported separately; the
        // invariant asserted here (always a finite number) must hold on BOTH paths.
        for css in [
            "div { opacity: 5; }",
            "div { opacity: -3; }",
            "div { opacity: 1e30; }",
        ] {
            let sd = body_with_divs(1, css);
            let id = NodeId::new(1);
            for st in [normal(), hovered()] {
                let o = get_opacity(&sd, id, &st);
                assert!(o.is_finite(), "{css:?} produced a non-finite opacity: {o}");
            }
            // The compact path is the one the encoder clamps, so it is always in range.
            let fast = get_opacity(&sd, id, &normal());
            assert!(
                (0.0..=1.0).contains(&fast),
                "{css:?} escaped the compact-cache clamp: {fast}"
            );
        }
    }

    #[test]
    fn enum_property_getters_stay_deterministic_across_pseudo_states() {
        let sd = body_with_divs(1, "");
        let id = NodeId::new(1);

        for st in [normal(), hovered()] {
            // These may be Auto or Exact depending on the UA sheet; the contract under
            // test is only that they answer without panicking and answer consistently.
            let gutter = get_scrollbar_gutter_property(&sd, id, &st);
            assert_eq!(gutter, get_scrollbar_gutter_property(&sd, id, &st));
            let orientation = get_text_orientation_property(&sd, id, &st);
            assert_eq!(orientation, get_text_orientation_property(&sd, id, &st));
            let valign = get_vertical_align_property(&sd, id, &st);
            assert_eq!(valign, get_vertical_align_property(&sd, id, &st));

            let _ = get_background_color(&sd, id, &st);
            let _ = get_background_contents(&sd, id, &st);
            let _ = get_border_info(&sd, id, &st);
            let _ = get_border_spacing(&sd, id, &st);
            let _ = get_height_value(&sd, id, &st);
            let _ = get_used_line_height(&sd, id, &st, 16.0, PhysicalSize::new(800.0, 600.0));
            let _ = get_text_indent_value(&sd, id, &st);
        }

        // vertical-align defaults to the baseline for an unstyled div.
        assert!(matches!(
            get_vertical_align_for_node(&sd, id, PhysicalSize::new(800.0, 600.0)),
            crate::text3::cache::VerticalAlign::Baseline
        ));
    }

    #[test]
    fn get_inline_border_info_is_none_without_borders_and_survives_a_degenerate_viewport() {
        let sd = body_with_divs(1, "");
        let id = NodeId::new(1);
        let st = normal();
        let info = get_border_info(&sd, id, &st);

        for viewport in [
            PhysicalSize::new(0.0, 0.0),
            PhysicalSize::new(f32::NAN, f32::NAN),
            PhysicalSize::new(f32::INFINITY, f32::INFINITY),
            PhysicalSize::new(-1.0, -1.0),
            PhysicalSize::new(f32::MAX, f32::MAX),
        ] {
            assert!(
                get_inline_border_info(&sd, id, &st, &info, viewport).is_none(),
                "a node with neither border nor padding has no inline border box"
            );
        }
    }

    #[test]
    fn get_inline_border_info_reports_finite_widths_for_a_bordered_node() {
        let sd = body_with_divs(1, "div { border: 3px solid red; padding: 5px; }");
        let id = NodeId::new(1);
        let st = normal();
        let info = get_border_info(&sd, id, &st);

        let inline = get_inline_border_info(&sd, id, &st, &info, PhysicalSize::new(800.0, 600.0))
            .expect("a bordered + padded node must produce an InlineBorderInfo");
        for w in [inline.top, inline.right, inline.bottom, inline.left] {
            assert!(w.is_finite() && w >= 0.0, "border width {w}");
        }
        for p in [
            inline.padding_top,
            inline.padding_right,
            inline.padding_bottom,
            inline.padding_left,
        ] {
            assert!(p.is_finite() && p >= 0.0, "padding {p}");
        }
        assert!(inline.is_first_fragment && inline.is_last_fragment);
        assert!(!inline.is_rtl, "the default direction is ltr");

        // The same node under a NaN viewport: px lengths do not consult the viewport,
        // so the result must stay finite rather than turn into NaN.
        let nan_vp =
            get_inline_border_info(&sd, id, &st, &info, PhysicalSize::new(f32::NAN, f32::NAN))
                .expect("px borders do not depend on the viewport");
        assert!(nan_vp.top.is_finite() && nan_vp.padding_top.is_finite());
    }

    /// A border without a colour of its own is `currentcolor`: the colour the
    /// node's text USES. A colour transition writes its per-tick value as a
    /// user override on the animated node (`set_user_property_override_fast`:
    /// no re-inheritance, no compact-cache patch), so a child sees it only
    /// through the ancestor walk the text painter did (`live_color`) - the
    /// border read the stale inherited colour (WPT8 found (f)).
    #[test]
    fn a_currentcolor_border_follows_an_animated_colour_on_its_parent() {
        use azul_css::{
            css::CssPropertyValue,
            props::{property::CssProperty, style::text::StyleTextColor},
        };
        let mut dom = Dom::create_body().with_child(
            Dom::create_div()
                .with_class("p".into())
                .with_child(Dom::create_div().with_class("c".into())),
        );
        let mut sd = StyledDom::create(&mut dom, parse(".p { color: red; } .c { border: 2px solid; }"));
        let child = NodeId::new(2);
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let blue = ColorU {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        };
        let top = |sd: &StyledDom| {
            get_border_info(sd, child, &normal())
                .colors
                .top
                .and_then(|c| c.get_property().copied())
                .map(|c| c.inner)
        };
        assert_eq!(top(&sd), Some(red), "currentcolor is the inherited red");

        sd.set_user_property_override_fast(
            &NodeId::new(1),
            &[CssProperty::TextColor(CssPropertyValue::Exact(
                StyleTextColor { inner: blue },
            ))],
        );
        assert_eq!(
            get_used_text_color(&sd, child, &normal()),
            blue,
            "the child's used colour follows its parent's animated colour"
        );
        assert_eq!(
            top(&sd),
            Some(blue),
            "and so does its currentcolor border"
        );
    }

    /// `color: inherit` is the parent's colour, for the node and for what
    /// inherits from it, and `color: initial` the initial colour: the UA's
    /// themed CanvasText (CSS Color 4 s3.1). Neither is "no colour", which
    /// the used colour asserts never happens on a cascaded DOM.
    #[test]
    fn a_css_wide_colour_keyword_is_the_parents_or_the_initial_colour() {
        let mut dom = Dom::create_body().with_child(
            Dom::create_div()
                .with_class("p".into())
                .with_child(
                    Dom::create_div()
                        .with_class("inherits".into())
                        .with_child(Dom::create_div()),
                )
                .with_child(
                    Dom::create_div()
                        .with_class("initial".into())
                        .with_child(Dom::create_div()),
                ),
        );
        let sd = StyledDom::create(
            &mut dom,
            parse(".p { color: red; } .inherits { color: inherit; } .initial { color: initial; }"),
        );
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let ctx = sd
            .css_property_cache
            .ptr
            .dynamic_context
            .as_deref()
            .cloned()
            .unwrap_or_default();
        let canvas_text = azul_core::ua_css::evaluate_ua_root_text_color(&ctx).inner;
        assert_ne!(canvas_text, red, "the test tells the two colours apart");
        let used = |i: usize| get_used_text_color(&sd, NodeId::new(i), &normal());
        assert_eq!(used(2), red, "`color: inherit` is the parent's red");
        assert_eq!(used(3), red, "and its child inherits the red");
        assert_eq!(used(4), canvas_text, "`color: initial` is the UA's text colour");
        assert_eq!(used(5), canvas_text, "and its child inherits that");
    }

    #[test]
    fn get_style_properties_stays_finite_for_every_degenerate_viewport() {
        let sd = body_with_text("hello");
        for viewport in [
            PhysicalSize::new(0.0, 0.0),
            PhysicalSize::new(-1.0, -1.0),
            PhysicalSize::new(f32::NAN, f32::NAN),
            PhysicalSize::new(f32::INFINITY, f32::INFINITY),
            PhysicalSize::new(f32::MAX, f32::MAX),
        ] {
            for id in [NodeId::new(0), NodeId::new(1)] {
                let props = get_style_properties(&sd, id, None, viewport);
                assert!(
                    props.font_size_px.is_finite(),
                    "viewport {viewport:?} produced a non-finite font size"
                );
                assert!(props.font_size_px > 0.0);
            }
        }
    }

    // =====================================================================
    // user-select / contenteditable predicates
    // =====================================================================

    #[test]
    fn is_text_selectable_is_true_by_default_and_false_for_user_select_none() {
        let sd = body_with_divs(1, "");
        assert!(
            is_text_selectable(&sd, NodeId::new(1), &normal()),
            "text is selectable unless user-select says otherwise"
        );

        let sd = body_with_divs(1, "div { user-select: none; }");
        assert!(!is_text_selectable(&sd, NodeId::new(1), &normal()));

        let sd = body_with_divs(1, "div { user-select: text; }");
        assert!(is_text_selectable(&sd, NodeId::new(1), &normal()));
    }

    /// `body > dom`, styled the way a window's page is.
    fn page_of(dom: Dom) -> StyledDom {
        StyledDom::create_from_dom(Dom::create_body().with_child(dom))
    }

    /// `auto` is what the parent answers (CSS UI 4, section 6.1), and content below an interface says `text`.
    #[test]
    fn auto_below_none_cannot_be_selected_and_text_below_none_can() {
        let page = |inner: &str| {
            let dom = Dom::create_div().with_css("user-select: none;").with_child(
                Dom::create_div()
                    .with_css(inner)
                    .with_child(Dom::create_p_with_text("words")),
            );
            page_of(dom)
        };
        for (inner, can) in [
            ("", false),
            ("user-select: auto;", false),
            ("user-select: initial;", false),
            ("user-select: none;", false),
            ("user-select: text;", true),
            ("user-select: all;", true),
        ] {
            let sd = page(inner);
            for node in 2..sd.node_data.len() {
                assert_eq!(
                    is_text_selectable(&sd, NodeId::new(node), &normal()),
                    can,
                    "`{inner}` below `none`, node {node}"
                );
            }
        }
    }

    /// The text a person types is theirs, also in a program whose interface cannot be selected; a handle inside it is not.
    #[test]
    fn editable_text_can_be_selected_below_none() {
        let mut editable = Dom::create_div().with_children(
            vec![
                Dom::create_p_with_text("typed"),
                Dom::create_p_with_text("handle").with_css("user-select: none;"),
            ]
            .into(),
        );
        editable.root.set_contenteditable(true);
        // body(0) > frame(1) > host(2) > p(3) > text(4), p(5) > text(6)
        let sd = page_of(Dom::create_div().with_css("user-select: none;").with_child(editable));
        let can = |i: usize| is_text_selectable(&sd, NodeId::new(i), &normal());
        assert!(!can(1), "the frame");
        assert!(can(2) && can(3) && can(4), "the host and what was typed into it");
        assert!(!can(5) && !can(6), "a part that says `none` itself");
    }

    /// Letters that cannot be selected show no text cursor: the arrow, or the cursor of what lies behind them.
    #[test]
    fn the_text_cursor_stands_only_over_letters_that_can_be_selected() {
        let sd = page_of(
            Dom::create_div()
                .with_child(Dom::create_p_with_text("content"))
                .with_child(Dom::create_p_with_text("frame").with_css("user-select: none;")),
        );
        let over = |i: usize, cursor| text_cursor_or_arrow(&sd, NodeId::new(i), &normal(), cursor);
        assert_eq!(over(3, StyleCursor::Text), StyleCursor::Text);
        assert_eq!(over(5, StyleCursor::Text), StyleCursor::Default);
        assert_eq!(over(5, StyleCursor::Pointer), StyleCursor::Pointer);
    }

    #[test]
    fn contenteditable_is_false_everywhere_on_a_plain_dom() {
        let sd = body_with_divs(2, "");
        for idx in 0..sd.node_data.len() {
            let id = NodeId::new(idx);
            assert!(!is_node_contenteditable(&sd, id), "node {idx}");
            assert!(!is_node_contenteditable_inherited(&sd, id), "node {idx}");
            assert_eq!(find_contenteditable_ancestor(&sd, id), None, "node {idx}");
        }
    }

    #[test]
    fn contenteditable_is_inherited_by_descendants_but_not_reported_as_direct() {
        // body(0) > editable div(1) > plain div(2)
        let mut editable = Dom::create_div().with_children(vec![Dom::create_div()].into());
        editable.root.set_contenteditable(true);
        let mut dom = Dom::create_body().with_children(vec![editable].into());
        let sd = StyledDom::create(&mut dom, Css::empty());
        assert_eq!(sd.node_data.len(), 3);

        let (body, editable, child) = (NodeId::new(0), NodeId::new(1), NodeId::new(2));

        assert!(!is_node_contenteditable(&sd, body));
        assert!(is_node_contenteditable(&sd, editable));
        assert!(
            !is_node_contenteditable(&sd, child),
            "the direct check must not walk up the tree"
        );

        assert!(!is_node_contenteditable_inherited(&sd, body));
        assert!(is_node_contenteditable_inherited(&sd, editable));
        assert!(
            is_node_contenteditable_inherited(&sd, child),
            "editability is inherited from the ancestor"
        );

        assert_eq!(find_contenteditable_ancestor(&sd, body), None);
        assert_eq!(find_contenteditable_ancestor(&sd, editable), Some(editable));
        assert_eq!(
            find_contenteditable_ancestor(&sd, child),
            Some(editable),
            "a nested node resolves to its editable container, not to itself"
        );
    }

    // =====================================================================
    // Codepoint / script collection
    // =====================================================================

    #[test]
    fn collect_used_codepoints_strips_ascii_while_the_all_variant_keeps_it() {
        // ASCII + Latin-1 + CJK + an astral-plane emoji (a surrogate pair in UTF-16).
        let sd = body_with_text("aé漢🎉");

        let non_ascii = collect_used_codepoints(&sd);
        assert_eq!(non_ascii.len(), 3, "the ASCII 'a' is dropped");
        assert!(non_ascii.contains(&0x00E9));
        assert!(non_ascii.contains(&0x6F22));
        assert!(non_ascii.contains(&0x0001_F389), "astral plane codepoint");
        assert!(!non_ascii.contains(&u32::from(b'a')));

        let all = collect_used_codepoints_all(&sd);
        assert_eq!(all.len(), 4);
        assert!(all.contains(&'a'));
        assert!(all.contains(&'🎉'));
    }

    #[test]
    fn collect_used_codepoints_dedupes_and_handles_empty_and_ascii_only_text() {
        // Repeats collapse (BTreeSet), and a DOM with no text at all yields nothing.
        let sd = body_with_text("ααα");
        assert_eq!(collect_used_codepoints(&sd).len(), 1);

        let sd = body_with_text("");
        assert!(collect_used_codepoints(&sd).is_empty());
        assert!(collect_used_codepoints_all(&sd).is_empty());

        let sd = body_with_divs(3, "");
        assert!(
            collect_used_codepoints(&sd).is_empty(),
            "element nodes carry no codepoints"
        );

        let sd = body_with_text("plain ascii");
        assert!(collect_used_codepoints(&sd).is_empty());
        assert!(!collect_used_codepoints_all(&sd).is_empty());
    }

    #[test]
    fn scripts_present_in_styled_dom_is_empty_for_ascii_and_bounded_by_the_default_set() {
        let ascii = body_with_text("hello world");
        assert!(
            scripts_present_in_styled_dom(&ascii).is_empty(),
            "an ASCII-only page must not drag in any unicode fallback script"
        );

        let empty = StyledDom::default();
        assert!(scripts_present_in_styled_dom(&empty).is_empty());

        let cjk = body_with_text("漢字");
        let scripts = scripts_present_in_styled_dom(&cjk);
        assert!(
            !scripts.is_empty(),
            "CJK text must report at least one script"
        );
        assert!(
            scripts.len() <= DEFAULT_UNICODE_FALLBACK_SCRIPTS.len(),
            "the result is always a subset of the default script set"
        );
        for r in &scripts {
            assert!(r.start <= r.end, "a script range must not be inverted");
        }
    }

    #[test]
    fn collect_font_stacks_from_styled_dom_keeps_its_index_map_consistent() {
        let platform = azul_css::system::Platform::current();

        for sd in [
            StyledDom::default(),
            body_with_text("hello"),
            body_with_divs(3, "div { font-family: Iosevka, monospace; }"),
        ] {
            let collected = collect_font_stacks_from_styled_dom(&sd, &platform);
            assert_eq!(
                collected.hash_to_index.len(),
                collected.font_stacks.len(),
                "every recorded hash must map to exactly one stack"
            );
            for &idx in collected.hash_to_index.values() {
                assert!(
                    idx < collected.font_stacks.len(),
                    "hash_to_index points past the end of font_stacks"
                );
            }
            for stack in &collected.font_stacks {
                assert!(!stack.is_empty(), "an empty font stack is never recorded");
            }
        }
    }
}

#[cfg(test)]
mod memory_font_tier_tests {
    use super::*;
    use crate::text3::cache::{MemoryFace, MemoryFontTier};

    fn face(tier: MemoryFontTier) -> MemoryFace {
        MemoryFace {
            tier,
            font_match: rust_fontconfig::FontMatch {
                id: FontId::new(),
                unicode_ranges: Vec::new(),
                fallbacks: Vec::new(),
            },
            weight: FcWeight::Normal,
            italic: false,
            oblique: false,
            stretch: rust_fontconfig::FcStretch::Normal,
            weight_axis: None,
        }
    }

    fn split(
        stack: &[&str],
        registered: &[(&str, MemoryFontTier)],
    ) -> (Vec<String>, Vec<String>, Vec<String>) {
        let mut memory_families: HashMap<String, Vec<MemoryFace>> = HashMap::new();
        for (family, tier) in registered {
            memory_families
                .entry(rust_fontconfig::utils::normalize_family_name(family))
                .or_default()
                .push(face(*tier));
        }
        let families: Vec<String> = stack.iter().map(|s| (*s).to_string()).collect();
        let (primary, disk, fallback) =
            split_memory_matches(&families, &memory_families, &FontRequest::default());
        (
            primary.into_iter().map(|g| g.css_name).collect(),
            disk,
            fallback.into_iter().map(|g| g.css_name).collect(),
        )
    }

    /// A primary face is the family: the disk is never asked about it.
    #[test]
    fn a_primary_face_takes_the_family_from_the_disk() {
        let (primary, disk, fallback) =
            split(&["Helvetica"], &[("Helvetica", MemoryFontTier::Primary)]);
        assert_eq!(primary, ["Helvetica"]);
        assert!(disk.is_empty());
        assert!(fallback.is_empty());
    }

    /// A fallback face does NOT take the family - the disk still gets asked, and
    /// the face only waits behind whatever the disk turns up. This is what lets
    /// printpdf offer the 14 standard PDF fonts for `sans-serif` without those
    /// Win-1252 subsets displacing the system's Unicode faces on a desktop.
    #[test]
    fn a_fallback_face_leaves_the_family_to_the_disk() {
        let (primary, disk, fallback) =
            split(&["sans-serif"], &[("sans-serif", MemoryFontTier::Fallback)]);
        assert!(primary.is_empty());
        assert_eq!(
            disk,
            ["sans-serif"],
            "the disk must still get first refusal"
        );
        assert_eq!(fallback, ["sans-serif"]);
    }

    /// With nothing installed - wasm - the disk probe comes back empty and the
    /// fallback face is what is left, which is the whole point of the tier.
    #[test]
    fn both_tiers_can_appear_in_one_stack() {
        let (primary, disk, fallback) = split(
            &["Helvetica", "Arial", "sans-serif"],
            &[
                ("Helvetica", MemoryFontTier::Primary),
                ("sans-serif", MemoryFontTier::Fallback),
            ],
        );
        assert_eq!(primary, ["Helvetica"]);
        assert_eq!(disk, ["Arial", "sans-serif"]);
        assert_eq!(fallback, ["sans-serif"]);
    }

    /// With nothing installed (wasm, the PDF writer, the golden dumps) the
    /// resolver's last resort ranks every font the cache holds by style
    /// alone - the bundled faces of other families included - so an italic
    /// `sans-serif` came back as flora's EB Garamond italic and the face
    /// registered for `sans-serif` itself never got its turn. A font held in
    /// memory is not an installed font: the family's own face goes first.
    #[test]
    fn an_italic_generic_keeps_the_face_registered_for_it_when_nothing_is_installed() {
        use crate::text3::cache::{FontManager, FontSelector, FontStyle};
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fonts/azul-mock-prop.ttf"
        ))
        .expect("tests/fonts/azul-mock-prop.ttf");
        let mut fonts = FontManager::<azul_css::props::basic::FontRef>::new(FcFontCache::default())
            .expect("font manager");
        let own = fonts.register_named_font_in_tier(
            "sans-serif",
            &bytes,
            vec![UnicodeRange { start: 0x20, end: 0x7E }],
            MemoryFontTier::Fallback,
        );
        let stack = vec![FontSelector {
            family: "sans-serif".to_string(),
            request: FontRequest::default().with_style(FontStyle::Italic),
            ..FontSelector::default()
        }];
        let collected = CollectedFontStacks {
            font_stacks: vec![stack],
            hash_to_index: HashMap::new(),
            font_refs: HashMap::new(),
        };
        let resolved = resolve_font_chains_with_memory_faces(
            &collected,
            &fonts.fc_cache,
            Some(&[]),
            &fonts.memory_families,
            &fonts.settings,
        );
        let chain = resolved.chains.values().next().expect("the stack's chain");
        let first = chain
            .css_fallbacks
            .iter()
            .find_map(|g| g.fonts.first())
            .map(|m| m.id);
        assert_eq!(
            first,
            Some(own),
            "the face registered for `sans-serif` must come before a style match of another family"
        );
    }

    /// Registering both tiers for one family must not make it ambiguous: the
    /// primary face wins and the fallback is not also offered.
    #[test]
    fn primary_beats_fallback_for_the_same_family() {
        let (primary, disk, fallback) = split(
            &["Helvetica"],
            &[
                ("Helvetica", MemoryFontTier::Fallback),
                ("Helvetica", MemoryFontTier::Primary),
            ],
        );
        assert_eq!(primary, ["Helvetica"]);
        assert!(disk.is_empty());
        assert!(fallback.is_empty());
    }

    /// The cache of the "installed" fonts of a test: each `(family, bytes)` is a font file in a temporary
    /// directory, parsed as the scan parses it and put in the cache under `family` (the mock faces name
    /// themselves "Azul Mock Prop"), with the fallback `config`.
    fn installed_cache(
        dir_name: &str,
        files: &[(&str, &[u8])],
        config: rust_fontconfig::FcFallbackConfig,
    ) -> FcFontCache {
        let dir = std::env::temp_dir().join(format!("{dir_name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp font dir");
        let cache = FcFontCache::default().with_fallback_config(config);
        for (family, bytes) in files {
            let path = dir.join(format!("{family}.ttf"));
            std::fs::write(&path, bytes).expect("a temp font file");
            let patterns = rust_fontconfig::FcParseFontPatterns(bytes).expect("the face parses");
            for (index, mut pattern) in patterns.into_iter().enumerate() {
                pattern.name = Some((*family).to_string());
                pattern.family = Some((*family).to_string());
                cache.insert_fast_pattern(
                    pattern,
                    rust_fontconfig::FcFontPath {
                        path: path.to_string_lossy().into_owned(),
                        font_index: index,
                        bytes_hash: 0,
                    },
                );
            }
        }
        cache
    }

    /// The FontId of the upright regular memory face of `family` (one azul
    /// bundles or an app registered).
    fn bundled_face(
        fonts: &crate::text3::cache::FontManager<azul_css::props::basic::FontRef>,
        family: &str,
    ) -> FontId {
        fonts.memory_families[&rust_fontconfig::utils::normalize_family_name(family)]
            .iter()
            .find(|f| !f.italic && f.weight == FcWeight::Normal)
            .map(|f| f.font_match.id)
            .unwrap_or_else(|| panic!("{family} is registered"))
    }

    /// CSS takes a stack's families in order, so a face azul bundles - or an
    /// app registered at startup - for a family stands where that family
    /// stands, in front of the installed families the stack names after it.
    /// AzDrive's stack names Calmet UI (the app's) and EB Garamond (azul's),
    /// neither installed, before Georgia (installed on every Mac): its
    /// letters are Calmet's, the characters Calmet lacks are Garamond's, and
    /// Georgia draws nothing. The desktop resolves over the cache the scan
    /// filled, which knows only font files, so this is its path.
    #[test]
    fn a_bundled_face_stands_where_its_family_stands_in_the_stack() {
        use crate::text3::cache::{covering_font, FontManager, FontSelector};
        let mock = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fonts/azul-mock-prop.ttf"
        ))
        .expect("tests/fonts/azul-mock-prop.ttf");
        let installed = installed_cache(
            "azul-bundled-face-order",
            &[("Georgia", &mock)],
            rust_fontconfig::FcFallbackConfig::empty(),
        );
        let mut fonts =
            FontManager::<azul_css::props::basic::FontRef>::new(FcFontCache::default())
                .expect("font manager");
        let calmet_faces: Vec<azul_core::resources::NamedFont> = azul_fonts_calmet::faces()
            .iter()
            .map(|face| {
                azul_core::resources::NamedFont::new(
                    azul_fonts_calmet::FAMILY.into(),
                    face.clone().into(),
                )
            })
            .collect();
        fonts.register_app_fonts(&calmet_faces);
        let calmet = bundled_face(&fonts, "Calmet UI");
        let garamond = bundled_face(&fonts, "EB Garamond");
        let stack: Vec<FontSelector> = ["Calmet UI", "EB Garamond", "Georgia", "serif"]
            .iter()
            .map(|family| FontSelector {
                family: (*family).to_string(),
                ..FontSelector::default()
            })
            .collect();
        let collected = CollectedFontStacks {
            font_stacks: vec![stack],
            hash_to_index: HashMap::new(),
            font_refs: HashMap::new(),
        };
        let resolved = resolve_font_chains_with_memory_faces(
            &collected,
            &installed,
            Some(&[]),
            &fonts.memory_families,
            &fonts.settings,
        );
        let chain = resolved.chains.values().next().expect("the stack's chain");
        assert!(
            chain
                .css_fallbacks
                .iter()
                .any(|g| g.css_name == "Georgia" && !g.fonts.is_empty()),
            "premise: the installed Georgia is in the chain: {:?}",
            chain.css_fallbacks.iter().map(|g| &g.css_name).collect::<Vec<_>>()
        );
        assert_eq!(
            covering_font(chain, 'a'),
            Some(calmet),
            "a letter Calmet has is Calmet's, not Georgia's: {:?}",
            chain.css_fallbacks.iter().map(|g| &g.css_name).collect::<Vec<_>>()
        );
        assert_eq!(
            covering_font(chain, '#'),
            Some(garamond),
            "a character Calmet lacks is the next family's, EB Garamond's"
        );
    }

    /// The other half of the tier: a face registered for a generic family
    /// waits behind the installed faces that generic means, so a stand-in
    /// (the PDF writer's 14 standard fonts for `sans-serif`) never displaces
    /// the system's own faces on a desktop.
    #[test]
    fn a_generic_stand_in_still_waits_behind_the_installed_faces_of_its_generic() {
        use crate::text3::cache::{covering_font, FontManager, FontSelector};
        let mock = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fonts/azul-mock-prop.ttf"
        ))
        .expect("tests/fonts/azul-mock-prop.ttf");
        let mut config = rust_fontconfig::FcFallbackConfig::empty();
        config
            .generic_families
            .insert(rust_fontconfig::GenericFamily::SansSerif, vec!["Georgia".to_string()]);
        let installed = installed_cache("azul-generic-stand-in-order", &[("Georgia", &mock)], config);
        let mut fonts =
            FontManager::<azul_css::props::basic::FontRef>::new(FcFontCache::default())
                .expect("font manager");
        let stand_in = fonts.register_named_font_in_tier(
            "sans-serif",
            &mock,
            vec![UnicodeRange { start: 0x20, end: 0x7E }],
            MemoryFontTier::Fallback,
        );
        let collected = CollectedFontStacks {
            font_stacks: vec![vec![FontSelector {
                family: "sans-serif".to_string(),
                ..FontSelector::default()
            }]],
            hash_to_index: HashMap::new(),
            font_refs: HashMap::new(),
        };
        let resolved = resolve_font_chains_with_memory_faces(
            &collected,
            &installed,
            Some(&[]),
            &fonts.memory_families,
            &fonts.settings,
        );
        let chain = resolved.chains.values().next().expect("the stack's chain");
        let a = covering_font(chain, 'a');
        assert!(a.is_some(), "premise: the stack covers 'a'");
        assert_ne!(a, Some(stand_in), "the installed face of the generic draws, not the stand-in");
    }

    /// A page set in Arial on a machine without Arial draws in Liberation
    /// Sans, which has Arial's advances and line heights, ahead of the
    /// `sans-serif` the stack falls back to - as Chrome on Linux does.
    #[test]
    fn a_family_that_is_not_installed_draws_in_its_metric_compatible_twin() {
        use crate::text3::cache::{FontManager, FontSelector};
        let mock = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fonts/azul-mock-prop.ttf"
        ))
        .expect("tests/fonts/azul-mock-prop.ttf");
        let mut config = rust_fontconfig::FcFallbackConfig::empty();
        config
            .generic_families
            .insert(rust_fontconfig::GenericFamily::SansSerif, vec!["DejaVu Sans".to_string()]);
        crate::font::loading::browser_generic_families(
            &mut config,
            rust_fontconfig::OperatingSystem::Linux,
        );
        let installed = installed_cache(
            "azul-metric-twin",
            &[("DejaVu Sans", &mock), ("Liberation Sans", &mock)],
            config,
        );
        let fonts = FontManager::<azul_css::props::basic::FontRef>::new(FcFontCache::default())
            .expect("font manager");
        let collected = CollectedFontStacks {
            font_stacks: vec![["Arial", "sans-serif"]
                .iter()
                .map(|family| FontSelector {
                    family: (*family).to_string(),
                    ..FontSelector::default()
                })
                .collect()],
            hash_to_index: HashMap::new(),
            font_refs: HashMap::new(),
        };
        let resolved = resolve_font_chains_with_memory_faces(
            &collected,
            &installed,
            Some(&[]),
            &fonts.memory_families,
            &fonts.settings,
        );
        let chain = resolved.chains.values().next().expect("the stack's chain");
        // The first face of the chain is the metric twin's, whatever the group that holds it is called.
        let first = chain
            .css_fallbacks
            .iter()
            .flat_map(|g| g.fonts.first())
            .next()
            .and_then(|face| installed.get_metadata_by_id(&face.id))
            .and_then(|pattern| pattern.family);
        assert_eq!(first.as_deref(), Some("Liberation Sans"), "{:?}", chain.css_fallbacks);
    }
}

#[cfg(test)]
mod style_interning_tests {
    use super::*;

    /// Nodes that resolve to the SAME computed style must share one
    /// allocation.
    ///
    /// The cache used to be keyed on `(node_id, state, viewport)` alone, so
    /// every node got its own `Arc` even when the style was byte-identical
    /// — sharing by producer identity, not by result value. Measured on one
    /// markdown document: 672 distinct `Arc<StyleProperties>` behind 31,086
    /// glyphs, for a document with ~10 distinct text styles. Stylo shipped
    /// the same defect (109k ComputedValues where 2,200 were expected).
    ///
    /// NEGATIVE CONTROL: dropping the `by_value` lookup (always
    /// `Arc::new`) makes the pointer-equality assertion fail — run and
    /// seen.
    #[test]
    fn identical_styles_share_one_allocation() {
        use azul_core::{
            dom::{Dom, NodeId},
            styled_dom::StyledDom,
        };

        // Three sibling texts with no styling of their own: identical
        // computed style, three different nodes.
        let dom = Dom::create_body()
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                "one",
            ))
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                "two",
            ))
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                "three",
            ));
        let sd = StyledDom::create_from_dom(dom);
        let viewport = PhysicalSize::new(800.0, 600.0);

        let mut cache = StyleCache::default();
        let n = sd.node_data.as_container().internal.len();
        let mut arcs = Vec::new();
        for i in 0..n {
            arcs.push(get_style_properties_cached(
                &mut cache,
                &sd,
                NodeId::new(i),
                None,
                viewport,
            ));
        }

        let distinct: std::collections::BTreeSet<usize> = arcs
            .iter()
            .map(|a| std::sync::Arc::as_ptr(a) as usize)
            .collect();
        assert!(
            distinct.len() < arcs.len(),
            "{} nodes produced {} DISTINCT StyleProperties allocations — identical computed \
             styles are not being shared, which is the defect this cache exists to prevent",
            arcs.len(),
            distinct.len()
        );

        // Asking for the same node twice must not build anything new.
        let again = get_style_properties_cached(&mut cache, &sd, NodeId::new(0), None, viewport);
        assert!(
            std::sync::Arc::ptr_eq(&arcs[0], &again),
            "a repeat query for the same node must hit the by-node memo"
        );
    }

    /// A hash collision must NEVER merge two different styles.
    ///
    /// `by_value` buckets on a 64-bit hash. If the bucket were trusted
    /// without an equality check, two distinct styles landing in one bucket
    /// would share an allocation and text would silently render in the
    /// wrong font/colour — a corruption far worse than the memory it saves.
    /// This forces the collision directly by planting a foreign entry under
    /// the hash the next build will compute.
    #[test]
    fn a_hash_collision_never_merges_two_different_styles() {
        use azul_core::{
            dom::{Dom, NodeId},
            styled_dom::StyledDom,
        };

        let sd = StyledDom::create_from_dom(
            Dom::create_body()
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("x")),
        );
        let viewport = PhysicalSize::new(800.0, 600.0);

        let mut cache = StyleCache::default();
        let real = get_style_properties_cached(&mut cache, &sd, NodeId::new(0), None, viewport);

        // A style that differs from `real`, planted in EVERY bucket so the
        // next lookup is guaranteed to meet a colliding entry.
        let mut impostor = (*real).clone();
        impostor.font_size_px += 7.0;
        assert_ne!(impostor, *real, "the impostor must actually differ");
        let impostor = std::sync::Arc::new(impostor);
        for bucket in cache.by_value.values_mut() {
            bucket.insert(0, std::sync::Arc::clone(&impostor));
        }
        cache.by_node.clear();
        // The node must BUILD again to meet the bucket: its inputs would
        // answer before the build otherwise (`by_inputs`, A3-solver-20b).
        cache.by_inputs.clear();

        let rebuilt = get_style_properties_cached(&mut cache, &sd, NodeId::new(0), None, viewport);
        assert_ne!(
            *rebuilt, *impostor,
            "a colliding bucket entry must be rejected by the equality check, not returned"
        );
        assert_eq!(*rebuilt, *real, "the correct style is still produced");
    }
}

#[cfg(test)]
mod unresolved_family_reporting_tests {
    use super::*;

    /// The unresolved-family warning must go through the DIAGNOSTICS SINK like
    /// every other azul warning, not through a bare `eprintln!`.
    ///
    /// Two things were wrong with printing directly. It panics: `eprintln!`
    /// aborts the process when the write fails, and a closed stderr is
    /// ordinary - piping a running app into `head` killed it exactly that way
    /// (see `azul_core::diagnostics::write_diagnostic`). And it is invisible
    /// to the ring, so no test can assert that a missing family was reported,
    /// which is the whole reason the diagnostic was added.
    ///
    /// Kept through the rust-fontconfig 5.0 merge: the ALIAS-PRUNE tests that
    /// used to sit beside this one were deleted with `should_prune_family`,
    /// which 5.0's `prune_script_groups` / `prune_chain_to_used_chars`
    /// replaced. This test is about the diagnostic, not the pruning, and the
    /// fix it guards is still in `report_unresolved_families`.
    #[test]
    fn a_missing_family_is_reported_through_the_diagnostics_ring() {
        let _g = azul_core::diagnostics::test_lock().lock();
        azul_core::diagnostics::clear();

        let mut resolved = ResolvedFontChains::default();
        resolved
            .unresolved_families
            .insert("Totally Not Installed Sans".to_string());
        report_unresolved_families(&resolved);

        assert!(
            azul_core::diagnostics::any_contains("Totally Not Installed Sans"),
            "the warning must be recorded, not just printed: {:?}",
            azul_core::diagnostics::recorded()
        );
    }
}

/// MAILENG6 item 1 (the font bug TABLES left OPEN): the font stacks the
/// document collects must include the face EVERY text node asks for, in
/// particular a text node that follows an element of another weight or
/// style (`<p><b>bold</b> tail</p>`). Font-independent: these read the
/// collected selector stacks, not shaped glyphs.
#[cfg(test)]
mod text_node_font_stack_tests {
    use azul_core::dom::Dom;
    use azul_css::css::Css;

    use super::*;

    fn text(s: &str) -> Dom {
        Dom::create_text_do_not_use_without_block_level_wrapper(s)
    }

    /// `<body><p>{children}</p></body>` with no author CSS (UA only).
    fn paragraph(children: Vec<Dom>) -> StyledDom {
        let mut dom = Dom::create_body()
            .with_children(vec![Dom::create_p().with_children(children.into())].into());
        StyledDom::create(&mut dom, Css::empty())
    }

    fn collected_weights_and_styles(sd: &StyledDom) -> Vec<(FcWeight, FontStyle)> {
        let platform = azul_css::system::Platform::current();
        collect_font_stacks_from_styled_dom(sd, &platform)
            .font_stacks
            .iter()
            .map(|stack| (stack[0].request.fc_weight(), stack[0].request.style))
            .collect()
    }

    #[test]
    fn the_text_after_a_bold_element_collects_its_own_regular_font() {
        let sd = paragraph(vec![
            Dom::create_b().with_children(vec![text("bold")].into()),
            text(" tail"),
        ]);
        let got = collected_weights_and_styles(&sd);
        assert!(
            got.iter()
                .any(|(w, s)| *w == FcWeight::Normal && *s == FontStyle::Normal),
            "\" tail\" is regular text: its regular stack must be collected, or its face is \
             never loaded and the run shapes to nothing: {got:?}"
        );
        assert!(
            got.iter().any(|(w, _)| *w >= FcWeight::Bold),
            "\"bold\" keeps its bold stack: {got:?}"
        );
    }

    #[test]
    fn the_text_after_an_italic_element_collects_its_own_upright_font() {
        let sd = paragraph(vec![
            Dom::create_i().with_children(vec![text("it")].into()),
            text(" tail"),
        ]);
        let got = collected_weights_and_styles(&sd);
        assert!(
            got.iter()
                .any(|(w, s)| *w == FcWeight::Normal && *s == FontStyle::Normal),
            "\" tail\" is upright: {got:?}"
        );
        assert!(
            got.iter().any(|(_, s)| *s == FontStyle::Italic),
            "\"it\" keeps its italic stack: {got:?}"
        );
    }

    #[test]
    fn a_text_nodes_font_is_read_from_the_text_node_itself_not_from_the_node_before_it() {
        // `<b><i></i>bold</b>`: the only text is bold and upright; the node
        // right before it in document order is an (empty) bold ITALIC
        // element, whose style it must not take.
        let sd = paragraph(vec![
            Dom::create_b().with_children(vec![Dom::create_i(), text("bold")].into())
        ]);
        let got = collected_weights_and_styles(&sd);
        assert!(
            got.iter()
                .any(|(w, s)| *w >= FcWeight::Bold && *s == FontStyle::Normal),
            "the only text is bold and upright: {got:?}"
        );
        assert!(
            !got.iter().any(|(_, s)| *s == FontStyle::Italic),
            "no text of the document is italic, so no italic stack: {got:?}"
        );
    }
}

#[cfg(test)]
mod audit_a3_solver_tests {
    use azul_css::props::basic::font::{StyleFontFamily, StyleFontFamilyVec};

    use super::*;

    fn family(name: &str) -> StyleFontFamilyVec {
        StyleFontFamilyVec::from_vec(vec![StyleFontFamily::System(name.to_string().into())])
    }

    /// A3-solver-33. The font-stack memo is keyed by a 64-bit hash of its
    /// inputs and answered a hit without looking at them: two inputs with one
    /// hash were served each other's stack. An entry answers only for the
    /// inputs it was built from. (No two real inputs with one hash can be
    /// written down, so the entry is asked directly, as a colliding key
    /// would ask it.)
    ///
    /// Mutation: `font_stack_memo_answer` returning the stack without
    /// comparing serves Iosevka's stack to Menlo.
    #[test]
    fn a_font_stack_memo_entry_answers_only_for_the_inputs_it_was_built_from() {
        let (iosevka, menlo) = (family("Iosevka"), family("Menlo"));
        let request = FontRequest::default();
        let stack = build_font_selector_stack_memo(
            &mut FontStackMemo::default(),
            &iosevka,
            None,
            FcWeight::Normal,
            FontStyle::Normal,
        );
        let entry = (
            font_stack_memo_inputs(&iosevka, None, Some("dark"), None, &request),
            stack.clone(),
        );

        let same = font_stack_memo_answer(&entry, &iosevka, None, Some("dark"), None, &request);
        assert_eq!(same.map(|s| s.len()), Some(stack.len()), "its own inputs: the stack");

        assert!(
            font_stack_memo_answer(&entry, &menlo, None, Some("dark"), None, &request).is_none(),
            "another family behind the same key must not get this stack"
        );
        assert!(
            font_stack_memo_answer(&entry, &iosevka, None, Some("light"), None, &request).is_none(),
            "nor another theme"
        );
        assert!(
            font_stack_memo_answer(&entry, &iosevka, None, None, None, &request).is_none(),
            "nor no theme"
        );
        let bolder = request.clone().with_weight_bucket(FcWeight::Bold);
        assert!(
            font_stack_memo_answer(&entry, &iosevka, None, Some("dark"), None, &bolder).is_none(),
            "nor another weight"
        );
        let between = request.clone().with_weight(350.0);
        assert!(
            font_stack_memo_answer(&entry, &iosevka, None, Some("dark"), None, &between).is_none(),
            "nor another weight of the same bucket"
        );
        let italic = request.clone().with_style(FontStyle::Italic);
        assert!(
            font_stack_memo_answer(&entry, &iosevka, None, Some("dark"), None, &italic).is_none(),
            "nor another style"
        );
        let wide = request.clone().with_stretch(125.0);
        assert!(
            font_stack_memo_answer(&entry, &iosevka, None, Some("dark"), None, &wide).is_none(),
            "nor another stretch"
        );
        let settings = request.with_settings(&[(*b"wght", 650.0)]);
        assert!(
            font_stack_memo_answer(&entry, &iosevka, None, Some("dark"), None, &settings).is_none(),
            "nor other variation settings"
        );
    }

    /// A3-solver-20b. The inputs a style is shared by ([`StyleInputs`]) name
    /// the pass they were read in, as the node key does - the viewport, the
    /// cascade - and the system style; and a plain text node and a plain
    /// inline box HAVE inputs (without them no label takes a style by value).
    ///
    /// Mutation: `viewport: (0, 0)`, `cascade_epoch: 0` or `system_style: 0` in
    /// `style_inputs_of` leaves equal what is expected to differ here; a
    /// `style_inputs_of` that answers `None` for every node fails the first
    /// `expect`.
    #[test]
    fn the_inputs_of_a_style_name_the_viewport_the_cascade_and_the_system_style() {
        use azul_core::dom::Dom;

        // body(0) > span(1) > text(2).
        let mut sd = StyledDom::create_from_dom(
            Dom::create_body().with_child(Dom::create_span_with_text("label")),
        );
        let (span, text) = (NodeId::new(1), NodeId::new(2));
        let viewport = PhysicalSize::new(800.0, 600.0);
        let plain = style_inputs_of(&sd, text, None, viewport)
            .expect("a text node at rest with nothing declared on it is keyed by its inputs");
        assert!(
            style_inputs_of(&sd, span, None, viewport).is_some(),
            "a plain inline box at rest is keyed by its inputs"
        );
        assert_eq!(
            style_inputs_of(&sd, text, None, viewport),
            Some(plain),
            "the same node asked again"
        );
        assert_ne!(
            style_inputs_of(&sd, text, None, PhysicalSize::new(801.0, 600.0)),
            Some(plain),
            "another viewport width"
        );
        assert_ne!(
            style_inputs_of(&sd, text, None, PhysicalSize::new(800.0, 601.0)),
            Some(plain),
            "another viewport height"
        );
        let system = std::sync::Arc::new(azul_css::system::SystemStyle::default());
        assert_ne!(
            style_inputs_of(&sd, text, Some(&system), viewport),
            Some(plain),
            "another system style"
        );
        sd.css_property_cache.downcast_mut().cascade_epoch += 1;
        assert_ne!(
            style_inputs_of(&sd, text, None, viewport),
            Some(plain),
            "another cascade"
        );
    }
    /// A3-solver-49. A node's letter- and word-spacing are the same value at
    /// rest (read from the compact cache) and hovered (read from the cascade,
    /// which holds no rule): no spacing is one value, `Spacing::default()`.
    ///
    /// Mutation: `spacing_of_px` returning `PxF(px)` for every `px` makes the
    /// resting style's spacings `PxF(0.0)` and the hovered one's `Px(0)`.
    #[test]
    fn a_hovered_node_has_the_spacings_it_has_at_rest() {
        use azul_core::dom::Dom;

        // body(0) > span(1) > text(2).
        let sd = StyledDom::create_from_dom(
            Dom::create_body().with_child(Dom::create_span_with_text("label")),
        );
        let text = NodeId::new(2);
        let viewport = PhysicalSize::new(800.0, 600.0);
        let rest = sd.styled_nodes.as_container()[text].styled_node_state;
        let hovered = StyledNodeState {
            hover: true,
            ..rest
        };
        let at_rest = get_style_properties_for_state(&sd, text, None, viewport, &rest);
        let under_the_pointer =
            get_style_properties_for_state(&sd, text, None, viewport, &hovered);
        assert_eq!(at_rest.letter_spacing, crate::text3::cache::Spacing::default());
        assert_eq!(at_rest.word_spacing, crate::text3::cache::Spacing::default());
        assert_eq!(under_the_pointer.letter_spacing, at_rest.letter_spacing);
        assert_eq!(under_the_pointer.word_spacing, at_rest.word_spacing);
    }
}

#[cfg(test)]
#[path = "getters_test.rs"]
mod getters_test;

#[cfg(test)]
#[path = "currentcolor_test.rs"]
mod currentcolor_test;

#[cfg(test)]
#[path = "outline_test.rs"]
mod outline_test;

#[cfg(test)]
#[path = "text_scale_test.rs"]
mod text_scale_test;
