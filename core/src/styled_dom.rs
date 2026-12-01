//! `StyledDom` - the result of applying CSS styles to a DOM tree.
//!
//! This module contains [`StyledDom`], which is produced by combining a [`Dom`]
//! with a [`Css`] stylesheet via [`StyledDom::create`]. It stores the flattened
//! node hierarchy, per-node styled states, cascade information, and the CSS
//! property cache. Restyle operations (`restyle_nodes_hover`, etc.) allow
//! incremental updates when pseudo-class states change at runtime.
//!
//! `StyledDom` is the primary input to the layout engine.

use alloc::{
    boxed::Box,
    collections::btree_map::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};
use core::{
    fmt,
    hash::{Hash, Hasher},
};

use azul_css::{
    css::Css,
    props::{
        basic::{StyleFontFamily, StyleFontFamilyVec, StyleFontSize},
        property::{
            BoxDecorationBreakValue, BreakInsideValue, CaretAnimationDurationValue,
            CaretColorValue, ColumnCountValue, ColumnFillValue, ColumnRuleColorValue,
            ColumnRuleStyleValue, ColumnRuleWidthValue, ColumnSpanValue, ColumnWidthValue,
            ContentValue, CounterIncrementValue, CounterResetValue, CssProperty, CssPropertyType,
            FlowFromValue, FlowIntoValue, RegionFragmentValue, WrapFlowValue, WrapThroughValue,
            LayoutAlignContentValue,
            LayoutAlignItemsValue,
            LayoutAlignSelfValue, LayoutBorderBottomWidthValue, LayoutBorderLeftWidthValue,
            LayoutBorderRightWidthValue, LayoutBorderTopWidthValue, LayoutBoxSizingValue,
            LayoutClearValue, LayoutColumnGapValue, LayoutDisplayValue, LayoutFlexBasisValue,
            LayoutFlexDirectionValue, LayoutFlexGrowValue, LayoutFlexShrinkValue,
            LayoutFlexWrapValue, LayoutFloatValue, LayoutGapValue, LayoutGridAutoColumnsValue,
            LayoutGridAutoFlowValue, LayoutGridAutoRowsValue, LayoutGridColumnValue,
            LayoutGridRowValue, LayoutGridTemplateColumnsValue, LayoutGridTemplateRowsValue,
            LayoutHeightValue, LayoutInsetBottomValue, LayoutJustifyContentValue,
            LayoutJustifyItemsValue, LayoutJustifySelfValue, LayoutLeftValue,
            LayoutMarginBottomValue, LayoutMarginLeftValue, LayoutMarginRightValue,
            LayoutMarginTopValue, LayoutMaxHeightValue, LayoutMaxWidthValue, LayoutMinHeightValue,
            LayoutMinWidthValue, LayoutOverflowValue, LayoutPaddingBottomValue,
            LayoutPaddingLeftValue, LayoutPaddingRightValue, LayoutPaddingTopValue,
            LayoutPositionValue, LayoutRightValue, LayoutRowGapValue, LayoutScrollbarWidthValue,
            LayoutTextJustifyValue, LayoutTopValue, LayoutWidthValue, LayoutWritingModeValue,
            LayoutZIndexValue, OrphansValue, PageBreakValue, RelayoutScope,
            SelectionBackgroundColorValue, SelectionColorValue, ShapeImageThresholdValue,
            ShapeMarginValue, ShapeOutsideValue, StringSetValue, StyleBackfaceVisibilityValue,
            StyleBackgroundContentVecValue, StyleBackgroundPositionVecValue,
            StyleBackgroundRepeatVecValue, StyleBackgroundSizeVecValue,
            StyleBorderBottomColorValue, StyleBorderBottomLeftRadiusValue,
            StyleBorderBottomRightRadiusValue, StyleBorderBottomStyleValue,
            StyleBorderLeftColorValue, StyleBorderLeftStyleValue, StyleBorderRightColorValue,
            StyleBorderRightStyleValue, StyleBorderTopColorValue, StyleBorderTopLeftRadiusValue,
            StyleBorderTopRightRadiusValue, StyleBorderTopStyleValue, StyleBoxShadowValue,
            StyleCursorValue, StyleDirectionValue, StyleFilterVecValue, StyleFontFamilyVecValue,
            StyleFontSizeValue, StyleFontValue, StyleHyphensValue, StyleLetterSpacingValue,
            StyleLineHeightValue, StyleMixBlendModeValue, StyleOpacityValue,
            StylePerspectiveOriginValue, StyleScrollbarColorValue, StyleTabSizeValue,
            StyleTextAlignValue, StyleTextColorValue, StyleTransformOriginValue,
            StyleTransformVecValue, StyleVisibilityValue, StyleWhiteSpaceValue,
            StyleWordSpacingValue, WidowsValue,
        },
        style::StyleTextColor,
    },
    AzString,
};

use crate::{
    callbacks::Update,
    dom::{Dom, DomId, NodeData, NodeDataVec, OptionTabIndex, TabIndex, TagId},
    events::{RelayoutNodes, RestyleNodes},
    id::{
        Node, NodeDataContainer, NodeDataContainerRef, NodeDataContainerRefMut, NodeHierarchy,
        NodeId,
    },
    menu::Menu,
    prop_cache::{CssPropertyCache, CssPropertyCachePtr},
    refany::{RefAny, RefAnyHolder},
    resources::{Au, ImageCache, ImageRef, ImmediateFontId, RendererResources},
    style::{
        construct_html_cascade_tree, matches_html_element, rule_ends_with, CascadeInfo,
        CascadeInfoVec,
    },
    FastBTreeSet, OrderedMap,
};

#[repr(C)]
#[derive(Debug, Clone, PartialEq, Hash, PartialOrd, Eq, Ord)]
pub struct ChangedCssProperty {
    pub previous_state: StyledNodeState,
    pub previous_prop: CssProperty,
    pub current_state: StyledNodeState,
    pub current_prop: CssProperty,
}

impl_option!(
    ChangedCssProperty,
    OptionChangedCssProperty,
    copy = false,
    [Debug, Clone, PartialEq, Hash, PartialOrd, Eq, Ord]
);

impl_vec!(
    ChangedCssProperty,
    ChangedCssPropertyVec,
    ChangedCssPropertyVecDestructor,
    ChangedCssPropertyVecDestructorType,
    ChangedCssPropertyVecSlice,
    OptionChangedCssProperty
);
impl_vec_debug!(ChangedCssProperty, ChangedCssPropertyVec);
impl_vec_partialord!(ChangedCssProperty, ChangedCssPropertyVec);
impl_vec_clone!(
    ChangedCssProperty,
    ChangedCssPropertyVec,
    ChangedCssPropertyVecDestructor
);
impl_vec_partialeq!(ChangedCssProperty, ChangedCssPropertyVec);

/// Focus state change for restyle operations
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusChange {
    /// Node that lost focus (if any)
    pub lost_focus: Option<NodeId>,
    /// Node that gained focus (if any)
    pub gained_focus: Option<NodeId>,
}

/// Hover state change for restyle operations
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverChange {
    /// Nodes that the mouse left
    pub left_nodes: Vec<NodeId>,
    /// Nodes that the mouse entered
    pub entered_nodes: Vec<NodeId>,
}

/// Active (mouse down) state change for restyle operations
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveChange {
    /// Nodes that were deactivated (mouse up)
    pub deactivated: Vec<NodeId>,
    /// Nodes that were activated (mouse down)
    pub activated: Vec<NodeId>,
}

/// Whether `state` has the interaction state `ty` raised; `false` for the
/// states a node does not change on its own (`:disabled`, `:checked`, ...).
pub(crate) const fn state_is_raised(
    state: &StyledNodeState,
    ty: azul_css::dynamic_selector::PseudoStateType,
) -> bool {
    use azul_css::dynamic_selector::PseudoStateType as P;
    match ty {
        P::Hover => state.hover,
        P::Active => state.active,
        P::Focus => state.focused,
        P::FocusVisible => state.focus_visible,
        P::SeatFocus => state.seat_focused,
        P::FocusWithin => state.focus_within,
        P::Dragging => state.dragging,
        P::DragOver => state.drag_over,
        P::Backdrop => state.backdrop,
        _ => false,
    }
}

/// Result of a restyle operation, indicating what needs to be updated
#[derive(Debug, Clone, Default)]
pub struct RestyleResult {
    /// Nodes whose CSS properties changed, with details of the changes
    pub changed_nodes: RestyleNodes,
    /// Whether layout needs to be recalculated (layout properties changed)
    pub needs_layout: bool,
    /// Whether display list needs regeneration (visual properties changed)
    pub needs_display_list: bool,
    /// Whether only GPU-level properties changed (opacity, transform)
    /// If true and `needs_display_list` is false, we can update via GPU without display list
    /// rebuild
    pub gpu_only_changes: bool,
    /// The highest `RelayoutScope` seen across all property changes.
    ///
    /// This enables the IFC incremental layout optimization (Phase 2):
    /// - `None`      -> repaint only, zero layout work
    /// - `IfcOnly`   -> only the affected IFC needs re-shaping/repositioning
    /// - `SizingOnly`-> this node's size changed, parent repositions siblings
    /// - `Full`      -> full subtree relayout
    ///
    /// When `max_relayout_scope <= IfcOnly`, the layout engine can skip
    /// full `calculate_layout_for_subtree` and use the IFC fast path instead.
    pub max_relayout_scope: RelayoutScope,
}

impl RestyleResult {
    /// Returns true if any changes occurred
    #[must_use]
    pub fn has_changes(&self) -> bool {
        !self.changed_nodes.is_empty()
    }

    /// Merge another `RestyleResult` into this one
    pub fn merge(&mut self, other: Self) {
        for (node_id, changes) in other.changed_nodes {
            self.changed_nodes
                .entry(node_id)
                .or_default()
                .extend(changes);
        }
        self.needs_layout = self.needs_layout || other.needs_layout;
        self.needs_display_list = self.needs_display_list || other.needs_display_list;
        self.gpu_only_changes = self.gpu_only_changes && other.gpu_only_changes;
        // Keep the highest (most expensive) scope
        if other.max_relayout_scope > self.max_relayout_scope {
            self.max_relayout_scope = other.max_relayout_scope;
        }
    }
}

/// Note: multiple states can be active at the same time
///
/// Tracks all CSS pseudo-class states for a node.
/// Each flag is independent - a node can be both :hover and :focus simultaneously.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Hash, PartialOrd, Eq, Ord, Default)]
pub struct StyledNodeState {
    /// Element is being hovered (:hover)
    pub hover: bool,
    /// Element is active/being clicked (:active)
    pub active: bool,
    /// Element has focus (:focus)
    pub focused: bool,
    /// Element is disabled (:disabled)
    pub disabled: bool,
    /// Element is checked/selected (:checked)
    pub checked: bool,
    /// Element or descendant has focus (:focus-within)
    pub focus_within: bool,
    /// Link has been visited (:visited)
    pub visited: bool,
    /// Window is not focused (:backdrop) - GTK compatibility
    pub backdrop: bool,
    /// Element is currently being dragged (:dragging)
    pub dragging: bool,
    /// A dragged element is over this drop target (:drag-over)
    pub drag_over: bool,
    /// The PROMPT of an empty editable is being styled (`::placeholder`).
    ///
    /// A pseudo-ELEMENT rather than a state of the node: it is never set on
    /// a real node during the cascade. The engine turns it on for the single
    /// resolve that produces the prompt's own style, so `::placeholder`
    /// rules travel the same bucketing/inheritance/lookup path as `:hover`
    /// and `:focus` instead of needing storage of their own.
    pub placeholder: bool,
    /// A NON-primary pointer seat focuses this node (`:seat-focus`,
    /// 9b-ii-a-i-d-iii-a). Independent of `focused`, which is the primary's.
    pub seat_focused: bool,
    /// The node's focus should be SEEN (`:focus-visible`): it came from the
    /// keyboard or assistive technology, not a click. Raised only with
    /// `focused`, from `FocusManager::focus_is_visible`; focus rings read it.
    pub focus_visible: bool,
}

impl fmt::Debug for StyledNodeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut v = Vec::new();
        if self.hover {
            v.push("hover");
        }
        if self.active {
            v.push("active");
        }
        if self.focused {
            v.push("focused");
        }
        if self.focus_visible {
            v.push("focus_visible");
        }
        if self.disabled {
            v.push("disabled");
        }
        if self.checked {
            v.push("checked");
        }
        if self.seat_focused {
            v.push("seat_focused");
        }
        if self.focus_within {
            v.push("focus_within");
        }
        if self.visited {
            v.push("visited");
        }
        if self.backdrop {
            v.push("backdrop");
        }
        if self.dragging {
            v.push("dragging");
        }
        if self.drag_over {
            v.push("drag_over");
        }
        if v.is_empty() {
            v.push("normal");
        }
        write!(f, "{v:?}")
    }
}

impl StyledNodeState {
    /// Creates a new state with all states set to false (normal state).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            hover: false,
            active: false,
            focused: false,
            disabled: false,
            checked: false,
            focus_within: false,
            visited: false,
            backdrop: false,
            dragging: false,
            drag_over: false,
            placeholder: false,
            seat_focused: false,
            focus_visible: false,
        }
    }

    /// Check if a specific pseudo-state is active
    #[must_use]
    pub const fn has_state(&self, state_type: u8) -> bool {
        match state_type {
            0 => true, // Normal is always active
            1 => self.hover,
            2 => self.active,
            3 => self.focused,
            4 => self.disabled,
            5 => self.checked,
            6 => self.focus_within,
            7 => self.visited,
            8 => self.backdrop,
            9 => self.dragging,
            10 => self.drag_over,
            11 => self.seat_focused,
            12 => self.focus_visible,
            _ => false,
        }
    }

    /// Returns true if no special state is active (just normal)
    #[must_use]
    pub const fn is_normal(&self) -> bool {
        !self.hover
            && !self.active
            && !self.focused
            && !self.disabled
            && !self.checked
            && !self.focus_within
            && !self.visited
            && !self.backdrop
            && !self.dragging
            && !self.drag_over
            // The `::placeholder` pseudo-ELEMENT is NOT the normal state:
            // leaving it out here sent the prompt's resolve down the
            // compact-cache fast path, which is keyed for the normal state,
            // so a `::placeholder` rule silently never applied.
            && !self.placeholder
            && !self.seat_focused
            && !self.focus_visible
    }

    /// Create from `PseudoStateFlags`
    #[must_use]
    pub const fn from_pseudo_state_flags(
        flags: &azul_css::dynamic_selector::PseudoStateFlags,
    ) -> Self {
        Self {
            hover: flags.hover,
            active: flags.active,
            focused: flags.focused,
            disabled: flags.disabled,
            checked: flags.checked,
            focus_within: flags.focus_within,
            visited: flags.visited,
            backdrop: flags.backdrop,
            dragging: flags.dragging,
            drag_over: flags.drag_over,
            placeholder: flags.placeholder,
            seat_focused: flags.seat_focused,
            focus_visible: flags.focus_visible,
        }
    }
}

/// A styled Dom node
// Per-DOM-node hot type passed by reference throughout the layout/style
// pipeline; kept non-Copy on purpose so it isn't silently bulk-copied and to
// avoid trivially_copy_pass_by_ref churn across the many &StyledNode callers.
#[allow(missing_copy_implementations)]
#[repr(C)]
#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd)]
pub struct StyledNode {
    /// Current state of this styled node (used later for caching the style / layout)
    pub styled_node_state: StyledNodeState,
}

impl_option!(
    StyledNode,
    OptionStyledNode,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd]
);

impl_vec!(
    StyledNode,
    StyledNodeVec,
    StyledNodeVecDestructor,
    StyledNodeVecDestructorType,
    StyledNodeVecSlice,
    OptionStyledNode
);
impl_vec_mut!(StyledNode, StyledNodeVec);
impl_vec_debug!(StyledNode, StyledNodeVec);
impl_vec_partialord!(StyledNode, StyledNodeVec);
impl_vec_clone!(StyledNode, StyledNodeVec, StyledNodeVecDestructor);
impl_vec_partialeq!(StyledNode, StyledNodeVec);

impl StyledNodeVec {
    /// Returns an immutable container reference for indexed access.
    #[must_use]
    pub fn as_container(&self) -> NodeDataContainerRef<'_, StyledNode> {
        NodeDataContainerRef {
            internal: self.as_ref(),
        }
    }
    /// Returns a mutable container reference for indexed access.
    pub fn as_container_mut(&mut self) -> NodeDataContainerRefMut<'_, StyledNode> {
        NodeDataContainerRefMut {
            internal: self.as_mut(),
        }
    }
}

#[test]
#[allow(clippy::used_underscore_binding)] // intentional `_`-prefix (FFI/api.json pub field, or
                                          // cfg-gated binding); access is deliberate
fn test_css_styling_with_nested_divs() {
    let s = "
        html, body, p {
            margin: 0;
            padding: 0;
        }
        #div1 {
            border: solid black;
            height: 2in;
            position: absolute;
            top: 1in;
            width: 3in;
        }
        div div {
            background: blue;
            height: 1in;
            position: fixed;
            width: 1in;
        }
    ";

    let css = azul_css::parser2::new_from_str(s);
    let mut _styled_dom = Dom::create_body().with_children(
        vec![Dom::create_div()
            .with_ids_and_classes(vec![crate::dom::IdOrClass::Id("div1".to_string().into())].into())
            .with_children(vec![Dom::create_div()].into())]
        .into(),
    );
    _styled_dom.add_component_css(css.0);
}

/// Regression test for the calc.c "frame ≥2 loses all backgrounds" bug:
/// `recompute_inheritance_and_compact_cache()` must reproduce the
/// `hot_flags` that `create_from_compact_dom` produced on frame 1. If the
/// recompute path silently drops to the getters-only `build_compact_cache`
/// variant, `HOT_FLAG_HAS_BACKGROUND` is never written, the renderer's
/// `has_any_background()` negative fast-path returns false for every node,
/// and every painted background vanishes on the next layout pass.
#[test]
fn test_recompute_preserves_hot_flag_has_background() {
    use azul_css::compact_cache::HOT_FLAG_HAS_BACKGROUND;

    let css_str = "
        body { margin: 0; padding: 0; }
        .painted { background: red; width: 100px; height: 100px; }
    ";
    let css = azul_css::parser2::new_from_str(css_str).0;

    let mut dom = Dom::create_body()
        .with_children(vec![Dom::create_div().with_class("painted".to_string().into())].into());
    let mut styled = StyledDom::create(&mut dom, css);

    // Frame 1: find the painted node by walking its hot_flags.
    let any_bg_frame1 = {
        let cache = styled
            .css_property_cache
            .ptr
            .compact_cache
            .as_ref()
            .expect("compact_cache populated by create_from_compact_dom");
        (0..styled.node_hierarchy.as_ref().len())
            .any(|i| cache.tier2_cold[i].hot_flags & HOT_FLAG_HAS_BACKGROUND != 0)
    };
    assert!(
        any_bg_frame1,
        "frame 1: expected HOT_FLAG_HAS_BACKGROUND on the .painted node",
    );

    // Frame 2+: simulate regenerate_layout rebuilding the compact cache.
    // This is the path the calculator hit on every resize tick, and the
    // one that had silently regressed to the getter-only builder.
    styled.recompute_inheritance_and_compact_cache();

    let any_bg_frame2 = {
        let cache = styled
            .css_property_cache
            .ptr
            .compact_cache
            .as_ref()
            .expect("compact_cache rebuilt by recompute_inheritance_and_compact_cache");
        (0..styled.node_hierarchy.as_ref().len())
            .any(|i| cache.tier2_cold[i].hot_flags & HOT_FLAG_HAS_BACKGROUND != 0)
    };
    assert!(
        any_bg_frame2,
        "frame ≥2 after recompute_inheritance_and_compact_cache: HOT_FLAG_HAS_BACKGROUND \
         disappeared. The recompute path must use build_compact_cache_with_inheritance (not plain \
         build_compact_cache) so apply_css_property_to_compact runs and populates hot_flags for \
         the renderer's negative fast-paths.",
    );
}

/// Calculated hash of a font-family
#[derive(Copy, Clone, Hash, PartialEq, Eq, Ord, PartialOrd)]
pub struct StyleFontFamilyHash(pub u64);

impl ::core::fmt::Debug for StyleFontFamilyHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StyleFontFamilyHash({})", self.0)
    }
}

impl StyleFontFamilyHash {
    /// Computes a 64-bit hash of a font family for cache lookups.
    #[must_use]
    pub fn new(family: &StyleFontFamily) -> Self {
        use core::hash::Hasher;
        let mut hasher = crate::hash::DefaultHasher::new();
        family.hash(&mut hasher);
        Self(hasher.finish())
    }
}

/// Calculated hash of a font-family
#[derive(Copy, Clone, Hash, PartialEq, Eq, Ord, PartialOrd)]
pub struct StyleFontFamiliesHash(pub u64);

impl ::core::fmt::Debug for StyleFontFamiliesHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StyleFontFamiliesHash({})", self.0)
    }
}

impl StyleFontFamiliesHash {
    /// Computes a 64-bit hash of multiple font families for cache lookups.
    #[must_use]
    pub fn new(families: &[StyleFontFamily]) -> Self {
        use core::hash::Hasher;
        let mut hasher = crate::hash::DefaultHasher::new();
        // Prefix with the length so that e.g. `[A, B]` and `[AB]` (or any two
        // family lists whose concatenated element hashes coincide) cannot
        // collide into the same cache key.
        families.len().hash(&mut hasher);
        for f in families {
            f.hash(&mut hasher);
        }
        Self(hasher.finish())
    }
}

/// FFI-safe representation of `Option<NodeId>` as a single `usize`.
///
/// # Encoding (1-based)
///
/// - `inner = 0` -> `None` (no node)
/// - `inner = n > 0` -> `Some(NodeId(n - 1))`
///
/// This type exists because C/C++ cannot use Rust's `Option` type.
/// Use `NodeHierarchyItemId::into_crate_internal` to decode and
/// `NodeHierarchyItemId::from_crate_internal` to encode.
///
/// # Difference from `NodeId`
///
/// - **`NodeId`**: A 0-based array index. `NodeId::new(0)` refers to the first node. Use directly
///  for array indexing: `nodes[node_id.index()]`.
///
/// - **`NodeHierarchyItemId`**: A 1-based encoded `Option<NodeId>`. `inner = 0` means `None`,
///  `inner = 1` means `Some(NodeId(0))`. **Never use `inner` as an array index!** Always decode
///  first.
///
/// # Warning
///
/// The `inner` field uses **1-based encoding**, not a direct index!
/// Never use `inner` directly as an array index - always decode first.
///
/// # Example
///
/// ```ignore
/// // Encoding: Option<NodeId> -> NodeHierarchyItemId
/// let opt = NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(5)));
/// assert_eq!(opt.into_raw(), 6); // 5 + 1 = 6
///
/// // Decoding: NodeHierarchyItemId -> Option<NodeId>
/// let decoded = opt.into_crate_internal();
/// assert_eq!(decoded, Some(NodeId::new(5)));
///
/// // None case
/// let none = NodeHierarchyItemId::none;
/// assert_eq!(none.into_raw(), 0);
/// assert_eq!(none.into_crate_internal(), None);
/// ```
#[derive(Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[repr(C)]
pub struct NodeHierarchyItemId {
    /// Zero-based node index stored as `node_id + 1` internally (`0` = `None` sentinel).
    // Uses 1-based encoding: 0 = None, n > 0 = Some(NodeId(n-1))
    // Do NOT use directly as an array index!
    inner: usize,
}

impl fmt::Debug for NodeHierarchyItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.into_crate_internal() {
            Some(n) => write!(f, "Some(NodeId({n}))"),
            None => write!(f, "None"),
        }
    }
}

impl fmt::Display for NodeHierarchyItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl NodeHierarchyItemId {
    /// Represents `None` (no node). Encoded as `inner = 0`.
    pub const NONE: Self = Self { inner: 0 };

    /// Creates a `NodeHierarchyItemId` from a raw 1-based encoded index (`0` means none).
    ///
    /// # Arguments
    ///
    /// * `value` - Value value as `usize` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// A new `NodeHierarchyItemId` instance initialized via `from_raw` (for example `NodeHierarchyItemId::from_raw(...)`).
    #[inline]
    #[must_use]
    pub const fn from_raw(value: usize) -> Self {
        Self { inner: value }
    }

    /// Returns the raw 1-based encoded value (`0` means none; do not use directly as a zero-based array index).
    ///
    /// # Returns
    ///
    /// Computed `usize` result (for example `0` or `1`).
    #[inline]
    #[must_use]
    pub const fn into_raw(&self) -> usize {
        self.inner
    }
}

impl_option!(
    NodeHierarchyItemId,
    OptionNodeHierarchyItemId,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    NodeHierarchyItemId,
    NodeHierarchyItemIdVec,
    NodeHierarchyItemIdVecDestructor,
    NodeHierarchyItemIdVecDestructorType,
    NodeHierarchyItemIdVecSlice,
    OptionNodeHierarchyItemId
);
impl_vec_mut!(NodeHierarchyItemId, NodeHierarchyItemIdVec);
impl_vec_debug!(NodeHierarchyItemId, NodeHierarchyItemIdVec);
impl_vec_ord!(NodeHierarchyItemId, NodeHierarchyItemIdVec);
impl_vec_eq!(NodeHierarchyItemId, NodeHierarchyItemIdVec);
impl_vec_hash!(NodeHierarchyItemId, NodeHierarchyItemIdVec);
impl_vec_partialord!(NodeHierarchyItemId, NodeHierarchyItemIdVec);
impl_vec_clone!(
    NodeHierarchyItemId,
    NodeHierarchyItemIdVec,
    NodeHierarchyItemIdVecDestructor
);
impl_vec_partialeq!(NodeHierarchyItemId, NodeHierarchyItemIdVec);

impl NodeHierarchyItemId {
    /// Decodes to `Option<NodeId>` (0 = None, n > 0 = Some(NodeId(n-1))).
    #[inline]
    #[must_use]
    pub const fn into_crate_internal(&self) -> Option<NodeId> {
        NodeId::from_usize(self.inner)
    }

    /// Encodes from `Option<NodeId>` (None -> 0, Some(NodeId(n)) -> n+1).
    #[inline]
    #[must_use]
    pub const fn from_crate_internal(t: Option<NodeId>) -> Self {
        Self {
            inner: NodeId::into_raw(&t),
        }
    }
}

impl From<Option<NodeId>> for NodeHierarchyItemId {
    #[inline]
    fn from(opt: Option<NodeId>) -> Self {
        Self::from_crate_internal(opt)
    }
}

impl From<NodeHierarchyItemId> for Option<NodeId> {
    #[inline]
    fn from(id: NodeHierarchyItemId) -> Self {
        id.into_crate_internal()
    }
}

/// Arena-indexed doubly-linked tree node storing parent, sibling, and last-child indices.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[repr(C)]
pub struct NodeHierarchyItem {
    /// Encoded parent node index (`0` when root).
    pub parent: usize,
    /// Encoded previous sibling index (`0` if first child).
    pub previous_sibling: usize,
    /// Encoded next sibling index (`0` if last child).
    pub next_sibling: usize,
    /// Encoded last child index (`0` if leaf node).
    pub last_child: usize,
}

impl_option!(
    NodeHierarchyItem,
    OptionNodeHierarchyItem,
    [Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash]
);

/// Iterator over a DOM node's ancestor chain - see [`hierarchy_ancestors`].
#[derive(Debug)]
pub struct HierarchyAncestors<'a> {
    hierarchy: &'a [NodeHierarchyItem],
    cursor: Option<NodeId>,
    budget: usize,
}

impl Iterator for HierarchyAncestors<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        if self.budget == 0 {
            return None;
        }
        let nid = self.cursor?;
        self.budget -= 1;
        self.cursor = self
            .hierarchy
            .get(nid.index())
            .and_then(NodeHierarchyItem::parent_id);
        Some(nid)
    }
}

/// THE ancestor walk over a `NodeHierarchy` - the DOM-tree twin of
/// `LayoutTree::ancestor_chain`.
///
/// Yields `node` (only when `inclusivity` says so) followed by every parent up
/// to the root, nearest first. `inclusivity` is an argument rather than a
/// property of the function's name because that is exactly the distinction
/// `ScrollManager::find_scroll_parent` used to bury in a `nid != node_id`
/// guard, where no caller could see it.
///
/// The walk is bounded by `hierarchy.len()`: no acyclic path can be longer, so
/// a corrupt parent chain terminates instead of spinning.
#[inline]
pub fn hierarchy_ancestors(
    hierarchy: &[NodeHierarchyItem],
    node: NodeId,
    inclusivity: crate::spaces::Inclusivity,
) -> HierarchyAncestors<'_> {
    let cursor = if inclusivity.includes_self() {
        Some(node)
    } else {
        hierarchy
            .get(node.index())
            .and_then(NodeHierarchyItem::parent_id)
    };
    HierarchyAncestors {
        hierarchy,
        cursor,
        budget: hierarchy.len(),
    }
}

impl NodeHierarchyItem {
    /// Creates a zeroed hierarchy item (no parent, siblings, or children).
    #[must_use]
    pub const fn zeroed() -> Self {
        Self {
            parent: 0,
            previous_sibling: 0,
            next_sibling: 0,
            last_child: 0,
        }
    }
}

impl From<Node> for NodeHierarchyItem {
    fn from(node: Node) -> Self {
        Self {
            parent: NodeId::into_raw(&node.parent),
            previous_sibling: NodeId::into_raw(&node.previous_sibling),
            next_sibling: NodeId::into_raw(&node.next_sibling),
            last_child: NodeId::into_raw(&node.last_child),
        }
    }
}

impl NodeHierarchyItem {
    /// Returns the parent node ID, if any.
    #[must_use]
    pub const fn parent_id(&self) -> Option<NodeId> {
        NodeId::from_usize(self.parent)
    }
    /// Returns the previous sibling node ID, if any.
    #[must_use]
    pub const fn previous_sibling_id(&self) -> Option<NodeId> {
        NodeId::from_usize(self.previous_sibling)
    }
    /// Returns the next sibling node ID, if any.
    #[must_use]
    pub const fn next_sibling_id(&self) -> Option<NodeId> {
        NodeId::from_usize(self.next_sibling)
    }
    /// Returns the first child node ID (`current_node_id` + 1 if has children).
    #[must_use]
    pub fn first_child_id(&self, current_node_id: NodeId) -> Option<NodeId> {
        self.last_child_id().map(|_| current_node_id + 1)
    }
    /// Returns the last child node ID, if any.
    #[must_use]
    pub const fn last_child_id(&self) -> Option<NodeId> {
        NodeId::from_usize(self.last_child)
    }
}

impl_vec!(
    NodeHierarchyItem,
    NodeHierarchyItemVec,
    NodeHierarchyItemVecDestructor,
    NodeHierarchyItemVecDestructorType,
    NodeHierarchyItemVecSlice,
    OptionNodeHierarchyItem
);
impl_vec_mut!(NodeHierarchyItem, NodeHierarchyItemVec);
impl_vec_debug!(AzNode, NodeHierarchyItemVec);
impl_vec_partialord!(AzNode, NodeHierarchyItemVec);
impl_vec_clone!(
    NodeHierarchyItem,
    NodeHierarchyItemVec,
    NodeHierarchyItemVecDestructor
);
impl_vec_partialeq!(AzNode, NodeHierarchyItemVec);

impl NodeHierarchyItemVec {
    /// Returns an immutable container reference for indexed access.
    #[must_use]
    pub fn as_container(&self) -> NodeDataContainerRef<'_, NodeHierarchyItem> {
        NodeDataContainerRef {
            internal: self.as_ref(),
        }
    }
    /// Returns a mutable container reference for indexed access.
    pub fn as_container_mut(&mut self) -> NodeDataContainerRefMut<'_, NodeHierarchyItem> {
        NodeDataContainerRefMut {
            internal: self.as_mut(),
        }
    }
}

impl NodeDataContainerRef<'_, NodeHierarchyItem> {
    /// Returns the number of descendant nodes under the given parent.
    ///
    /// Descendants are contiguous after the node in pre-order, so they end
    /// where the first node that is NOT below it starts: the node's next
    /// sibling - or, for a last child, the next sibling of its nearest
    /// ancestor that has one; the end of the tree only when no ancestor does.
    /// (The end of the tree was taken for every last child, so a node closing
    /// its parent's children claimed every node after it: a Switch's colour
    /// fade, patched over its "subtree", recoloured the switches below it.)
    #[inline]
    #[must_use]
    pub fn subtree_len(&self, parent_id: NodeId) -> usize {
        let self_item_index = parent_id.index();
        let mut node = parent_id;
        let mut next_item_index = self.len();
        // At most one step per node: a malformed parent chain cannot loop.
        for _ in 0..self.len() {
            if let Some(next) = self[node].next_sibling_id() {
                next_item_index = next.index();
                break;
            }
            match self[node].parent_id() {
                Some(parent) if parent.index() < self.len() => node = parent,
                _ => break,
            }
        }
        // saturating: a malformed FastDom can leave next_sibling <= parent,
        // which would underflow-panic the subtraction.
        next_item_index
            .saturating_sub(self_item_index)
            .saturating_sub(1)
    }
}

/// Pre-order hierarchy entry pairing a non-leaf node index with its nesting depth in the DOM tree.
#[derive(Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[repr(C)]
pub struct ParentWithNodeDepth {
    /// Zero-based tree nesting depth (`0` for the root node).
    pub depth: usize,
    /// Hierarchy index of the non-leaf parent node.
    pub node_id: NodeHierarchyItemId,
}

impl_option!(
    ParentWithNodeDepth,
    OptionParentWithNodeDepth,
    [Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash]
);

impl fmt::Debug for ParentWithNodeDepth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{{ depth: {}, node: {:?} }}",
            self.depth,
            self.node_id.into_crate_internal()
        )
    }
}

impl_vec!(
    ParentWithNodeDepth,
    ParentWithNodeDepthVec,
    ParentWithNodeDepthVecDestructor,
    ParentWithNodeDepthVecDestructorType,
    ParentWithNodeDepthVecSlice,
    OptionParentWithNodeDepth
);
impl_vec_mut!(ParentWithNodeDepth, ParentWithNodeDepthVec);
impl_vec_debug!(ParentWithNodeDepth, ParentWithNodeDepthVec);
impl_vec_partialord!(ParentWithNodeDepth, ParentWithNodeDepthVec);
impl_vec_clone!(
    ParentWithNodeDepth,
    ParentWithNodeDepthVec,
    ParentWithNodeDepthVecDestructor
);
impl_vec_partialeq!(ParentWithNodeDepth, ParentWithNodeDepthVec);

/// Mapping entry linking a hit-test WebRender `TagId` back to its DOM `NodeHierarchyItemId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd)]
#[repr(C)]
pub struct TagIdToNodeIdMapping {
    /// Unique hit-testing `TagId` emitted in the WebRender display list.
    // Hit-testing tag ID (not all nodes have a tag, only nodes that are hit-testable)
    pub tag_id: TagId,
    /// Node ID of the node that has a tag
    pub node_id: NodeHierarchyItemId,
    /// Whether this node has a tab-index field
    pub tab_index: OptionTabIndex,
}

impl_option!(
    TagIdToNodeIdMapping,
    OptionTagIdToNodeIdMapping,
    copy = false,
    [Debug, Clone, PartialEq, Eq, Ord, PartialOrd]
);

impl_vec!(
    TagIdToNodeIdMapping,
    TagIdToNodeIdMappingVec,
    TagIdToNodeIdMappingVecDestructor,
    TagIdToNodeIdMappingVecDestructorType,
    TagIdToNodeIdMappingVecSlice,
    OptionTagIdToNodeIdMapping
);
impl_vec_mut!(TagIdToNodeIdMapping, TagIdToNodeIdMappingVec);
impl_vec_debug!(TagIdToNodeIdMapping, TagIdToNodeIdMappingVec);
impl_vec_partialord!(TagIdToNodeIdMapping, TagIdToNodeIdMappingVec);
impl_vec_clone!(
    TagIdToNodeIdMapping,
    TagIdToNodeIdMappingVec,
    TagIdToNodeIdMappingVecDestructor
);
impl_vec_partialeq!(TagIdToNodeIdMapping, TagIdToNodeIdMappingVec);

/// Display-list tree hierarchy group anchored at a positioned/stacking node and its child groups.
#[derive(Debug, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct ContentGroup {
    /// The parent of the current node group, i.e. either the root node (0)
    /// or the last positioned node ()
    pub root: NodeHierarchyItemId,
    /// Node ids in order of drawing
    pub children: ContentGroupVec,
}

impl_option!(
    ContentGroup,
    OptionContentGroup,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd]
);

impl_vec!(
    ContentGroup,
    ContentGroupVec,
    ContentGroupVecDestructor,
    ContentGroupVecDestructorType,
    ContentGroupVecSlice,
    OptionContentGroup
);
impl_vec_mut!(ContentGroup, ContentGroupVec);
impl_vec_debug!(ContentGroup, ContentGroupVec);
impl_vec_partialord!(ContentGroup, ContentGroupVec);
impl_vec_clone!(ContentGroup, ContentGroupVec, ContentGroupVecDestructor);
impl_vec_partialeq!(ContentGroup, ContentGroupVec);

/// The node lists a [`StyledDom`] DERIVES from its node data, each ascending by
/// node: what is asked per event of "every node that ..." without a walk over
/// every node. Made in ONE place ([`Self::of`]): `StyledDom::create` and
/// [`StyledDom::rebuild_derived_node_lists`] call it, and
/// `StyledDom::append_child_with_index` carries the four lists the same way.
/// A list added here is carried at those three places and nowhere else.
struct DerivedNodeLists {
    /// Nodes with a callback on a window event (`EventFilter::Window`).
    window_callbacks: Vec<NodeHierarchyItemId>,
    /// Nodes with a callback or a dataset.
    datasets: Vec<NodeHierarchyItemId>,
    /// Nodes that can take focus (`NodeData::is_focusable`).
    focusable: Vec<NodeHierarchyItemId>,
    /// Nodes with a marker (`NodeData::get_marker`).
    markers: Vec<NodeHierarchyItemId>,
}

impl DerivedNodeLists {
    /// The lists of `node_data`, in one pass.
    fn of(node_data: &[NodeData]) -> Self {
        let mut lists = Self {
            window_callbacks: Vec::new(),
            datasets: Vec::new(),
            focusable: Vec::new(),
            markers: Vec::new(),
        };
        for (node_id, c) in node_data.iter().enumerate() {
            let id = NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(node_id)));
            let cbs = c.get_callbacks();
            if !cbs.is_empty() || c.get_dataset().is_some() {
                lists.datasets.push(id);
            }
            if cbs
                .iter()
                .any(|cb| matches!(cb.event, crate::dom::EventFilter::Window(_)))
            {
                lists.window_callbacks.push(id);
            }
            if c.is_focusable() {
                lists.focusable.push(id);
            }
            if c.get_marker().is_some() {
                lists.markers.push(id);
            }
        }
        lists
    }
}

/// Resolved DOM tree paired with per-node cascade metadata, focusable lists, hit-test tags, and computed CSS cache.
#[derive(Debug, PartialEq, Clone)]
#[repr(C)]
pub struct StyledDom {
    /// Hierarchy index of the root node (always index 0).
    pub root: NodeHierarchyItemId,
    /// Flat node arena linking parents, siblings, and last children.
    pub node_hierarchy: NodeHierarchyItemVec,
    /// Per-node attributes, callbacks, flags, and semantic `NodeType` entries indexed by `NodeHierarchyItemId`.
    pub node_data: NodeDataVec,
    /// Resolved styled state entries aligned one-to-one with `node_data`.
    pub styled_nodes: StyledNodeVec,
    /// Sibling count / last-child metadata used for CSS pseudo-class matching.
    pub cascade_info: CascadeInfoVec,
    /// Indices of nodes that register window-level or global event callbacks.
    pub nodes_with_window_callbacks: NodeHierarchyItemIdVec,
    /// Indices of nodes carrying attached `RefAny` user datasets.
    pub nodes_with_datasets: NodeHierarchyItemIdVec,
    /// Every node that can take focus (`NodeData::is_focusable`: a link, a
    /// button, an input, a contenteditable node, a node with a tab index or
    /// a focus callback), ascending. Derived from `node_data`
    /// (`DerivedNodeLists`): a Tab press reads this list, not every node.
    pub focusable_nodes: NodeHierarchyItemIdVec,
    /// Every node with a marker (`NodeData::get_marker`), ascending. Derived
    /// from `node_data` (`DerivedNodeLists`): a lookup by marker compares
    /// the markers of these nodes, not of every node.
    pub nodes_with_markers: NodeHierarchyItemIdVec,
    /// Mapping table from hit-test WebRender `TagId` values back to DOM nodes.
    pub tag_ids_to_node_ids: TagIdToNodeIdMappingVec,
    /// Pre-order list of parent nodes and depths for fast bottom-up / top-down traversal.
    pub non_leaf_nodes: ParentWithNodeDepthVec,
    /// Shared cache storing matched and cascaded CSS properties per node and interaction state.
    pub css_property_cache: CssPropertyCachePtr,
    /// The ID of this DOM in the layout tree (for multi-DOM support with `VirtualViews`)
    pub dom_id: DomId,
}
impl_option!(
    StyledDom,
    OptionStyledDom,
    copy = false,
    [Debug, Clone, PartialEq]
);

impl Default for StyledDom {
    fn default() -> Self {
        let root_node: NodeHierarchyItem = Node::ROOT.into();
        let root_node_id: NodeHierarchyItemId =
            NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO));
        Self {
            root: root_node_id,
            node_hierarchy: vec![root_node].into(),
            node_data: vec![NodeData::create_body()].into(),
            styled_nodes: vec![StyledNode::default()].into(),
            cascade_info: vec![CascadeInfo {
                index_in_parent: 0,
                is_last_child: true,
            }]
            .into(),
            tag_ids_to_node_ids: Vec::new().into(),
            non_leaf_nodes: vec![ParentWithNodeDepth {
                depth: 0,
                node_id: root_node_id,
            }]
            .into(),
            nodes_with_window_callbacks: Vec::new().into(),
            nodes_with_datasets: Vec::new().into(),
            focusable_nodes: Vec::new().into(),
            nodes_with_markers: Vec::new().into(),
            css_property_cache: CssPropertyCachePtr::new(CssPropertyCache::empty(1)),
            dom_id: DomId::ROOT_ID,
        }
    }
}

impl RefAnyHolder for StyledDom {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        for node in self.node_data.as_mut() {
            node.for_each_refany(visit);
        }
    }
}

/// Per-field heap-byte breakdown of a `StyledDom`.
#[derive(Debug, Clone, Copy, Default)]
pub struct StyledDomMemoryReport {
    pub node_count: usize,
    pub node_hierarchy_bytes: usize,
    pub node_data_bytes: usize,
    pub styled_nodes_bytes: usize,
    pub cascade_info_bytes: usize,
    pub tag_ids_bytes: usize,
    pub non_leaf_nodes_bytes: usize,
    pub callback_vecs_bytes: usize,
    pub css_property_cache: crate::prop_cache::CssPropertyCacheBreakdown,
}

impl StyledDomMemoryReport {
    #[must_use]
    pub const fn total_bytes(&self) -> usize {
        self.node_hierarchy_bytes
            + self.node_data_bytes
            + self.styled_nodes_bytes
            + self.cascade_info_bytes
            + self.tag_ids_bytes
            + self.non_leaf_nodes_bytes
            + self.callback_vecs_bytes
            + self.css_property_cache.total_bytes()
    }
}

/// `AZ_CASCADE_TRACE=1`: one line per cascade-invalidating decision.
///
/// The two questions this exists to answer are the ones that gate any further
/// work on `CssPropertyCache::css_props` (24.2 MB, the largest remaining line
/// item): how often is the compact cache REBUILT, and how often does the
/// dynamic selector context actually change?
///
/// `css_props` is written only by `restyle()` and is therefore fully
/// reproducible from `retained_author_css`, so it could be pruned of
/// compact-encoded Normal properties and re-derived on demand — but only if
/// rebuilds are RARE. `prune_compact_normal_props` currently refuses to prune
/// it, citing a per-frame rebuild; that claim is untested, and the e2e runner
/// does not exercise `set_dynamic_selector_context` at all, so it cannot be
/// tested there. Run a real app with this dial to settle it.
#[cfg(feature = "std")]
pub(crate) fn cascade_trace(msg: impl FnOnce() -> String) {
    // The environment's `AZ_CASCADE_TRACE` (installed once at the start): the dial is
    // configuration of the process.
    if crate::diagnostics::settings().cascade_trace {
        eprintln!("[cascade] {}", msg());
    }
}

#[cfg(not(feature = "std"))]
pub(crate) fn cascade_trace(_: impl FnOnce() -> alloc::string::String) {}

impl StyledDom {
    /// Approximate heap bytes retained by this `StyledDom`, broken out by field.
    #[must_use]
    pub fn memory_report(&self) -> StyledDomMemoryReport {
        let n = self.node_data.len();
        StyledDomMemoryReport {
            node_count: n,
            node_hierarchy_bytes: size_of_val(self.node_hierarchy.as_ref()),
            node_data_bytes: {
                let base = n * size_of::<NodeData>();
                // NodeData contains inline Vecs (callbacks, css_props, datasets)
                // that have their own heap allocations. Approximate:
                let mut inner = 0usize;
                for nd in self.node_data.as_ref() {
                    inner += nd.get_callbacks().len() * 64; // rough per-callback
                                                            // Each rule = path + decls Vec +
                                                            // conditions Vec + priority byte.
                                                            // Approximate at 64 bytes per rule +
                                                            // the heap for declarations.
                    inner += nd.style.rules.as_ref().len() * 64;
                }
                base + inner
            },
            styled_nodes_bytes: n * size_of::<StyledNode>(),
            cascade_info_bytes: n * size_of::<CascadeInfo>(),
            tag_ids_bytes: size_of_val(self.tag_ids_to_node_ids.as_ref()),
            non_leaf_nodes_bytes: size_of_val(self.non_leaf_nodes.as_ref()),
            callback_vecs_bytes: self.nodes_with_window_callbacks.as_ref().len() * 8
                + self.nodes_with_datasets.as_ref().len() * 8
                + self.focusable_nodes.as_ref().len() * 8
                + self.nodes_with_markers.as_ref().len() * 8,
            css_property_cache: self.css_property_cache.ptr.memory_breakdown(),
        }
    }

    /// Creates a new `StyledDom` by applying CSS styles to a DOM tree.
    ///
    /// NOTE: After calling this function, the DOM will be reset to an empty DOM.
    // This is for memory optimization, so that the DOM does not need to be cloned.
    //
    // The CSS will be left in-place, but will be re-ordered
    pub fn create(dom: &mut Dom, css: Css) -> Self {
        Self::create_with_context(dom, css, None)
    }

    /// [`Self::create`], cascading under a known window context from the
    /// start.
    ///
    /// The creation cascade evaluates `@theme` / `@media` / `@os` rules, the
    /// themed UA defaults and every conditional inline declaration against
    /// [`CssPropertyCache::dynamic_context`]. With `None` there is no context
    /// yet — conditional rules do not apply and the UA answers its light
    /// table — and the first [`Self::set_dynamic_selector_context`] the
    /// layout funnel makes re-cascades what depends on it. Passing the
    /// window's context here (what `LayoutWindow::style_user_dom_for` does)
    /// makes that first offer a no-op instead of a second pass, and means a
    /// DOM born in a dark window is dark from its first cascade rather than
    /// light-then-fixed.
    pub fn create_with_context(
        dom: &mut Dom,
        css: Css,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
    ) -> Self {
        Self::create_with_context_inheriting(dom, css, context, Vec::new())
    }

    /// [`Self::create_with_context`] for a DOM whose root inherits from a
    /// HOST outside it (`inherited_from_host`, see
    /// [`CssPropertyCache::inherited_from_host`]): the first cascade already
    /// hands the host's values down - no second pass.
    fn create_with_context_inheriting(
        dom: &mut Dom,
        css: Css,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        use core::mem;

        let mut swap_dom = Dom::create_body();
        mem::swap(dom, &mut swap_dom);

        // Silent-loss fix: this entry point used to DISCARD every
        // node-attached stylesheet (`Dom::with_css` / `add_component_css`) —
        // the string parsed, rode the Dom to here, and vanished in the
        // CompactDom conversion, while `create_from_dom` applied it. The
        // classic split-brain constructor: half the callers styled nothing
        // and nobody was told (a `width:260px; height:100px` box silently
        // laid out auto-sized). Collect + subtree-scope exactly like
        // `create_from_dom` (#47), APPENDED after the caller's stylesheet —
        // inline rules already carry `rule_priority::INLINE`, so the cascade
        // ranks them correctly regardless of order.
        swap_dom.fixup_children_estimated();
        let mut next_scope_id = 0usize;
        scope_inline_css(&mut swap_dom, &mut next_scope_id);
        let mut node_css: Vec<Css> = Vec::new();
        let prepare_steps = next_scope_id + take_css_from_dom(&mut swap_dom, &mut node_css);
        let css = if node_css.is_empty() {
            css
        } else {
            let mut combined_rules = css.rules.into_library_owned_vec();
            let mut combined_keyframes = css.keyframes.into_library_owned_vec();
            for c in node_css {
                combined_rules.extend(c.rules.into_library_owned_vec());
                combined_keyframes.extend(c.keyframes.into_library_owned_vec());
            }
            let mut merged = Css::new(combined_rules);
            merged.keyframes = combined_keyframes.into();
            merged
        };

        let mut styled =
            Self::create_from_prepared_dom(swap_dom, css, context, inherited_from_host);
        styled
            .css_property_cache
            .downcast_mut()
            .dom_prepare_steps
            .add(prepare_steps as u64);
        styled
    }

    /// The flatten and the cascade of a DOM that is PREPARED: its node
    /// counts are exact (`fixup_children_estimated`), its nodes' sheets are
    /// scoped and taken out of it (`scope_inline_css`, `take_css_from_dom`)
    /// and merged into `css`. Both constructors prepare the DOM themselves
    /// and end here; `create_from_dom_inheriting` used to hand its prepared
    /// DOM to `create_with_context_inheriting`, which walked it three more
    /// times to prepare it again and found nothing to do.
    fn create_from_prepared_dom(
        dom: Dom,
        css: Css,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        let mut styled_dom =
            Self::unstyled_from_prepared_dom(dom, css, context, inherited_from_host);
        styled_dom.cascade_at_rest();
        styled_dom
    }

    /// The flatten of [`Self::create_from_prepared_dom`] without its cascade
    /// ([`Self::unstyled_from_compact_dom`]).
    fn unstyled_from_prepared_dom(
        dom: Dom,
        css: Css,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        let compact_dom: CompactDom = dom.into();
        let node_hierarchy: NodeHierarchyItemVec = compact_dom
            .node_hierarchy
            .as_ref()
            .internal
            .iter()
            .map(|i| (*i).into())
            .collect::<Vec<NodeHierarchyItem>>()
            .into();

        Self::unstyled_from_compact_dom(
            compact_dom,
            css,
            node_hierarchy,
            context,
            inherited_from_host,
        )
    }

    /// Creates a `StyledDom` from a `FastDom` (arena-based DOM).
    ///
    /// This skips the `convert_dom_into_compact_dom` tree->arena conversion
    /// entirely since `FastDom` already has flat `NodeHierarchyItemVec` and
    /// `NodeDataVec`. CSS is collected from `CssWithNodeIdVec`.
    #[must_use]
    pub fn create_from_fast_dom(fast_dom: crate::dom::FastDom) -> Self {
        Self::create_from_fast_dom_inheriting(fast_dom, None, &[], Vec::new())
    }

    /// [`Self::create_from_fast_dom`] with what [`Self::create_from_dom_inheriting`]
    /// takes beside the DOM: the window context the first cascade runs under, the
    /// USER-origin sheets (appended after the DOM's own, never scoped) and what the root
    /// inherits from a host outside the DOM. For the same nodes, hierarchy and sheets
    /// the result is the `StyledDom` the tree path makes: the sheets of
    /// `fast_dom.css` are scoped to their owners' subtrees as `scope_inline_css` scopes
    /// them and merged in the order they are listed (a `Dom` that carries its tree flat
    /// lists them as `take_css_from_dom` takes them out of a tree:
    /// `Dom::into_fast_dom`).
    #[must_use]
    pub fn create_from_fast_dom_inheriting(
        fast_dom: crate::dom::FastDom,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        user_sheets: &[Css],
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        let mut styled_dom = Self::unstyled_from_fast_dom_inheriting(
            fast_dom,
            context,
            user_sheets,
            inherited_from_host,
        );
        styled_dom.cascade_at_rest();
        styled_dom
    }

    /// [`Self::create_from_fast_dom_inheriting`] WITHOUT its cascade: the sheets of
    /// `fast_dom.css` scoped and merged with `user_sheets`, the arenas taken as they are -
    /// and the result left unstyled ([`Self::unstyled_from_compact_dom`] says what that
    /// is), as [`Self::unstyled_from_dom_inheriting`] leaves the DOM it flattens.
    #[must_use]
    pub fn unstyled_from_fast_dom_inheriting(
        fast_dom: crate::dom::FastDom,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        user_sheets: &[Css],
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        use azul_css::css::Css;

        // 1. Merge CSS from CssWithNodeIdVec into a single Css, scoping each node-attached
        //    stylesheet to its owner's subtree (#47): push_front a Root([owner, owner+subtree_len])
        //    selector so inline/XML css can't leak globally — the same scoping the recursive
        //    create_from_dom path applies via scope_inline_css. `node_id` is the owner's flat id (0
        //    = root).
        let mut combined_rules: Vec<azul_css::css::CssRuleBlock> = Vec::new();
        let mut combined_keyframes: Vec<azul_css::css::Keyframes> = Vec::new();
        let css_entries = fast_dom.css.into_library_owned_vec();
        {
            let hierarchy = fast_dom.node_hierarchy.as_container();
            for mut css_with_id in css_entries {
                // Keyframes are name-global (no scoping): collect before the
                // rules are consumed. Later definitions win at resolve time.
                combined_keyframes.extend(
                    core::mem::take(&mut css_with_id.css.keyframes).into_library_owned_vec(),
                );
                let owner = css_with_id.node_id;
                let end = if owner < hierarchy.len() {
                    owner + hierarchy.subtree_len(NodeId::new(owner))
                } else {
                    owner
                };
                for mut rule in css_with_id.css.rules.into_library_owned_vec() {
                    // Bare-declaration wrappers (INLINE priority) stay
                    // node-only; a stylesheet's `* { ... }` (AUTHOR/UA
                    // priority) scopes to the whole subtree. See
                    // push_front_scope_for.
                    let node_only = rule.priority >= azul_css::css::rule_priority::INLINE;
                    rule.path.push_front_scope_for(owner, end, node_only);
                    combined_rules.push(rule);
                }
            }
        }
        // The user-origin sheets after the DOM's own, unscoped, as
        // `create_from_dom_inheriting` appends them.
        for css in user_sheets {
            combined_rules.extend(css.rules.clone().into_library_owned_vec());
            combined_keyframes.extend(css.keyframes.clone().into_library_owned_vec());
        }
        let combined_css = if combined_rules.is_empty() && combined_keyframes.is_empty() {
            Css::empty()
        } else {
            let mut css = Css::new(combined_rules);
            css.keyframes = combined_keyframes.into();
            css
        };

        // 2. Convert NodeHierarchyItemVec → NodeHierarchy (Vec<Node>) for cascade tree computation
        let node_hierarchy_items = fast_dom.node_hierarchy;
        let nodes: Vec<Node> = node_hierarchy_items
            .as_ref()
            .iter()
            .map(|item| Node {
                parent: NodeId::from_usize(item.parent),
                previous_sibling: NodeId::from_usize(item.previous_sibling),
                next_sibling: NodeId::from_usize(item.next_sibling),
                last_child: NodeId::from_usize(item.last_child),
            })
            .collect();
        let node_hierarchy_internal = NodeHierarchy { internal: nodes };

        // 3. Build CompactDom from the flat arenas (no conversion needed)
        let node_data_vec = fast_dom.node_data.into_library_owned_vec();
        let compact_dom = CompactDom {
            node_hierarchy: node_hierarchy_internal,
            node_data: NodeDataContainer {
                internal: node_data_vec,
            },
            root: NodeId::ZERO,
        };

        // 4. The unstyled DOM of the arenas (generated nodes, presentational hints, the
        //    tree tables); the cascade is the caller's.
        Self::unstyled_from_compact_dom(
            compact_dom,
            combined_css,
            node_hierarchy_items,
            context,
            inherited_from_host,
        )
    }

    /// Internal: creates `StyledDom` from a `CompactDom` + CSS + pre-built hierarchy items.
    /// Shared by both the Slow path (create -> `convert_dom_into_compact_dom` -> this)
    /// and the Fast path (`create_from_fast_dom` -> this).
    #[allow(clippy::similar_names)] // domain-standard coordinate/control-point names
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose parser/builder/dispatch
                                     // (one branch per input variant)
    fn create_from_compact_dom(
        compact_dom: CompactDom,
        css: Css,
        node_hierarchy: NodeHierarchyItemVec,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        let mut styled_dom = Self::unstyled_from_compact_dom(
            compact_dom,
            css,
            node_hierarchy,
            context,
            inherited_from_host,
        );
        styled_dom.cascade_at_rest();
        styled_dom
    }

    /// The first half of [`Self::create_from_compact_dom`]: the DOM as a `StyledDom` whose
    /// cascade has NOT run. Its arena is final (the generated nodes are in, the
    /// presentational hints are declarations), its tree tables are made (`cascade_info`,
    /// `non_leaf_nodes`, the derived node lists), every node is at rest, and its property
    /// cache is empty but for what the cascade starts from: the window's context, what the
    /// root inherits from a host, and the merged sheet, which waits in
    /// `retained_author_css`. No property of it can be read and it has no hit-test tags
    /// until [`Self::cascade_at_rest`] or [`Self::cascade_reusing`] ran.
    ///
    /// It exists for a rebuild that reconciles BEFORE it styles (the diff-first pipeline):
    /// the reconciliation reads the node data and the hierarchy only, and with its result
    /// the states can be raised first and the cascade run once, for the nodes that changed.
    #[allow(clippy::similar_names)] // domain-standard coordinate/control-point names
    fn unstyled_from_compact_dom(
        mut compact_dom: CompactDom,
        mut css: Css,
        node_hierarchy: NodeHierarchyItemVec,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        // The `::before` / `::after` nodes the stylesheet's `content` rules
        // make join the tree first: everything below reads the final arena.
        let node_hierarchy: NodeHierarchyItemVec =
            if crate::generated_content::insert_generated_nodes(&mut compact_dom, &mut css) {
                compact_dom
                    .node_hierarchy
                    .as_ref()
                    .internal
                    .iter()
                    .map(|i| (*i).into())
                    .collect::<Vec<NodeHierarchyItem>>()
                    .into()
            } else {
                node_hierarchy
            };

        // HTML's presentational hints (`<table width cellpadding>`, `<td
        // bgcolor align nowrap>`): the attributes the XML loaders keep on
        // the node become inline declarations in front of each element's
        // own style, before the cascade reads any node data. Every way to a
        // `StyledDom` passes here (both loaders, a built `Dom`). The hints are
        // CSS declarations, so without the CSS parser there are none.
        #[cfg(feature = "css_parser")]
        crate::xml::attributes::apply_presentational_hints(
            &mut compact_dom.node_data.internal,
            node_hierarchy.as_container().internal,
        );

        let node_count = compact_dom.len();

        let non_leaf_nodes = compact_dom
            .node_hierarchy
            .as_ref()
            .get_parents_sorted_by_depth();

        let mut styled_nodes = vec![
            StyledNode {
                styled_node_state: StyledNodeState::new()
            };
            node_count
        ];

        let mut css_property_cache = CssPropertyCache::empty(compact_dom.node_data.len());
        // Installed BEFORE the cascade below so that every stage of it — the
        // author @-rule gating in `restyle`, the themed UA table in
        // `apply_ua_css`, the conditional inline declarations the compact
        // builder (and `compute_inherited_values`) evaluate — answers for the
        // window this DOM is about to be shown in. See `create_with_context`.
        css_property_cache.dynamic_context = context.map(Box::new);
        // What the root inherits from a host outside this DOM, installed
        // before the cascade for the same reason: every stage reads it where
        // it reads a parent (`CssPropertyCache::inherited_from_host`).
        css_property_cache.inherited_from_host = inherited_from_host;

        let html_tree = construct_html_cascade_tree(
            &compact_dom.node_hierarchy.as_ref(),
            &non_leaf_nodes[..],
            &compact_dom.node_data.as_ref(),
        );

        let non_leaf_nodes = non_leaf_nodes
            .iter()
            .map(|(depth, node_id)| ParentWithNodeDepth {
                depth: *depth,
                node_id: NodeHierarchyItemId::from_crate_internal(Some(*node_id)),
            })
            .collect::<Vec<_>>();

        let non_leaf_nodes: ParentWithNodeDepthVec = non_leaf_nodes.into();

        // The sheet waits on the cache for the cascade ([`Self::cascade_at_rest`], or the
        // one that keeps the rows of the DOM before: [`Self::cascade_reusing`]).
        css_property_cache.retained_author_css = css;

        // The derived node lists (window listeners, callback / dataset nodes,
        // the nodes that can take focus, the nodes with a marker) in ONE pass
        // over the node data: the pass that asked "is there a callback or a
        // dataset at all?" visited every node of a DOM without one anyway.
        // (No cascade writes a field they read: it fills the text of generated nodes.)
        let derived = DerivedNodeLists::of(compact_dom.node_data.as_ref().internal);
        Self {
            root: NodeHierarchyItemId::from_crate_internal(Some(compact_dom.root)),
            node_hierarchy,
            node_data: compact_dom.node_data.internal.into(),
            cascade_info: html_tree.internal.into(),
            styled_nodes: styled_nodes.into(),
            tag_ids_to_node_ids: Vec::new().into(),
            nodes_with_window_callbacks: derived.window_callbacks.into(),
            nodes_with_datasets: derived.datasets.into(),
            focusable_nodes: derived.focusable.into(),
            nodes_with_markers: derived.markers.into(),
            non_leaf_nodes,
            css_property_cache: CssPropertyCachePtr::new(css_property_cache),
            dom_id: DomId::ROOT_ID,
        }
    }

    /// The second half of [`Self::create_from_compact_dom`]: the cascade of a DOM that
    /// [`Self::unstyled_from_compact_dom`] made, with every node AT REST whatever states the
    /// nodes hold - the sheet matched, the UA defaults, the inherited values, the compact
    /// cache, the text of generated nodes, the prune, the hit-test tags, `:backdrop`. A
    /// caller that raised states before it lets the rules that read them see them afterwards,
    /// as a rebuild always has ([`Self::restyle_for_raised_states`],
    /// [`Self::a_raised_state_hands_values_down`]).
    #[allow(clippy::too_many_lines)] // the passes of a cascade, in order
    pub fn cascade_at_rest(&mut self) {
        let cascade_dbg = crate::profile::memory_enabled();
        let node_count = self.node_data.as_ref().len();
        let mut css = core::mem::take(
            &mut self
                .css_property_cache
                .downcast_mut()
                .retained_author_css,
        );

        // A new DOM's nodes are in no interaction state yet. (The tag ids
        // are generated below, once, from the compact cache.)
        self.css_property_cache.downcast_mut().restyle_cascade(
            &mut css,
            &self.node_data.as_container(),
            &self.node_hierarchy,
            &self.non_leaf_nodes,
            &self.cascade_info.as_container(),
            &[],
        );

        // Retain the author stylesheet on the cache (this used to `drop(css)` to
        // save ~500 KiB, but that made runtime-inserted nodes unstyleable: the
        // rules were gone, so nothing could ever re-run the cascade for them —
        // see e2e/bug-inserted-node-no-author-css.json).
        self.css_property_cache.downcast_mut().retained_author_css = css;

        // Apply UA defaults + compute inherited values so consumers that
        // read `css_property_cache.computed_values` (the web/HTML
        // renderer in `dll/src/web/html_render.rs`) see resolved
        // properties. The compact cache below stores the same info in
        // a different layout for the desktop renderer; computed_values
        // is the "tall" form that the web renderer's CSS emitter
        // (`emit_css_from_cache`) walks per node.
        self.css_property_cache.downcast_mut().apply_ua_css_in_tree(
            self.node_data.as_container().internal,
            self.node_hierarchy.as_container().internal,
        );
        // A new DOM has every node at rest: no state to inherit from.
        self.css_property_cache
            .downcast_mut()
            .compute_inherited_values(
                self.node_hierarchy.as_container().internal,
                self.node_data.as_container().internal,
                &[],
            );

        let prev_font_hashes: Vec<u64> = self
            .css_property_cache
            .downcast_mut()
            .compact_cache
            .as_ref()
            .map(|c| c.prev_font_hashes.clone())
            .unwrap_or_default();
        let compact = self
            .css_property_cache
            .downcast_mut()
            .build_compact_cache_with_inheritance(
                self.node_data.as_container().internal,
                self.node_hierarchy.as_container().internal,
                &[],
                &prev_font_hashes,
            );
        self.css_property_cache.downcast_mut().compact_cache = Some(compact);
        // The generated nodes' text, from what the cascade resolved (before
        // the prune drops the entries the counters read).
        crate::generated_content::fill_generated_text(
            self.node_data.as_container_mut().internal,
            self.node_hierarchy.as_container().internal,
            &self.css_property_cache.ptr,
            &[],
        );
        let css_property_cache = self.css_property_cache.downcast_mut();
        let pre_prune = if cascade_dbg {
            Some(css_property_cache.memory_breakdown())
        } else {
            None
        };
        css_property_cache.prune_compact_normal_props();
        if let Some(pre) = pre_prune {
            let post = css_property_cache.memory_breakdown();
            #[cfg(feature = "std")]
            eprintln!(
                "[PRUNE] css_props {} → {} KiB  cascaded {} → {} KiB  (saved {} KiB)",
                pre.css_props_bytes / 1024,
                post.css_props_bytes / 1024,
                pre.cascaded_props_bytes / 1024,
                post.cascaded_props_bytes / 1024,
                (pre.total_bytes().saturating_sub(post.total_bytes())) / 1024
            );
            #[cfg(not(feature = "std"))]
            let _ = post;
        }

        let tag_ids = css_property_cache
            .generate_tag_ids(&self.node_data.as_container(), &self.node_hierarchy);
        self.tag_ids_to_node_ids = tag_ids.into();

        if cascade_dbg {
            let bd = self.css_property_cache.downcast_mut().memory_breakdown();
            #[cfg(feature = "std")]
            eprintln!(
                "[CASCADE] {} nodes  cascaded_props={} KiB  css_props={} KiB  compact={} KiB  \
                 computed={} KiB  total={} KiB",
                node_count,
                bd.cascaded_props_bytes / 1024,
                bd.css_props_bytes / 1024,
                bd.compact_cache_bytes / 1024,
                bd.computed_values_bytes / 1024,
                bd.total_bytes() / 1024
            );
            #[cfg(not(feature = "std"))]
            let _ = bd;
        }

        #[cfg(feature = "table_layout")]
        if let Err(_e) = crate::dom_table::generate_anonymous_table_elements(self) {}

        // A DOM born in an inactive window is `:backdrop` from its first frame.
        self.sync_backdrop_state();
    }

    /// Flattens `dom`, merges its CSS stylesheets, resolves the cascade and UA defaults, and returns a styled `StyledDom`.
    ///
    /// # Arguments
    ///
    /// * `dom` - Dom parameter (`Dom`, for example `Dom::create_div()`).
    ///
    /// # Returns
    ///
    /// A new `StyledDom` instance initialized via `create_from_dom` (for example `StyledDom::create_from_dom(...)`).
    #[must_use]
    pub fn create_from_dom(dom: Dom) -> Self {
        Self::create_from_dom_with_context(dom, None)
    }

    /// [`Self::create_from_dom`] cascading under a known window context from
    /// the first pass — see [`Self::create_with_context`].
    #[must_use]
    pub fn create_from_dom_with_context(
        dom: Dom,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
    ) -> Self {
        Self::create_from_dom_with_user_sheets(dom, context, &[])
    }

    /// [`Self::create_from_dom_with_context`] with USER-origin stylesheets:
    /// the end user's rice (`azul_css::rice`), which addresses the whole
    /// window rather than the subtree of a node. They are appended after the
    /// DOM's own sheets and never scoped - hung on the root `Dom` instead, a
    /// rice's `* { ... }` at or above `rule_priority::INLINE` would be scoped
    /// to the root node alone (`scope_inline_css`). Their rules carry their
    /// own priorities and conditions (`@theme(<theme>)`).
    #[must_use]
    pub fn create_from_dom_with_user_sheets(
        dom: Dom,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        user_sheets: &[Css],
    ) -> Self {
        Self::create_from_dom_inheriting(dom, context, user_sheets, Vec::new())
    }

    /// [`Self::create_from_dom_with_user_sheets`] for a DOM HOSTED by a node
    /// of another one - the content of a `VirtualView`: its root inherits
    /// `inherited_from_host` (the host's values,
    /// [`CssPropertyCache::inherited_values_for_hosted_dom`]) as any element
    /// inherits from its parent, from the first cascade on. Empty = a
    /// document of its own, exactly
    /// [`Self::create_from_dom_with_user_sheets`].
    #[must_use]
    pub fn create_from_dom_inheriting(
        dom: Dom,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        user_sheets: &[Css],
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        let mut styled_dom =
            Self::unstyled_from_dom_inheriting(dom, context, user_sheets, inherited_from_host);
        styled_dom.cascade_at_rest();
        styled_dom
    }

    /// [`Self::create_from_dom_inheriting`] WITHOUT its cascade: the sheets of the DOM's
    /// nodes scoped, taken and merged with `user_sheets`, the DOM flattened - and the
    /// result left unstyled ([`Self::unstyled_from_compact_dom`] says what that is). The
    /// caller runs [`Self::cascade_at_rest`] (together the two are
    /// `create_from_dom_inheriting`, which is written as exactly that) or, with the DOM
    /// before at hand, [`Self::cascade_reusing`].
    #[must_use]
    pub fn unstyled_from_dom_inheriting(
        dom: Dom,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        user_sheets: &[Css],
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        use azul_css::css::Css;

        // A `Dom` that carries its tree flat (`DomBuilder::finish`) goes to the unstyled
        // DOM from its arenas: no tree is built, walked or flattened in between. The
        // result is the one the tree path below makes of the tree the `Dom` stands for
        // (`unstyled_from_fast_dom_inheriting`); the cascade is the caller's either way.
        let mut dom = match dom.into_fast_dom() {
            Ok(fast_dom) => {
                return Self::unstyled_from_fast_dom_inheriting(
                    fast_dom,
                    context,
                    user_sheets,
                    inherited_from_host,
                );
            }
            Err(dom) => dom,
        };

        // #47: scope each node's inline css to its subtree BEFORE collecting, so a
        // non-root node's with_css cannot leak to the whole tree. Uses the same
        // pre-order ids the flatten (convert_dom_into_compact_dom) will assign;
        // needs estimated_total_children populated first.
        dom.fixup_children_estimated();
        let mut next_scope_id = 0usize;
        scope_inline_css(&mut dom, &mut next_scope_id);

        // 1. Take all CSS objects out of the recursive Dom tree (now scoped):
        //    the flat tree does not carry them, and a copy of every sheet
        //    only to drop the original (collect, then strip) was a parse's
        //    worth of allocations per node with a style of its own.
        let mut all_css = Vec::new();
        let prepare_steps = next_scope_id + take_css_from_dom(&mut dom, &mut all_css);
        // ... and the user-origin sheets after them, unscoped (already past
        // `scope_inline_css`, which only walks the DOM's own sheets).
        all_css.extend(user_sheets.iter().cloned());

        // 2. Merge all CSS objects into one combined Css
        let mut combined_css = if all_css.is_empty() {
            Css::empty()
        } else {
            let mut combined_rules: Vec<azul_css::css::CssRuleBlock> = Vec::new();
            let mut combined_keyframes: Vec<azul_css::css::Keyframes> = Vec::new();
            for css in all_css {
                combined_rules.extend(css.rules.into_library_owned_vec());
                combined_keyframes.extend(css.keyframes.into_library_owned_vec());
            }
            let mut css = Css::new(combined_rules);
            css.keyframes = combined_keyframes.into();
            css
        };

        // 3. Flatten. The DOM is prepared: its counts are exact and its sheets
        //    are scoped, taken and merged above. The cascade is the caller's.
        let mut styled =
            Self::unstyled_from_prepared_dom(dom, combined_css, context, inherited_from_host);
        styled
            .css_property_cache
            .downcast_mut()
            .dom_prepare_steps
            .add(prepare_steps as u64);
        styled
    }

    /// Appends another `StyledDom` as a child to the `self.root`
    /// without re-styling the DOM itself
    ///
    /// # Arguments
    ///
    /// * `other` - Other parameter (`StyledDom`, passed as `StyledDom`).
    pub fn append_child(&mut self, other: Self) {
        let self_root_id = self.root.into_crate_internal().unwrap_or(NodeId::ZERO);
        let current_root_children_count = self_root_id
            .az_children(&self.node_hierarchy.as_container())
            .count();
        self.append_child_with_index(other, current_root_children_count);
        self.finalize_non_leaf_nodes();
    }

    /// Optimized version of `append_child` that takes the child index directly
    /// instead of counting existing children (O(1) instead of O(n))
    pub fn append_child_with_index(&mut self, mut other: Self, child_index: usize) {
        // shift all the node ids in other by self.len()
        let self_len = self.node_hierarchy.as_ref().len();
        let other_len = other.node_hierarchy.as_ref().len();
        let self_root_id = self.root.into_crate_internal().unwrap_or(NodeId::ZERO);
        let other_root_id = other.root.into_crate_internal().unwrap_or(NodeId::ZERO);

        // Use provided index instead of counting children
        other.cascade_info.as_mut()[other_root_id.index()].index_in_parent =
            u32::try_from(child_index).unwrap_or(u32::MAX);
        other.cascade_info.as_mut()[other_root_id.index()].is_last_child = true;

        self.cascade_info.append(&mut other.cascade_info);

        // adjust node hierarchy
        for other in other.node_hierarchy.as_mut().iter_mut() {
            if other.parent != 0 {
                other.parent += self_len;
            }
            if other.previous_sibling != 0 {
                other.previous_sibling += self_len;
            }
            if other.next_sibling != 0 {
                other.next_sibling += self_len;
            }
            if other.last_child != 0 {
                other.last_child += self_len;
            }
        }

        other.node_hierarchy.as_container_mut()[other_root_id].parent =
            NodeId::into_raw(&Some(self_root_id));
        let current_last_child = self.node_hierarchy.as_container()[self_root_id].last_child_id();
        other.node_hierarchy.as_container_mut()[other_root_id].previous_sibling =
            NodeId::into_raw(&current_last_child);
        if let Some(current_last) = current_last_child {
            if self.node_hierarchy.as_container_mut()[current_last]
                .next_sibling_id()
                .is_some()
            {
                self.node_hierarchy.as_container_mut()[current_last].next_sibling +=
                    other_root_id.index() + other_len;
            } else {
                self.node_hierarchy.as_container_mut()[current_last].next_sibling =
                    NodeId::into_raw(&Some(NodeId::new(self_len + other_root_id.index())));
            }
        }
        self.node_hierarchy.as_container_mut()[self_root_id].last_child =
            NodeId::into_raw(&Some(NodeId::new(self_len + other_root_id.index())));

        self.node_hierarchy.append(&mut other.node_hierarchy);
        self.node_data.append(&mut other.node_data);
        self.styled_nodes.append(&mut other.styled_nodes);
        self.get_css_property_cache_mut()
            .append(other.get_css_property_cache_mut());
        // What the appended subtree inherits and its compact entries are its
        // own cascade's until `recompute_inheritance_and_compact_cache` runs.
        self.get_css_property_cache_mut().composed_since_recompute = true;

        // Tag IDs are globally unique (AtomicUsize counter) and never collide,
        // so we only shift node_id (which changes when DOMs are merged).
        for tag_id_node_id in &mut other.tag_ids_to_node_ids {
            tag_id_node_id.node_id.inner += self_len;
        }

        self.tag_ids_to_node_ids
            .append(&mut other.tag_ids_to_node_ids);

        for nid in &mut other.nodes_with_window_callbacks {
            nid.inner += self_len;
        }
        self.nodes_with_window_callbacks
            .append(&mut other.nodes_with_window_callbacks);

        for nid in &mut other.nodes_with_datasets {
            nid.inner += self_len;
        }
        self.nodes_with_datasets
            .append(&mut other.nodes_with_datasets);

        for nid in &mut other.focusable_nodes {
            nid.inner += self_len;
        }
        self.focusable_nodes.append(&mut other.focusable_nodes);

        for nid in &mut other.nodes_with_markers {
            nid.inner += self_len;
        }
        self.nodes_with_markers
            .append(&mut other.nodes_with_markers);

        // edge case: if the other StyledDom consists of only one node
        // then it is not a parent itself
        if other_len != 1 {
            for other_non_leaf_node in &mut other.non_leaf_nodes {
                other_non_leaf_node.node_id.inner += self_len;
                other_non_leaf_node.depth += 1;
            }
            self.non_leaf_nodes.append(&mut other.non_leaf_nodes);
            // NOTE: Sorting deferred - call finalize_non_leaf_nodes() after all appends
        }
    }

    /// Call this after all `append_child_with_index` operations are complete
    /// to sort `non_leaf_nodes` by depth (required for correct rendering)
    /// Makes the lists this DOM derives from its node data
    /// (`nodes_with_window_callbacks`, `nodes_with_datasets`,
    /// `focusable_nodes`, `nodes_with_markers`) again, in one pass.
    ///
    /// `create` makes them and `append_child_with_index` carries them. Call
    /// this after anything ELSE wrote `node_data` of a DOM that is kept: a
    /// carry of a rebuild's fresh values (the marker is carried without
    /// being compared), a tab index set by a callback, a node spliced in.
    /// Without it a node that became focusable or got a marker in place is
    /// in no list: Tab passes it, a lookup by its marker finds nothing. (A
    /// node that STOPPED being one only costs its readers a look: they ask
    /// the node again.)
    pub fn rebuild_derived_node_lists(&mut self) {
        let derived = DerivedNodeLists::of(self.node_data.as_ref());
        self.nodes_with_window_callbacks = derived.window_callbacks.into();
        self.nodes_with_datasets = derived.datasets.into();
        self.focusable_nodes = derived.focusable.into();
        self.nodes_with_markers = derived.markers.into();
    }

    pub fn finalize_non_leaf_nodes(&mut self) {
        self.non_leaf_nodes.sort_by(|a, b| a.depth.cmp(&b.depth));
    }

    /// Same as `append_child()`, but as a builder method
    ///
    /// # Arguments
    ///
    /// * `other` - Other parameter (`StyledDom`, passed as `StyledDom`).
    ///
    /// # Returns
    ///
    /// Updated `StyledDom` with `child` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_child(mut self, other: Self) -> Self {
        self.append_child(other);
        self
    }

    /// Sets the context menu for the root node
    ///
    /// # Arguments
    ///
    /// * `context_menu` - Context menu parameter (`Menu`, passed as `Menu`).
    pub fn set_context_menu(&mut self, context_menu: Menu) {
        if let Some(root_id) = self.root.into_crate_internal() {
            self.node_data.as_container_mut()[root_id].set_context_menu(context_menu);
        }
    }

    /// Builder method for setting the context menu
    ///
    /// # Arguments
    ///
    /// * `context_menu` - Context menu parameter (`Menu`, passed as `Menu`).
    ///
    /// # Returns
    ///
    /// Updated `StyledDom` with `context menu` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_context_menu(mut self, context_menu: Menu) -> Self {
        self.set_context_menu(context_menu);
        self
    }

    /// Sets the menu bar for the root node
    ///
    /// # Arguments
    ///
    /// * `menu_bar` - Menu bar parameter (`Menu`, passed as `Menu`).
    pub fn set_menu_bar(&mut self, menu_bar: Menu) {
        if let Some(root_id) = self.root.into_crate_internal() {
            self.node_data.as_container_mut()[root_id].set_menu_bar(menu_bar);
        }
    }

    /// Builder method for setting the menu bar
    ///
    /// # Arguments
    ///
    /// * `menu_bar` - Menu bar parameter (`Menu`, passed as `Menu`).
    ///
    /// # Returns
    ///
    /// Updated `StyledDom` with `menu bar` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_menu_bar(mut self, menu_bar: Menu) -> Self {
        self.set_menu_bar(menu_bar);
        self
    }

    /// Re-compute inherited CSS values and rebuild the compact layout cache.
    ///
    /// This MUST be called after `append_child()` merges multiple `StyledDom`s.
    /// `append_child()` concatenates the CSS property caches but does NOT
    /// re-run inheritance or rebuild the compact cache. This means:
    ///
    /// 1. **Broken inheritance**: Inherited properties (`color`, `font-size`, `direction`) from the
    ///    parent DOM do not flow into appended subtrees.
    /// 2. **Stale compact cache**: The child's tier 1/2/2b entries still reflect the child's
    ///    isolated cascade, not the composed tree.
    ///
    /// Calling this method after all `append_child()` calls fixes both issues
    /// by re-running a full depth-first inheritance pass and rebuilding the
    /// compact cache from scratch on the composed tree.
    pub fn recompute_inheritance_and_compact_cache(&mut self) {
        cascade_trace(|| "compact cache REBUILT from css_props".to_string());
        // Use the _with_inheritance variant: it does inheritance inline (via
        // parent-compact-field copy) AND populates hot_flags via
        // apply_css_property_to_compact.  The plain build_compact_cache would
        // leave HOT_FLAG_HAS_BACKGROUND / HAS_CLIP_PATH / extra_flags at 0,
        // causing renderer negative fast-paths to skip paint (regression
        // introduced by ff059052b).  No SIGABRT risk — _with_inheritance
        // never pushes to the flat cascaded_props storage.
        let prev_font_hashes: Vec<u64> = self
            .css_property_cache
            .downcast_mut()
            .compact_cache
            .as_ref()
            .map(|c| c.prev_font_hashes.clone())
            .unwrap_or_default();
        let states = self.node_states();
        let compact = self
            .css_property_cache
            .downcast_mut()
            .build_compact_cache_with_inheritance(
                self.node_data.as_container().internal,
                self.node_hierarchy.as_container().internal,
                &states,
                &prev_font_hashes,
            );
        self.css_property_cache.downcast_mut().compact_cache = Some(compact);
        let cache = self.css_property_cache.downcast_mut();
        cache.cascade_epoch = cache.cascade_epoch.wrapping_add(1);
        cache.composed_since_recompute = false;
    }

    /// Whether [`Self::recompute_inheritance_and_compact_cache`] is owed: a
    /// styled DOM was appended ([`Self::append_child`]) and it has not run
    /// since. `false` for a DOM that came out of one cascade - its
    /// inheritance and its compact cache are the composed tree's already, and
    /// running the pass again builds the same tables a second time (a shell
    /// did so for every window DOM it regenerated).
    #[must_use]
    pub fn needs_recompute_after_append(&self) -> bool {
        self.get_css_property_cache().composed_since_recompute
    }

    /// The state every node is in (hover, focus, active, ...), in node order:
    /// what the inheritance passes resolve a node's own declarations under.
    #[must_use]
    pub fn node_states(&self) -> Vec<StyledNodeState> {
        self.styled_nodes
            .as_ref()
            .iter()
            .map(|n| n.styled_node_state)
            .collect()
    }

    /// The whole DOM styled again for the states the nodes are in now, after
    /// a state change moved a value a node hands to its children
    /// (`.bar:hover { color: red }` reaching the text in the bar): the whole
    /// cascade in place, pruned as a created DOM is.
    ///
    /// This used to run the inheritance pass alone (`compute_inherited_values`)
    /// over the rows as they lay. A cascade PRUNES its rows once the compact
    /// cache is built (`prune_compact_normal_props`: the resting values with a
    /// compact encoding, the UA's defaults among them), and the inheritance
    /// pass computes a node's values FROM those rows: run after the prune, it
    /// dropped every inherited value whose declaration was a pruned row - the
    /// root's text colour for every node that inherits it, a link's colour for
    /// the link's text - from `computed_values`, for the whole DOM, on every
    /// hover that handed a value down. (`get_property` then answered nothing,
    /// or the parent's value, where the compact cache still held the right
    /// one.) Callers that know which nodes hand values down ask
    /// [`Self::recascade_subtrees`], which styles those subtrees alone.
    pub fn recompute_inheritance_for_states(&mut self) {
        let css = self.get_css_property_cache().retained_author_css.clone();
        self.restyle(css);
        self.get_css_property_cache_mut().prune_compact_normal_props();
    }

    /// The cascade run again for `roots` and everything below them, under the
    /// states the nodes are in now: what a state change owes when it moved a
    /// value a node hands to its children (`.bar:hover { color: red }`
    /// reaching the text in the bar). The nodes' rows, inherited values,
    /// compact entries and font sizes are made again by the cascade over the
    /// named nodes ([`Self::restyle_changed_nodes`], which builds the rows of
    /// their ancestors again first: the rows a cascade prunes are what a node
    /// inherits from); every other node keeps what it has. Where that cascade
    /// says no (more than half of the DOM, a sheet with `var()`), the whole
    /// cascade runs in place, pruned as a created DOM is.
    pub fn recascade_subtrees(&mut self, roots: &[NodeId]) {
        let count = self.node_data.as_ref().len();
        let mut reached = vec![false; count];
        {
            let hierarchy = self.node_hierarchy.as_container();
            for root in roots {
                if root.index() >= count {
                    continue;
                }
                // The arena is in document order: a subtree is a run of it.
                let end = (root.index() + hierarchy.subtree_len(*root) + 1).min(count);
                for flag in &mut reached[root.index()..end] {
                    *flag = true;
                }
            }
        }
        if !reached.iter().any(|r| *r) {
            return;
        }
        if !self.restyle_changed_nodes(&reached) {
            self.recompute_inheritance_for_states();
        }
    }

    /// Whether `node`'s subtree ends where the arena ends: it is the root, or
    /// the last child of a node that is. Only such a node can take a new last
    /// child at the end of the arena, which keeps the arena in document order
    /// (a node's first child is the node after it).
    #[must_use]
    pub fn is_on_rightmost_spine(&self, node: NodeId) -> bool {
        let hierarchy = self.node_hierarchy.as_container();
        let mut at = self.root.into_crate_internal().unwrap_or(NodeId::ZERO);
        loop {
            if at == node {
                return true;
            }
            match hierarchy[at].last_child_id() {
                Some(last) => at = last,
                None => return false,
            }
        }
    }

    /// Appends `child` as the last child of `parent`, which must be on the
    /// rightmost spine ([`Self::is_on_rightmost_spine`]); false, and nothing
    /// changed, when it is not. The child keeps its own cascade until the
    /// next restyle.
    pub fn append_under_rightmost(&mut self, parent: NodeId, child: Self) -> bool {
        if !self.is_on_rightmost_spine(parent) {
            return false;
        }
        let root = self.root.into_crate_internal().unwrap_or(NodeId::ZERO);
        let new_id = NodeId::new(self.node_data.as_ref().len());
        let root_last_before = self.node_hierarchy.as_container()[root].last_child_id();
        let parent_last_before = self.node_hierarchy.as_container()[parent].last_child_id();
        let index_in_parent = parent.az_children(&self.node_hierarchy.as_container()).count();
        // `append_child` hangs the child under the root; it then moves to
        // `parent`, which the spine puts right before it in document order.
        self.append_child(child);
        if parent != root {
            let mut h = self.node_hierarchy.as_container_mut();
            h[root].last_child = NodeId::into_raw(&root_last_before);
            if let Some(last) = root_last_before {
                h[last].next_sibling = NodeId::into_raw(&None);
            }
            h[new_id].parent = NodeId::into_raw(&Some(parent));
            h[new_id].previous_sibling = NodeId::into_raw(&parent_last_before);
            h[new_id].next_sibling = NodeId::into_raw(&None);
            if let Some(last) = parent_last_before {
                h[last].next_sibling = NodeId::into_raw(&Some(new_id));
            }
            h[parent].last_child = NodeId::into_raw(&Some(new_id));
        }
        let cascade = self.cascade_info.as_mut();
        if let Some(last) = parent_last_before {
            cascade[last.index()].is_last_child = false;
        }
        cascade[new_id.index()].index_in_parent = u32::try_from(index_in_parent).unwrap_or(u32::MAX);
        cascade[new_id.index()].is_last_child = true;
        // The parents by depth follow the new tree: in document order a
        // parent comes before its children, so one pass gives every depth.
        let hierarchy = self.node_hierarchy.as_container();
        let mut depth = vec![0_usize; hierarchy.len()];
        let mut parents = Vec::new();
        for i in 0..hierarchy.len() {
            let id = NodeId::new(i);
            if let Some(p) = hierarchy[id].parent_id().filter(|p| p.index() < i) {
                depth[i] = depth[p.index()] + 1;
            }
            if hierarchy[id].last_child_id().is_some() {
                parents.push(ParentWithNodeDepth {
                    depth: depth[i],
                    node_id: NodeHierarchyItemId::from_crate_internal(Some(id)),
                });
            }
        }
        parents.sort_by_key(|p| p.depth);
        let parents: ParentWithNodeDepthVec = parents.into();
        self.non_leaf_nodes = parents;
        true
    }

    /// Inserts `node`, made by a callback at runtime, as the last child of
    /// `parent`, styled as if the styled DOM had been created with it: the
    /// retained author style sheet reaches it, it gets the `::marker`,
    /// `::before` and `::after` that sheet makes for it, and it inherits from
    /// its parent. A parent that is not on the rightmost spine cannot take a
    /// child at the end of the arena: the node then goes under the root and
    /// false is returned.
    pub fn insert_runtime_child(&mut self, parent: NodeId, node: NodeData) -> bool {
        let mut dom = Dom::create_node(crate::dom::NodeType::Div);
        dom.root = node;
        let styled = Self::create(&mut dom, Css::empty());
        let root = self.root.into_crate_internal().unwrap_or(NodeId::ZERO);
        let new_id = NodeId::new(self.node_data.as_ref().len());
        let placed = self.is_on_rightmost_spine(parent);
        let parent = if placed { parent } else { root };
        // The root is always on the spine.
        self.append_under_rightmost(parent, styled);
        self.extend_author_scopes_for_appended(new_id, parent);
        self.append_generated_nodes_of(new_id);
        self.restyle_retained();
        self.recompute_inheritance_and_compact_cache();
        placed
    }

    /// Re-applies CSS styles to the existing DOM structure.
    /// Grow retained author-CSS subtree scopes to cover a node just appended under
    /// `parent`. Mount/`with_css` rules carry a `Root([start, end])` scope
    /// (`push_front_scope`) that only matches nodes within a node's ORIGINAL subtree
    /// range, so a node appended afterwards falls outside every scope and
    /// `restyle_retained` cannot match it. Appending under `parent` (rightmost-spine
    /// only, so subtrees stay contiguous in the flat arena) grows `parent`'s and its
    /// ancestors' subtrees; bump the inclusive `end` of every scope that already
    /// covers `parent` out to the new node.
    #[allow(clippy::similar_names)] // new_node/parent and the p/n index locals read clearly in
                                    // context
    pub fn extend_author_scopes_for_appended(&mut self, new_node: NodeId, parent: NodeId) {
        use azul_css::css::CssPathSelector;
        let p = parent.index();
        let n = new_node.index();
        let cache = self.css_property_cache.downcast_mut();
        for rule in cache.retained_author_css.rules.as_mut() {
            let mut sels = rule.path.selectors.as_ref().to_vec();
            let mut changed = false;
            for sel in &mut sels {
                if let CssPathSelector::Root(range) = sel {
                    if range.contains(p) && range.end < n {
                        range.end = n;
                        changed = true;
                    }
                }
            }
            if changed {
                rule.path.selectors = sels.into();
            }
        }
    }

    /// Re-run the author cascade from the stylesheet retained at creation /
    /// last `restyle` (`CssPropertyCache::retained_author_css`). Call after a
    /// structural DOM mutation (e.g. inserting a node) so new nodes receive
    /// author CSS; a no-op when no author stylesheet was ever attached.
    /// The PER-TICK override channel: write `user_overridden_properties`
    /// WITHOUT recomputing inheritance or the compact cache. Sound only when
    /// the caller supplies the pixels itself (the transition driver patches
    /// the display list with the interpolated value directly) - every other
    /// caller wants [`Self::restyle_user_property`]. At t=1 the override is
    /// removed and the (correctly cascaded) target shows through.
    ///
    /// Deliberately does NOT bump `CssPropertyCache::cascade_epoch`: the
    /// display-list cache keys on the epoch, and this channel runs every
    /// tick of a transition with the caller patching the list itself.
    pub fn set_user_property_override_fast(
        &mut self,
        node_id: &NodeId,
        new_properties: &[CssProperty],
    ) {
        let node_count = self.node_data.as_ref().len();
        if node_id.index() >= node_count {
            return;
        }
        let cache = self.get_css_property_cache_mut();
        if cache.user_overridden_properties.len() < node_count {
            cache
                .user_overridden_properties
                .resize(node_count, Vec::new());
        }
        for new_prop in new_properties {
            let prop_type = new_prop.get_type();
            let vec = &mut cache.user_overridden_properties[node_id.index()];
            if new_prop.is_initial() {
                if let Ok(idx) = vec.binary_search_by_key(&prop_type, |(k, _)| *k) {
                    vec.remove(idx);
                }
            } else {
                match vec.binary_search_by_key(&prop_type, |(k, _)| *k) {
                    Ok(idx) => vec[idx].1 = new_prop.clone(),
                    Err(idx) => vec.insert(idx, (prop_type, new_prop.clone())),
                }
                if prop_type == CssPropertyType::TextColor {
                    cache.text_color_override_seen = true;
                }
            }
        }
    }

    /// The nodes whose cascade a change of the OWN DATA of the nodes `changed` can move, the
    /// tree and the sheets staying what they are: `reached[i]` for every node index.
    ///
    /// A node's matched rules read the node, its ancestors, and the element siblings before
    /// it and before each of its ancestors (`crate::style::matches_html_element_remembering`:
    /// the compounds left of a subject are reached through the descendant, child and sibling
    /// combinators, never downward and never forward); what it inherits comes from its
    /// parent; its UA defaults and its compact entries are its own and its parent's. So a
    /// changed node reaches itself and its descendants - and, when a rule of the retained
    /// sheet has a sibling combinator (`+`, `~`), the siblings after it with their
    /// descendants, for which this names the whole subtree of its parent.
    #[must_use]
    pub fn nodes_reached_by_changes(&self, changed: &[usize]) -> Vec<bool> {
        let hierarchy = self.node_hierarchy.as_container();
        let n = hierarchy.len();
        let mut reached = vec![false; n];
        let by_sibling = self
            .get_css_property_cache()
            .retained_author_css
            .rules()
            .any(|rule| crate::style::has_sibling_combinator(&rule.path));
        for index in changed {
            if *index >= n {
                continue;
            }
            let node = NodeId::new(*index);
            let root = if by_sibling {
                hierarchy[node].parent_id().unwrap_or(node)
            } else {
                node
            };
            if reached[root.index()] && !by_sibling {
                // Inside a subtree that is named already.
                continue;
            }
            let end = (root.index() + hierarchy.subtree_len(root)).min(n - 1);
            for flag in &mut reached[root.index()..=end] {
                *flag = true;
            }
        }
        reached
    }

    /// Styles the nodes `dirty` names (`dirty[node]`) again and keeps every other node's
    /// styles: [`CssPropertyCache::recascade_nodes`] under the retained sheet and the states
    /// the nodes are in, then the hit-test tags and the `:backdrop` flags, as
    /// [`Self::restyle`] ends. For a DOM whose named nodes are the ones a change reaches
    /// ([`Self::nodes_reached_by_changes`]); the proof is on `recascade_nodes`.
    ///
    /// `false`, having changed nothing, where the whole cascade has to run
    /// ([`Self::restyle`]): see `recascade_nodes`.
    pub fn restyle_changed_nodes(&mut self, dirty: &[bool]) -> bool {
        self.restyle_changed_nodes_moving(dirty, &[])
    }

    /// [`Self::restyle_changed_nodes`] for a DOM of which some nodes' own style moved IN
    /// PLACE (`moved_in_place[node]`; empty: none): such a node is not cascaded - it keeps
    /// its matched and inherited rows - and has its compact entries built again from its
    /// style ([`Self::own_style_moved_in_place`] says which nodes these are,
    /// [`CssPropertyCache::recascade_nodes`] why their rows stand).
    pub fn restyle_changed_nodes_moving(&mut self, dirty: &[bool], moved_in_place: &[bool]) -> bool {
        let states = self.node_states();
        let mut css = core::mem::take(
            &mut self
                .css_property_cache
                .downcast_mut()
                .retained_author_css,
        );
        let done = self.css_property_cache.downcast_mut().recascade_nodes(
            &mut css,
            &self.node_data.as_container(),
            &self.node_hierarchy,
            &self.non_leaf_nodes,
            &self.cascade_info.as_container(),
            &states,
            dirty,
            moved_in_place,
        );
        self.css_property_cache.downcast_mut().retained_author_css = css;
        if !done {
            return false;
        }
        // The tags read the nodes' display, overflow and state rules: made again, as after
        // every cascade.
        let new_tag_ids = self
            .css_property_cache
            .downcast_mut()
            .generate_tag_ids(&self.node_data.as_container(), &self.node_hierarchy);
        self.tag_ids_to_node_ids = new_tag_ids.into();
        self.sync_backdrop_state();
        true
    }

    /// The first cascade of a DOM that [`Self::unstyled_from_dom_inheriting`] made, KEEPING
    /// the rows of `old` - the styled DOM this one replaces - for every node that is what it
    /// was. `old_of_new[n]` is the node of `old` that node `n` of this DOM is: the pairing of
    /// the reconciliation (`crate::diff::reconcile_dom`), `None` for a node that came. The
    /// states the nodes of this DOM are in are raised already: the cascade runs under them,
    /// once. `old_sheets` and `new_sheets` name the sheets that hang on the nodes of each DOM
    /// (`crate::diff::DomFingerprints::sheets`: node index and hash, of the `Dom` each arena
    /// was flattened from): the flat arena no longer says which rules came with which node -
    /// and `Dom::with_css`, the usual "inline style", is such a sheet. The caller passes
    /// them only where each list numbers the nodes as its arena does.
    ///
    /// Answers which nodes are UNCHANGED (`unchanged[n]`): they kept their rows and their own
    /// style reads as it did, so they resolve every property as their old node did. Of the
    /// others, a node whose own style MOVED IN PLACE ([`Self::own_style_moved_in_place`]: the
    /// values of its insets, of an exact `transform` / `opacity`, and nothing else of it)
    /// kept its rows too and had its compact entries built again; the rest were cascaded
    /// ([`CssPropertyCache::recascade_nodes`] over [`CssPropertyCache::spliced`]). `None`,
    /// having styled nothing, where no row can be kept: the caller runs
    /// [`Self::cascade_at_rest`] and lets the states in afterwards, as a rebuild always did.
    ///
    /// # Which nodes keep their rows, and why that is sound
    ///
    /// Node `n` keeps the rows of `o = old_of_new[n]` when all of this holds:
    /// 1. what the cascade reads of a node's own data reads alike in `n` and `o`
    ///    (`NodeField::reads_alike` for the type, the style with its presentational hints,
    ///    the flags, the attributes with ids and classes, part-of-parent), compared on the two
    ///    arenas themselves - not on fingerprints of an earlier build, which know nothing of
    ///    what a callback wrote onto the old arena since - and the sheets that hang on `n` are
    ///    the sheets that hang on `o` (the same hash in `new_sheets` and `old_sheets`, or
    ///    none in both);
    /// 2. `n`'s parent keeps its rows and is `o`'s parent (both roots: nothing to ask). By
    ///    induction every ancestor of `n` keeps its rows and is the corresponding ancestor of
    ///    `o`: the chain a descendant or child combinator walks, the sheets in scope (a sheet
    ///    hangs on a node and is part of its style; its scope is its node's subtree, which `n`
    ///    is inside of in both trees), and what `n` inherits;
    /// 3. `n` is in the state `o` is in. With 2, every ancestor is in its old state too: a
    ///    rule that names a state left of its subject holds as it held, and a parent hands
    ///    down the values its state declares as it did;
    /// 4. when a rule of the new sheet has a sibling combinator (`+`, `~`): `n`'s previous
    ///    sibling keeps its rows and is `o`'s previous sibling (or neither has one). By
    ///    induction along the siblings, every sibling before `n` is the one it was, in the
    ///    state it was in;
    /// 5. when a rule of the new sheet has `:first-child`, `:last-child` or `:nth-child`:
    ///    `n`'s place among its siblings (`CascadeInfo`) is `o`'s. With 2 and 4 the same holds
    ///    for every node such a rule can read left of `n`;
    /// 6. `o` holds no runtime override (its rows hold the override's values; the override
    ///    itself follows the node's identity later: [`Self::migrate_user_overrides_from`]).
    ///    A node whose own style differs from `o`'s only in place keeps its rows under 2-6 and
    ///    the rest of 1 all the same (`recascade_nodes` says why its rows stand), and counts as
    ///    a node that kept its rows in 2 and 4 for its children and the siblings after it.
    ///    Of the whole DOM: the same window context, the same values inherited from a host, an
    ///    active window (`:backdrop` is raised from the rows afterwards), no generated node, no
    ///    drag state on `old` (it is written without a restyle), and what `spliced` and
    ///    `recascade_nodes` ask (a complete cascade, no custom properties, the same `*` bucket,
    ///    at most half of the nodes cascaded).
    ///
    /// Then `n` matches the rules `o` matched, in the same order: selector matching reads the
    /// subject, its ancestors and the siblings before it and before them, their states, their
    /// places and the scope ranges of the sheets (`crate::style::matches_html_element_remembering`),
    /// all equal by 1-5; rules of sheets that hang elsewhere cannot match `n` (their scope is
    /// another subtree), and the rules that can keep their relative order (the sheets of the
    /// ancestors in document order, then the user sheets). What `n` inherits, its UA defaults
    /// and its compact entries are functions of its own rows and its parent's
    /// (`recascade_nodes`' proof), equal by 2. A node that does not keep its rows has no
    /// descendant that does (2): the cascaded nodes are closed downward, as `recascade_nodes`
    /// needs them.
    // large but cohesive: one pass over one structure
    #[allow(clippy::too_many_lines)]
    pub fn cascade_reusing(
        &mut self,
        old: &Self,
        old_of_new: &[Option<NodeId>],
        old_sheets: &[(usize, u64)],
        new_sheets: &[(usize, u64)],
    ) -> Option<Vec<bool>> {
        use crate::layout_inputs::NodeField;

        /// The sheet hash of every node (`None`: no sheet hangs on it); `None` when a sheet
        /// is named for a node the arena does not have.
        fn sheet_of_each_node(sheets: &[(usize, u64)], node_count: usize) -> Option<Vec<Option<u64>>> {
            let mut table: Vec<Option<u64>> = vec![None; node_count];
            for (index, hash) in sheets {
                *table.get_mut(*index)? = Some(*hash);
            }
            Some(table)
        }

        let node_count = self.node_data.as_ref().len();
        let old_cache = old.get_css_property_cache();
        let new_sheet_of = sheet_of_each_node(new_sheets, node_count)?;
        let old_sheet_of = sheet_of_each_node(old_sheets, old.node_data.as_ref().len())?;
        {
            let cache = self.get_css_property_cache();
            if node_count == 0
                || old_of_new.len() != node_count
                || old.node_data.as_ref().len() != old_cache.node_count
                || old.styled_nodes.as_ref().len() != old_cache.node_count
                || old.cascade_info.as_ref().len() != old_cache.node_count
                || old.node_hierarchy.as_ref().len() != old_cache.node_count
                || cache.dynamic_context != old_cache.dynamic_context
                || cache.inherited_from_host != old_cache.inherited_from_host
                || cache
                    .dynamic_context
                    .as_deref()
                    .is_some_and(|context| !context.window_focused)
            {
                return None;
            }
        }
        let (by_sibling, structural) = {
            let css = &self.get_css_property_cache().retained_author_css;
            (
                css.rules()
                    .any(|rule| crate::style::has_sibling_combinator(&rule.path)),
                css.rules()
                    .any(|rule| crate::style::has_structural_pseudo(&rule.path)),
            )
        };
        let new_data = self.node_data.as_ref();
        let old_data = old.node_data.as_ref();
        let old_states = old.styled_nodes.as_ref();
        if new_data
            .iter()
            .chain(old_data.iter())
            .any(NodeData::is_generated_content)
            || old_states
                .iter()
                .any(|n| n.styled_node_state.dragging || n.styled_node_state.drag_over)
        {
            return None;
        }
        let new_hierarchy = self.node_hierarchy.as_ref();
        let old_hierarchy = old.node_hierarchy.as_ref();
        let new_states = self.styled_nodes.as_ref();
        let new_places = self.cascade_info.as_ref();
        let old_places = old.cascade_info.as_ref();

        // `kept`: the node keeps its rows. `moved`: ... and its own style moved in place.
        let mut kept = vec![false; node_count];
        let mut moved = vec![false; node_count];
        let mut any_moved = false;
        let mut cascaded = 0_usize;
        for index in 0..node_count {
            // `Some(moved in place)` for a node that keeps its rows.
            let keeps: Option<bool> = (|| {
                let o = old_of_new[index]?.index();
                let (new_node, old_node) = (new_data.get(index)?, old_data.get(o)?);
                let (new_item, old_item) = (new_hierarchy.get(index)?, old_hierarchy.get(o)?);
                // 2: the parent (before the node, in document order).
                let parent_stands = match (new_item.parent_id(), old_item.parent_id()) {
                    (None, None) => true,
                    (Some(np), Some(op)) => {
                        np.index() < index
                            && kept[np.index()]
                            && old_of_new[np.index()] == Some(op)
                    }
                    _ => false,
                };
                if !parent_stands {
                    return None;
                }
                // 4: the sibling before it.
                if by_sibling {
                    let sibling_stands = match (
                        new_item.previous_sibling_id(),
                        old_item.previous_sibling_id(),
                    ) {
                        (None, None) => true,
                        (Some(ns), Some(os)) => {
                            ns.index() < index
                                && kept[ns.index()]
                                && old_of_new[ns.index()] == Some(os)
                        }
                        _ => false,
                    };
                    if !sibling_stands {
                        return None;
                    }
                }
                // 5, 3, 6.
                if structural && new_places.get(index)? != old_places.get(o)? {
                    return None;
                }
                if new_states.get(index)?.styled_node_state
                    != old_states.get(o)?.styled_node_state
                {
                    return None;
                }
                if old_cache
                    .user_overridden_properties
                    .get(o)
                    .is_some_and(|overrides| !overrides.is_empty())
                {
                    return None;
                }
                // 1.
                if new_sheet_of.get(index)? != old_sheet_of.get(o)? {
                    return None;
                }
                if ![
                    NodeField::NodeType,
                    NodeField::Flags,
                    NodeField::Attributes,
                    NodeField::PartOfParent,
                ]
                .into_iter()
                .all(|field| field.reads_alike(old_node, new_node))
                {
                    return None;
                }
                if NodeField::Style.reads_alike(old_node, new_node) {
                    return Some(false);
                }
                Self::own_style_moved_in_place(old_node, new_node).then_some(true)
            })();
            match keeps {
                Some(moved_in_place) => {
                    kept[index] = true;
                    moved[index] = moved_in_place;
                    any_moved |= moved_in_place;
                }
                None => cascaded += 1,
            }
        }
        if cascaded * 2 > node_count {
            return None;
        }

        let dirty: Vec<bool> = kept.iter().map(|kept| !*kept).collect();
        let source: Vec<Option<NodeId>> = old_of_new
            .iter()
            .zip(kept.iter())
            .map(|(old_id, kept)| old_id.filter(|_| *kept))
            .collect();
        let mut spliced = old_cache.spliced(&source)?;
        let states = self.node_states();
        let mut css = core::mem::take(
            &mut self
                .css_property_cache
                .downcast_mut()
                .retained_author_css,
        );
        let done = spliced.recascade_nodes(
            &mut css,
            &self.node_data.as_container(),
            &self.node_hierarchy,
            &self.non_leaf_nodes,
            &self.cascade_info.as_container(),
            &states,
            &dirty,
            if any_moved { moved.as_slice() } else { &[] },
        );
        if !done {
            // Nothing was styled: the sheet goes back to wait for the whole cascade.
            self.css_property_cache.downcast_mut().retained_author_css = css;
            return None;
        }
        spliced.retained_author_css = css;
        *self.css_property_cache.downcast_mut() = spliced;
        // As a cascade ends: the hit-test tags from the compact cache, then `:backdrop`.
        let tag_ids = self
            .css_property_cache
            .downcast_mut()
            .generate_tag_ids(&self.node_data.as_container(), &self.node_hierarchy);
        self.tag_ids_to_node_ids = tag_ids.into();
        self.sync_backdrop_state();
        // Unchanged: the rows AND the own style of the old node.
        for (unchanged, moved) in kept.iter_mut().zip(&moved) {
            *unchanged = *unchanged && !*moved;
        }
        Some(kept)
    }

    /// Whether the own styles of `old` and `new` differ only IN PLACE, for the cascade: the
    /// values of their insets and / or of an exact `transform` / `opacity`
    /// (`crate::diff::inline_style_moved_in_place`: the same declarations under the same
    /// conditions otherwise), in styles whose rows no other table of the cascade copies -
    /// no presentational hint (a rule below the inline priority: the cascade files its
    /// values with the matched rules) and no CSS-wide keyword (`left: inherit` stands for a
    /// value the inheritance pass looks up). Of such a node only the compact entries hold
    /// the moved values: the cascade keeps every other row of it
    /// ([`CssPropertyCache::recascade_nodes`], `moved_in_place`).
    #[must_use]
    pub fn own_style_moved_in_place(old: &NodeData, new: &NodeData) -> bool {
        let plain = |node: &NodeData| {
            node.style.rules.as_ref().iter().all(|rule| {
                rule.priority >= azul_css::css::rule_priority::INLINE
                    && rule.declarations.as_ref().iter().all(|declaration| {
                        match declaration {
                            azul_css::css::CssDeclaration::Static(property) => {
                                property.css_wide_keyword().is_none()
                            }
                            _ => true,
                        }
                    })
            })
        };
        crate::diff::inline_style_moved_in_place(old, new) && plain(old) && plain(new)
    }

    pub fn restyle_retained(&mut self) {
        let css = self
            .css_property_cache
            .downcast_mut()
            .retained_author_css
            .clone();
        // An empty sheet has nothing to re-match - unless the nodes' own
        // styles define or read custom properties, which only the cascade's
        // variable pass resolves (an inserted node's `var()` included).
        if css.is_empty()
            && !crate::custom_property_cascade::needs_variable_pass(
                &css,
                self.node_data.as_container().internal,
            )
        {
            return;
        }
        self.restyle(css);
    }

    pub fn restyle(&mut self, mut css: Css) {
        // NOTE: tag ids made right after the cascade would be generated from
        // the STALE `compact_cache` (display/overflow reads): the cascade alone
        // runs here (`restyle_cascade`) and the ids are generated below, once,
        // AFTER the compact cache and inheritance have been recomputed.
        // The states the nodes are in now: a rule that names a state left of
        // its subject (`.btn:hover .ink`) holds by them.
        let states: Vec<StyledNodeState> = self
            .styled_nodes
            .as_container()
            .internal
            .iter()
            .map(|n| n.styled_node_state)
            .collect();
        self.css_property_cache.downcast_mut().restyle_cascade(
            &mut css,
            &self.node_data.as_container(),
            &self.node_hierarchy,
            &self.non_leaf_nodes,
            &self.cascade_info.as_container(),
            &states,
        );

        // Keep the stylesheet for later structural restyles (inserted nodes).
        self.css_property_cache.downcast_mut().retained_author_css = css;

        self.recascade_ua_inheritance_and_compact();
        // `content` and the counters may have moved with the cascade.
        self.refill_generated_text();
        // The new sheet may add or drop `:backdrop` rules.
        self.sync_backdrop_state();
    }

    /// Re-seed what this DOM's root inherits from the node that hosts it
    /// ([`CssPropertyCache::inherited_from_host`]) and re-run the cascade it
    /// feeds - the HOST's values moved: its DOM was restyled (a `color` of
    /// its own or of an ancestor changed), the window switched light / dark
    /// and the host's UA colour with it. A `VirtualView`'s DOM is kept
    /// across relayouts of an unchanged host, so nothing else would ever
    /// tell it.
    ///
    /// The whole cascade, not just its tail: the root's `cascaded_props`
    /// carry the old values, and only the author cascade's inheritance walk
    /// rebuilds them. Returns `false`, re-running nothing, when `values` is
    /// what the DOM already inherits - the common relayout.
    pub fn set_inherited_from_host(
        &mut self,
        values: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> bool {
        if self.get_css_property_cache().inherited_from_host == values {
            return false;
        }
        cascade_trace(|| "inherited-from-host values changed: RESTYLED".to_string());
        self.css_property_cache.downcast_mut().inherited_from_host = values;
        let css = self
            .get_css_property_cache()
            .retained_author_css
            .clone();
        self.restyle(css);
        true
    }

    /// Feed `:backdrop` (GTK: the window is not the active one) into the
    /// per-node state every getter reads.
    ///
    /// It is a WINDOW state, so no event raises it on a node the way a
    /// pointer raises `:hover`: the window's activation reaches the DOM as the
    /// cascade context (`DynamicSelectorContext::window_focused`, which
    /// `LayoutWindow::apply_window_activation` offers on every activation
    /// change). The flag goes up, while the window is inactive, only on the
    /// nodes that declare or inherit a `:backdrop` value - a raised flag takes
    /// a node off the resting-state fast paths (`StyledNodeState::is_normal`),
    /// which every other node keeps.
    pub fn sync_backdrop_state(&mut self) {
        use azul_css::dynamic_selector::{DynamicSelector, PseudoStateType};

        let flags: Vec<bool> = {
            let cache = self.get_css_property_cache();
            let inactive = cache
                .dynamic_context
                .as_deref()
                .is_some_and(|ctx| !ctx.window_focused);
            let node_data = self.node_data.as_container();
            (0..self.node_count())
                .map(|i| {
                    inactive
                        && (cache
                            .css_props
                            .get_slice(i)
                            .iter()
                            .any(|p| p.state == PseudoStateType::Backdrop)
                            || cache
                                .cascaded_props
                                .get_slice(i)
                                .iter()
                                .any(|p| p.state == PseudoStateType::Backdrop)
                            || node_data.internal.get(i).is_some_and(|nd| {
                                nd.style.iter_inline_properties().any(|(_, conds)| {
                                    conds.as_slice().iter().any(|c| {
                                        matches!(
                                            c,
                                            DynamicSelector::PseudoState(
                                                PseudoStateType::Backdrop
                                            )
                                        )
                                    })
                                })
                            }))
                })
                .collect()
        };
        for (i, backdrop) in flags.into_iter().enumerate() {
            if let Some(styled) = self.styled_nodes.as_container_mut().get_mut(NodeId::new(i)) {
                styled.styled_node_state.backdrop = backdrop;
            }
        }
    }

    /// The context-dependent tail of [`Self::restyle`], on its own: UA
    /// defaults → inheritance → compact cache → resolved font sizes →
    /// hit-test tags. Everything after the author cascade, which is the part
    /// that does NOT depend on the window context unless the stylesheet has
    /// conditional rules (`set_dynamic_selector_context` re-runs the author
    /// cascade separately for those).
    ///
    /// This is what a theme flip runs. Before it existed, a flip rebuilt the
    /// compact cache only, so `cascaded_props` and `computed_values` — the
    /// slow path's and the display list's sources — kept the answers of the
    /// context the DOM was CREATED under, forever: root cause R2 of the
    /// theme-chain analysis (2026-09-12), the black-label-on-dark family.
    pub fn recascade_ua_inheritance_and_compact(&mut self) {
        cascade_trace(|| "UA + inheritance + compact RECASCADED".to_string());

        // Apply UA CSS properties before computing inheritance (strips and
        // re-answers its own previous entries, see `apply_ua_css`).
        self.css_property_cache.downcast_mut().apply_ua_css_in_tree(
            self.node_data.as_container().internal,
            self.node_hierarchy.as_container().internal,
        );

        // Compute inherited values after restyle and apply_ua_css (resolves em, %, etc.)
        let states = self.node_states();
        self.css_property_cache
            .downcast_mut()
            .compute_inherited_values(
                self.node_hierarchy.as_container().internal,
                self.node_data.as_container().internal,
                &states,
            );

        // The old compact_cache was built from the pre-restyle CSS. If we do not
        // rebuild it, layout-hot properties (display/overflow/background/clip,
        // resolved font sizes) keep their stale values and the restyle silently
        // no-ops for them. Drop it, rebuild via the _with_inheritance path (which
        // repopulates hot_flags), and invalidate the cached resolved font sizes.
        let prev_font_hashes: Vec<u64> = self
            .css_property_cache
            .downcast_mut()
            .compact_cache
            .as_ref()
            .map(|c| c.prev_font_hashes.clone())
            .unwrap_or_default();
        self.css_property_cache.downcast_mut().compact_cache = None;
        let compact = self
            .css_property_cache
            .downcast_mut()
            .build_compact_cache_with_inheritance(
                self.node_data.as_container().internal,
                self.node_hierarchy.as_container().internal,
                &states,
                &prev_font_hashes,
            );
        self.css_property_cache.downcast_mut().compact_cache = Some(compact);
        self.css_property_cache
            .downcast_mut()
            .invalidate_resolved_font_sizes();

        // Regenerate tag_ids from the freshly rebuilt compact cache so the
        // hit-test map reflects the post-restyle display/overflow values.
        let new_tag_ids = self
            .css_property_cache
            .downcast_mut()
            .generate_tag_ids(&self.node_data.as_container(), &self.node_hierarchy);
        self.tag_ids_to_node_ids = new_tag_ids.into();
    }

    /// Returns the total number of nodes in this StyledDom.
    ///
    /// # Returns
    ///
    /// Computed `usize` result (for example `0` or `1`).
    #[inline]
    #[must_use]
    pub const fn node_count(&self) -> usize {
        self.node_data.len()
    }

    /// Returns an immutable reference to the CSS property cache.
    #[inline]
    #[must_use]
    pub fn get_css_property_cache(&self) -> &CssPropertyCache {
        &self.css_property_cache.ptr
    }

    /// Returns a mutable reference to the CSS property cache.
    #[inline]
    pub fn get_css_property_cache_mut(&mut self) -> &mut CssPropertyCache {
        &mut self.css_property_cache.ptr
    }

    /// Returns the current state (hover, active, focus) of a styled node.
    #[inline]
    #[must_use]
    pub fn get_styled_node_state(&self, node_id: &NodeId) -> StyledNodeState {
        self.styled_nodes.as_container()[*node_id].styled_node_state
    }

    /// Updates hover state for nodes and returns changed CSS properties.
    #[must_use]
    pub fn restyle_nodes_hover(&mut self, nodes: &[NodeId], new_hover_state: bool) -> RestyleNodes {
        self.restyle_nodes_state(
            nodes,
            new_hover_state,
            |state, val| state.hover = val,
            azul_css::dynamic_selector::PseudoStateType::Hover,
        )
    }

    /// Updates active state for nodes and returns changed CSS properties.
    #[must_use]
    pub fn restyle_nodes_active(
        &mut self,
        nodes: &[NodeId],
        new_active_state: bool,
    ) -> RestyleNodes {
        self.restyle_nodes_state(
            nodes,
            new_active_state,
            |state, val| state.active = val,
            azul_css::dynamic_selector::PseudoStateType::Active,
        )
    }

    /// Updates focus state for nodes and returns changed CSS properties.
    #[must_use]
    pub fn restyle_nodes_focus(&mut self, nodes: &[NodeId], new_focus_state: bool) -> RestyleNodes {
        self.restyle_nodes_state(
            nodes,
            new_focus_state,
            |state, val| state.focused = val,
            azul_css::dynamic_selector::PseudoStateType::Focus,
        )
    }

    /// `:focus-within` on/off for `nodes`.
    #[must_use]
    pub fn restyle_nodes_focus_within(&mut self, nodes: &[NodeId], on: bool) -> RestyleNodes {
        self.restyle_nodes_state(
            nodes,
            on,
            |state, val| state.focus_within = val,
            azul_css::dynamic_selector::PseudoStateType::FocusWithin,
        )
    }

    /// `node` and its ancestors up to the root, `node` first; empty for an
    /// id outside this DOM.
    fn self_and_ancestors(&self, node: NodeId) -> Vec<NodeId> {
        let hierarchy = self.node_hierarchy.as_container();
        let mut chain = Vec::new();
        let mut next = (node.index() < hierarchy.len()).then_some(node);
        while let Some(n) = next {
            chain.push(n);
            next = hierarchy[n].parent_id();
        }
        chain
    }

    /// Raises `:focus-within` on `focused`, its ancestors and their parts,
    /// flag by flag and without a restyle: for a DOM built at rest that the
    /// window hands its runtime states before the layout (the focus, the
    /// hovered nodes). [`Self::restyle_for_raised_states`] then lets the
    /// rules that read those states see them.
    pub fn raise_focus_within(&mut self, focused: NodeId) {
        let chain = self.self_and_ancestors(focused);
        let chain = self.with_parts(chain);
        let mut nodes = self.styled_nodes.as_container_mut();
        for node in chain {
            if let Some(styled) = nodes.get_mut(node) {
                styled.styled_node_state.focus_within = true;
            }
        }
    }

    /// Re-runs the cascade when one of its rules names, left of its subject,
    /// a state some node is in now (`.btn:hover .ink`, `.frame:focus-within
    /// .ring`). Such a rule holds by the states the cascade saw; a DOM built
    /// at rest and given its states flag by flag afterwards has not seen them.
    /// A DOM without such rules, or with none of their states raised, costs a
    /// pass over its states. Returns whether the cascade ran.
    pub fn restyle_for_raised_states(&mut self) -> bool {
        use azul_css::dynamic_selector::PseudoStateType as P;
        let mask = self.get_css_property_cache().left_state_mask;
        if mask == 0 {
            return false;
        }
        let states = [
            P::Hover,
            P::Active,
            P::Focus,
            P::FocusVisible,
            P::FocusWithin,
            P::SeatFocus,
            P::Dragging,
            P::DragOver,
        ];
        let raised = self
            .styled_nodes
            .as_container()
            .internal
            .iter()
            .fold(0_u32, |bits, node| {
                states
                    .iter()
                    .filter(|ty| state_is_raised(&node.styled_node_state, **ty))
                    .fold(bits, |bits, ty| bits | crate::style::state_bit(*ty))
            });
        if mask & raised == 0 {
            return false;
        }
        let css = self.get_css_property_cache().retained_author_css.clone();
        self.restyle(css);
        true
    }

    /// Whether a node hands its children a value because of a state it is in
    /// ([`CssPropertyCache::state_inherited_values`]: `.row:hover { color: .. }` on a hovered
    /// row). The inheritance passes apply such a value for the states they are run under; a
    /// DOM cascaded at rest and given its states flag by flag afterwards has children that
    /// still hold the resting value, and owes [`Self::recompute_inheritance_for_states`]
    /// when this says yes. A DOM with every node at rest costs a pass over its states.
    #[must_use]
    pub fn a_raised_state_hands_values_down(&self) -> bool {
        let cache = self.get_css_property_cache();
        let node_data = self.node_data.as_container();
        self.styled_nodes
            .as_container()
            .internal
            .iter()
            .enumerate()
            .any(|(index, styled)| {
                !styled.styled_node_state.is_normal()
                    && node_data.internal.get(index).is_some_and(|node| {
                        !cache
                            .state_inherited_values(node, index, &styled.styled_node_state)
                            .is_empty()
                    })
            })
    }

    /// What a DOM cascaded AT REST owes the states its nodes were given afterwards, flag by
    /// flag: the whole cascade where a rule names a raised state left of its subject
    /// ([`Self::restyle_for_raised_states`]), else the inheritance passes where a node in a
    /// state hands its children a value ([`Self::a_raised_state_hands_values_down`]). The
    /// tail of every rebuild that styles its DOM at rest: the shell's, after the
    /// reconciliation, and the one of a rebuild that reconciled first and could keep no row
    /// (`cascade_at_rest`, then this).
    pub fn let_raised_states_in(&mut self) {
        if self.restyle_for_raised_states() {
            return;
        }
        // The nodes that hand their children a value for the state they are in: their
        // subtrees are styled again under it, and nothing else of the DOM is touched
        // (`recascade_subtrees` says why the inheritance pass alone would not do).
        let roots = self.nodes_whose_state_hands_values_down();
        if !roots.is_empty() {
            self.recascade_subtrees(&roots);
        }
    }

    /// The nodes of [`Self::a_raised_state_hands_values_down`]: each node that is in a state
    /// and hands its children a value because of it, in document order.
    #[must_use]
    pub fn nodes_whose_state_hands_values_down(&self) -> Vec<NodeId> {
        let cache = self.get_css_property_cache();
        let node_data = self.node_data.as_container();
        self.styled_nodes
            .as_container()
            .internal
            .iter()
            .enumerate()
            .filter(|(index, styled)| {
                !styled.styled_node_state.is_normal()
                    && node_data.internal.get(*index).is_some_and(|node| {
                        !cache
                            .state_inherited_values(node, *index, &styled.styled_node_state)
                            .is_empty()
                    })
            })
            .map(|(index, _)| NodeId::new(index))
            .collect()
    }

    /// Which nodes drop and which take `:focus-within` when the focus moves
    /// from `lost` to `gained`: the two ancestor chains without the part
    /// they share, which holds the focus before and after.
    fn focus_within_change(
        &self,
        lost: Option<NodeId>,
        gained: Option<NodeId>,
    ) -> (Vec<NodeId>, Vec<NodeId>) {
        let old_chain = lost.map(|n| self.self_and_ancestors(n)).unwrap_or_default();
        let new_chain = gained
            .map(|n| self.self_and_ancestors(n))
            .unwrap_or_default();
        let dropped = old_chain
            .iter()
            .copied()
            .filter(|n| !new_chain.contains(n))
            .collect();
        let taken = new_chain
            .iter()
            .copied()
            .filter(|n| !old_chain.contains(n))
            .collect();
        (dropped, taken)
    }

    /// `:focus-visible` on/off for `nodes`.
    #[must_use]
    pub fn restyle_nodes_focus_visible(&mut self, nodes: &[NodeId], visible: bool) -> RestyleNodes {
        self.restyle_nodes_state(
            nodes,
            visible,
            |state, val| state.focus_visible = val,
            azul_css::dynamic_selector::PseudoStateType::FocusVisible,
        )
    }

    /// Whether `node`'s focus is SEEN changed (`:focus-visible`): a focus
    /// that came from the keyboard rings, one from a click does not. Called
    /// after the focus restyle with the focus manager's answer; the result
    /// is classified like [`Self::restyle_on_state_change`]'s, to be merged
    /// into it.
    #[must_use]
    pub fn restyle_on_focus_visibility(&mut self, node: NodeId, visible: bool) -> RestyleResult {
        let mut result = RestyleResult {
            gpu_only_changes: true,
            ..RestyleResult::default()
        };
        for (node_id, props) in self.restyle_nodes_focus_visible(&[node], visible) {
            for change in &props {
                let prop_type = change.current_prop.get_type();
                let scope = prop_type.relayout_scope(true);
                if scope > result.max_relayout_scope {
                    result.max_relayout_scope = scope;
                }
                if scope != RelayoutScope::None {
                    result.needs_layout = true;
                    result.gpu_only_changes = false;
                }
                if !prop_type.is_gpu_only_property() {
                    result.gpu_only_changes = false;
                }
                result.needs_display_list = true;
            }
            result
                .changed_nodes
                .entry(node_id)
                .or_default()
                .extend(props);
        }
        result
    }

    /// `:seat-focus` on/off for `nodes` (9b-ii-a-i-d-iii-a).
    pub fn restyle_nodes_seat_focus(&mut self, nodes: &[NodeId], on: bool) -> RestyleNodes {
        self.restyle_nodes_state(
            nodes,
            on,
            |state, val| state.seat_focused = val,
            azul_css::dynamic_selector::PseudoStateType::SeatFocus,
        )
    }

    /// A non-primary seat's focus moved: `lost` drops `:seat-focus`, `gained`
    /// takes it. Same result classification as `restyle_on_state_change`.
    pub fn restyle_on_seat_focus_change(
        &mut self,
        lost: Option<NodeId>,
        gained: Option<NodeId>,
    ) -> RestyleResult {
        let mut result = RestyleResult {
            gpu_only_changes: true,
            ..RestyleResult::default()
        };
        let mut process = |changes: RestyleNodes, result: &mut RestyleResult| {
            for (node_id, props) in changes {
                for change in &props {
                    let prop_type = change.current_prop.get_type();
                    let scope = prop_type.relayout_scope(true);
                    if scope > result.max_relayout_scope {
                        result.max_relayout_scope = scope;
                    }
                    if scope != RelayoutScope::None {
                        result.needs_layout = true;
                        result.gpu_only_changes = false;
                    }
                    if !prop_type.is_gpu_only_property() {
                        result.gpu_only_changes = false;
                    }
                    result.needs_display_list = true;
                }
                result
                    .changed_nodes
                    .entry(node_id)
                    .or_default()
                    .extend(props);
            }
        };
        if let Some(old) = lost {
            let changes = self.restyle_nodes_seat_focus(&[old], false);
            process(changes, &mut result);
        }
        if let Some(new) = gained {
            let changes = self.restyle_nodes_seat_focus(&[new], true);
            process(changes, &mut result);
        }
        result
    }

    /// `nodes` and every node drawn as part of one of them
    /// (`NodeData::is_part_of_parent`), the parts of parts included: the
    /// nodes a state change of `nodes` reaches. Ids must be in range.
    #[must_use]
    pub fn with_parts(&self, nodes: Vec<NodeId>) -> Vec<NodeId> {
        let hierarchy = self.node_hierarchy.as_container();
        let node_data = self.node_data.as_container();
        let mut out = nodes;
        let mut next = 0;
        while next < out.len() {
            let host = out[next];
            next += 1;
            let mut child = hierarchy[host].first_child_id(host);
            while let Some(c) = child {
                if node_data[c].is_part_of_parent() && !out.contains(&c) {
                    out.push(c);
                }
                child = hierarchy[c].next_sibling_id();
            }
        }
        out
    }

    /// Generic restyle method parameterized by the state field and pseudo-state type.
    #[allow(clippy::too_many_lines)] // one pass per state change: collect, restyle, diff, report
    fn restyle_nodes_state(
        &mut self,
        nodes: &[NodeId],
        new_state_value: bool,
        set_state: impl Fn(&mut StyledNodeState, bool),
        pseudo_state_type: azul_css::dynamic_selector::PseudoStateType,
    ) -> RestyleNodes {
        // Drop any stale NodeIds that no longer index into this DOM (e.g. left
        // over from a previous, larger tree). Indexing styled_nodes / node_data
        // with an out-of-range id would panic. Filtering here keeps the
        // downstream zip with `old_node_states` aligned.
        let node_count = self.node_count();
        let nodes: Vec<NodeId> = nodes
            .iter()
            .copied()
            .filter(|nid| nid.index() < node_count)
            .collect();
        // A node's parts change state with it, as `::before` / `::after` do.
        let mut nodes = self.with_parts(nodes);
        if !new_state_value {
            // A part the pointer leaves for its host keeps the host's state:
            // it drops the state only with its host. Parts of parts follow,
            // so this repeats until nothing more is held.
            let hierarchy = self.node_hierarchy.as_container();
            let node_data = self.node_data.as_container();
            let styled_nodes = self.styled_nodes.as_container();
            loop {
                let held = nodes.iter().position(|n| {
                    node_data[*n].is_part_of_parent()
                        && hierarchy[*n].parent_id().is_some_and(|host| {
                            !nodes.contains(&host)
                                && state_is_raised(
                                    &styled_nodes[host].styled_node_state,
                                    pseudo_state_type,
                                )
                        })
                });
                match held {
                    Some(i) => {
                        nodes.remove(i);
                    }
                    None => break,
                }
            }
        }

        // save the old node state
        let old_node_states = nodes
            .iter()
            .map(|nid| self.styled_nodes.as_container()[*nid].styled_node_state)
            .collect::<Vec<_>>();

        for nid in &nodes {
            set_state(
                &mut self.styled_nodes.as_container_mut()[*nid].styled_node_state,
                new_state_value,
            );
        }

        let css_property_cache = self.get_css_property_cache();
        let styled_nodes = self.styled_nodes.as_container();
        let node_data = self.node_data.as_container();

        // scan all properties that could have changed because of addition / removal
        let v = nodes
            .iter()
            .zip(old_node_states.iter())
            .filter_map(|(node_id, old_node_state)| {
                let mut keys_normal: Vec<_> = CssPropertyCache::prop_types_for_state(
                    css_property_cache.css_props.get_slice(node_id.index()),
                    pseudo_state_type,
                ).collect();
                let mut keys_inherited: Vec<_> = CssPropertyCache::prop_types_for_state(
                    css_property_cache.cascaded_props.get_slice(node_id.index()),
                    pseudo_state_type,
                ).collect();
                let keys_inline: Vec<CssPropertyType> = {
                    use azul_css::dynamic_selector::DynamicSelector;
                    css_property_cache
                        .inline_properties(&node_data[*node_id], node_id.index())
                        .filter_map(|(prop, conds)| {
                            let matches = conds.as_slice().iter().any(|c| {
                                matches!(c, DynamicSelector::PseudoState(pst) if *pst == pseudo_state_type)
                            });
                            if matches {
                                Some(prop.get_type())
                            } else {
                                None
                            }
                        })
                        .collect()
                };
                let mut keys_inline_ref: Vec<_> = keys_inline.iter().collect();

                keys_normal.append(&mut keys_inherited);
                keys_normal.append(&mut keys_inline_ref);

                let node_properties_that_could_have_changed = keys_normal;

                if node_properties_that_could_have_changed.is_empty() {
                    return None;
                }

                let new_node_state = &styled_nodes[*node_id].styled_node_state;
                let node_data = &node_data[*node_id];

                let changes = node_properties_that_could_have_changed
                    .into_iter()
                    .filter_map(|prop| {
                        // calculate both the old and the new state
                        let old = css_property_cache.get_property_slow(
                            node_data,
                            node_id,
                            old_node_state,
                            prop,
                        );
                        let new = css_property_cache.get_property_slow(
                            node_data,
                            node_id,
                            new_node_state,
                            prop,
                        );
                        if old == new {
                            None
                        } else {
                            Some(ChangedCssProperty {
                                previous_state: *old_node_state,
                                previous_prop: old.map_or_else(|| CssProperty::auto(*prop), Clone::clone),
                                current_state: *new_node_state,
                                current_prop: new.map_or_else(|| CssProperty::auto(*prop), Clone::clone),
                            })
                        }
                    })
                    .collect::<Vec<_>>();

                if changes.is_empty() {
                    None
                } else {
                    Some((*node_id, changes))
                }
            })
            .collect::<Vec<_>>();

        let mut changes: RestyleNodes = v.into_iter().collect();
        self.restyle_left_state_rules(&nodes, &old_node_states, pseudo_state_type, &mut changes);
        // A generated node whose `content` follows the state (`.go:hover::after`)
        // shows another text now.
        let content_moved = {
            let node_data = self.node_data.as_container();
            changes.iter().any(|(node, props)| {
                node_data[*node].is_generated_content()
                    && props
                        .iter()
                        .any(|c| c.current_prop.get_type() == CssPropertyType::Content)
            })
        };
        if content_moved {
            self.refill_generated_text();
        }
        changes
    }

    /// What a state change of `changed` restyles through the rules that name
    /// the state LEFT of their subject (`.btn:hover .ink` for a hovered
    /// `.btn`, `.anchor:hover + .tip`), merged into `out`.
    ///
    /// Such a rule holds by the state its anchor was in when the cascade ran,
    /// so the cascade runs again, whole: the rule can set any property on any
    /// node it selects, and inheritance hands it further down. That happens
    /// only when the stylesheet names this state left of a subject and one of
    /// the changed nodes can anchor such a compound; any other state change
    /// costs a bit test. The nodes in reach (below an anchor, below its
    /// parent with a sibling combinator) compare what they resolved before
    /// and after, for the properties the anchored rules declare.
    #[allow(clippy::too_many_lines)] // one pass: find anchors, snapshot, re-cascade, compare
    fn restyle_left_state_rules(
        &mut self,
        changed: &[NodeId],
        old_states: &[StyledNodeState],
        state: azul_css::dynamic_selector::PseudoStateType,
        out: &mut RestyleNodes,
    ) {
        let bit = crate::style::state_bit(state);
        if changed.is_empty() || self.get_css_property_cache().left_state_mask & bit == 0 {
            return;
        }

        // The rules a changed node can anchor, and what they declare. A
        // custom property defined there can feed any property.
        let mut anchors: Vec<NodeId> = Vec::new();
        let mut prop_types: Vec<CssPropertyType> = Vec::new();
        let mut every_type = false;
        let mut siblings = false;
        {
            let cache = self.get_css_property_cache();
            let node_data = self.node_data.as_container();
            let cascade_info = self.cascade_info.as_container();
            for rule in cache.retained_author_css.rules.as_ref() {
                if crate::style::left_state_bits(&rule.path) & bit == 0 {
                    continue;
                }
                let mut anchored = false;
                for n in changed {
                    if crate::style::can_anchor(
                        &rule.path,
                        state,
                        *n,
                        cascade_info[*n],
                        &node_data[*n],
                    ) {
                        anchored = true;
                        if !anchors.contains(n) {
                            anchors.push(*n);
                        }
                    }
                }
                if !anchored {
                    continue;
                }
                siblings |= crate::style::has_sibling_combinator(&rule.path);
                for declaration in rule.declarations.as_ref() {
                    match declaration.get_type() {
                        Some(ty) if !prop_types.contains(&ty) => prop_types.push(ty),
                        Some(_) => {}
                        None => every_type = true,
                    }
                }
            }
        }
        if anchors.is_empty() {
            return;
        }
        if every_type {
            prop_types = CssPropertyType::ALL.to_vec();
        }

        let reach: Vec<NodeId> = {
            let hierarchy = self.node_hierarchy.as_container();
            let mut roots: Vec<NodeId> = anchors
                .iter()
                .map(|a| {
                    if siblings {
                        hierarchy[*a].parent_id().unwrap_or(*a)
                    } else {
                        *a
                    }
                })
                .collect();
            roots.sort();
            roots.dedup();
            let mut reach = Vec::new();
            for root in roots {
                let last = (root.index() + hierarchy.subtree_len(root)).min(hierarchy.len() - 1);
                reach.extend((root.index() + 1..=last).map(NodeId::new));
            }
            reach.sort();
            reach.dedup();
            reach
        };
        // A changed node in reach resolved under the state it just left.
        let state_before = |node: NodeId, now: StyledNodeState| {
            changed
                .iter()
                .position(|c| *c == node)
                .and_then(|i| old_states.get(i).copied())
                .unwrap_or(now)
        };

        let before: Vec<Option<CssProperty>> = {
            let cache = self.get_css_property_cache();
            let node_data = self.node_data.as_container();
            let styled = self.styled_nodes.as_container();
            let mut before = Vec::with_capacity(reach.len() * prop_types.len());
            for node in &reach {
                let then = state_before(*node, styled[*node].styled_node_state);
                for ty in &prop_types {
                    before.push(
                        cache
                            .get_property_slow(&node_data[*node], node, &then, ty)
                            .cloned(),
                    );
                }
            }
            before
        };

        let css = self.get_css_property_cache().retained_author_css.clone();
        self.restyle(css);

        let cache = self.get_css_property_cache();
        let node_data = self.node_data.as_container();
        let styled = self.styled_nodes.as_container();
        let mut before = before.into_iter();
        for node in &reach {
            let now = styled[*node].styled_node_state;
            let then = state_before(*node, now);
            for ty in &prop_types {
                let old = before.next().flatten();
                let new = cache.get_property_slow(&node_data[*node], node, &now, ty);
                // The node's own state change may have reported this
                // property already, against the same starting value: the
                // comparison here covers both changes, so it replaces it.
                let entry = out.entry(*node).or_default();
                entry.retain(|c| c.current_prop.get_type() != *ty);
                if old.as_ref() != new {
                    entry.push(ChangedCssProperty {
                        previous_state: then,
                        previous_prop: old.unwrap_or_else(|| CssProperty::auto(*ty)),
                        current_state: now,
                        current_prop: new.map_or_else(|| CssProperty::auto(*ty), Clone::clone),
                    });
                }
                if entry.is_empty() {
                    out.remove(node);
                }
            }
        }
    }

    /// Unified entry point for all CSS restyle operations.
    ///
    /// This function synchronizes the `StyledNodeState` with runtime state
    /// and computes which CSS properties have changed. It determines whether
    /// layout, display list, or GPU-only updates are needed.
    ///
    /// # Arguments
    /// * `focus_changes` - Nodes gaining/losing focus
    /// * `hover_changes` - Nodes gaining/losing hover
    /// * `active_changes` - Nodes gaining/losing active (mouse down)
    ///
    /// # Returns
    /// * `RestyleResult` containing changed nodes and what needs updating
    #[must_use]
    pub fn restyle_on_state_change(
        &mut self,
        focus_changes: Option<FocusChange>,
        hover_changes: Option<HoverChange>,
        active_changes: Option<ActiveChange>,
    ) -> RestyleResult {
        let within = focus_changes.map(|f| (f.lost_focus, f.gained_focus));
        self.restyle_states(focus_changes, within, hover_changes, active_changes)
    }

    /// [`Self::restyle_on_state_change`] with `:focus-within` following
    /// `within` (`(lost, gained)`), which for a focus inside a hosted
    /// `VirtualView` is the view's host rather than a node of this DOM.
    fn restyle_states(
        &mut self,
        focus_changes: Option<FocusChange>,
        within: Option<(Option<NodeId>, Option<NodeId>)>,
        hover_changes: Option<HoverChange>,
        active_changes: Option<ActiveChange>,
    ) -> RestyleResult {
        // Start with GPU-only assumption; refined below as changes are analyzed.
        let mut result = RestyleResult {
            gpu_only_changes: true,
            ..RestyleResult::default()
        };

        // Helper closure to merge changes and analyze property categories
        let mut process_changes = |changes: RestyleNodes| {
            for (node_id, props) in changes {
                for change in &props {
                    let prop_type = change.current_prop.get_type();

                    // Use the granular RelayoutScope instead of the binary
                    // can_trigger_relayout(). We pass node_is_ifc_member = true
                    // conservatively: this means font/text property changes will
                    // produce IfcOnly (rather than None). Phase 2c can refine
                    // this by checking whether the node actually participates
                    // in an IFC.
                    let scope = prop_type.relayout_scope(/* node_is_ifc_member */ true);

                    // Track the highest scope seen
                    if scope > result.max_relayout_scope {
                        result.max_relayout_scope = scope;
                    }

                    // Any scope above None triggers layout
                    if scope != RelayoutScope::None {
                        result.needs_layout = true;
                        result.gpu_only_changes = false;
                    }

                    // Check if this is a GPU-only property
                    if !prop_type.is_gpu_only_property() {
                        result.gpu_only_changes = false;
                    }

                    // Any visual change needs display list update (unless GPU-only)
                    result.needs_display_list = true;
                }

                result
                    .changed_nodes
                    .entry(node_id)
                    .or_default()
                    .extend(props);
            }
        };

        // 1. Process focus changes
        if let Some(focus) = focus_changes {
            if let Some(old) = focus.lost_focus {
                // A node that loses focus loses its seen focus with it.
                let changes = self.restyle_nodes_focus_visible(&[old], false);
                process_changes(changes);
                let changes = self.restyle_nodes_focus(&[old], false);
                process_changes(changes);
            }
            if let Some(new) = focus.gained_focus {
                let changes = self.restyle_nodes_focus(&[new], true);
                process_changes(changes);
            }
        }
        // `:focus-within` follows the focus up the tree: the chain the focus
        // left drops it, the chain it entered takes it, and the ancestors
        // both share keep it without a restyle.
        if let Some((lost, gained)) = within {
            let (dropped, taken) = self.focus_within_change(lost, gained);
            if !dropped.is_empty() {
                let changes = self.restyle_nodes_focus_within(&dropped, false);
                process_changes(changes);
            }
            if !taken.is_empty() {
                let changes = self.restyle_nodes_focus_within(&taken, true);
                process_changes(changes);
            }
        }

        // 2. Process hover changes
        if let Some(hover) = hover_changes {
            if !hover.left_nodes.is_empty() {
                let changes = self.restyle_nodes_hover(&hover.left_nodes, false);
                process_changes(changes);
            }
            if !hover.entered_nodes.is_empty() {
                let changes = self.restyle_nodes_hover(&hover.entered_nodes, true);
                process_changes(changes);
            }
        }

        // 3. Process active changes
        if let Some(active) = active_changes {
            if !active.deactivated.is_empty() {
                let changes = self.restyle_nodes_active(&active.deactivated, false);
                process_changes(changes);
            }
            if !active.activated.is_empty() {
                let changes = self.restyle_nodes_active(&active.activated, true);
                process_changes(changes);
            }
        }

        // If no changes, reset display_list flag
        if result.changed_nodes.is_empty() {
            result.needs_display_list = false;
            result.gpu_only_changes = false;
        }

        // If layout is needed, display list is also needed
        if result.needs_layout {
            result.needs_display_list = true;
            result.gpu_only_changes = false;
        }

        // A state that moves an INHERITED value moves it for every descendant
        // that does not declare its own: the subtree of each such node is
        // styled again under the states the nodes are in now (the node that
        // took the state and the node that dropped it alike).
        let handed_down: Vec<NodeId> = result
            .changed_nodes
            .iter()
            .filter(|(_, changes)| {
                changes
                    .iter()
                    .any(|c| c.current_prop.get_type().is_inheritable())
            })
            .map(|(node, _)| *node)
            .collect();
        if !handed_down.is_empty() {
            self.recascade_subtrees(&handed_down);
        }

        result
    }

    /// A focus change of this DOM where `:focus-within` follows other nodes
    /// than `:focus`: `within` is `(lost, gained)` for `:focus-within` - the
    /// host of a `VirtualView` whose content held or holds the focus, in the
    /// DOM that hosts the view (`LayoutWindow::focus_change_per_dom`).
    #[must_use]
    pub fn restyle_on_focus_change(
        &mut self,
        focus: FocusChange,
        within: (Option<NodeId>, Option<NodeId>),
    ) -> RestyleResult {
        self.restyle_states(Some(focus), Some(within), None, None)
    }

    /// Overrides CSS properties for a single node from user code (typically a
    /// callback). Writes into `CssPropertyCache::user_overridden_properties`,
    /// which `get_property_slow` / `get_property_fast` / `get_computed_value`
    /// consult at higher priority than the static CSS cascade - making this
    /// the fast path for animating a handful of properties per frame.
    ///
    /// Passing `CssProperty::Initial` for a property removes any override for
    /// that type, restoring the cascaded value. Returns the set of
    /// `ChangedCssProperty` entries the caller can feed into the incremental
    /// restyle pipeline.
    #[must_use]
    pub fn restyle_user_property(
        &mut self,
        node_id: &NodeId,
        new_properties: &[CssProperty],
    ) -> RestyleNodes {
        let overrides: Vec<(NodeId, CssProperty)> = new_properties
            .iter()
            .map(|prop| (*node_id, prop.clone()))
            .collect();
        self.restyle_user_properties(&overrides)
    }

    /// [`Self::restyle_user_property`] for a batch of `(node, property)`
    /// overrides, in order (a later one of the same node and property wins):
    /// every override is written, then the cascade's derived tables are
    /// rebuilt ONCE. A rebuild walks the whole DOM, so the restyles of one
    /// change - the fades a hover or a rebuild starts, each holding its node
    /// at its start value - pay it once instead of once per override. The
    /// changes are measured against the cascade before the batch.
    pub fn restyle_user_properties(&mut self, overrides: &[(NodeId, CssProperty)]) -> RestyleNodes {
        let mut map: RestyleNodes = BTreeMap::default();
        let node_count = self.node_data.as_ref().len();
        let overrides: Vec<&(NodeId, CssProperty)> = overrides
            .iter()
            .filter(|(node_id, _)| node_id.index() < node_count)
            .collect();
        if overrides.is_empty() {
            return map;
        }

        {
            let css_property_cache = self.get_css_property_cache();
            let node_data = self.node_data.as_container();
            let node_states = self.styled_nodes.as_container();
            for (node_id, new_prop) in &overrides {
                let old_node_state = &node_states[*node_id].styled_node_state;
                let old_prop = css_property_cache
                    .get_property_slow(
                        &node_data[*node_id],
                        node_id,
                        old_node_state,
                        &new_prop.get_type(),
                    )
                    .map_or_else(|| CssProperty::auto(new_prop.get_type()), Clone::clone);
                if old_prop != *new_prop {
                    map.entry(*node_id).or_default().push(ChangedCssProperty {
                        previous_state: *old_node_state,
                        previous_prop: old_prop,
                        // overriding a user property does not change the state
                        current_state: *old_node_state,
                        current_prop: new_prop.clone(),
                    });
                }
            }
        }

        for (node_id, new_prop) in &overrides {
            self.set_user_property_override_fast(node_id, core::slice::from_ref(new_prop));
        }

        // The compact cache is a precomputed per-node array that the layout
        // getters read on their FAST PATH (`get_display`, `get_width`, ...)
        // BEFORE consulting `user_overridden_properties`. An override that
        // changes geometry would therefore be written, reported as changed,
        // and then ignored by layout — which is why a runtime
        // `display: none -> flex` patch (combobox list, popover, ribbon
        // gallery panel) left the node at zero size and invisible.
        //
        // REBUILD the cache rather than merely dropping it. The builder's
        // per-node walk applies `user_overridden_properties` as its last
        // step, so the rebuilt cache reflects the patch — and every consumer
        // that treats the compact cache as the source of truth keeps
        // working. Leaving it `None` until "the next full cascade" was a
        // trap: the font phase derives its requirements (font-stack
        // signature, font chains, the GC keep-set) from this cache, so the
        // very relayout that applies the patch resolved an EMPTY font world
        // — the chain cache was replaced with nothing and the patched-in
        // subtree's text laid out at zero size (the gallery panel opened as
        // an 18px blank strip). Overrides are user-interaction-rate, so the
        // rebuild is not a per-frame cost; the animation channel
        // (colour/opacity/transform) keeps the fast path untouched.
        // INHERITED paint props need the recompute too: a `color` override on
        // a container is READ by its text children through the precomputed
        // inheritance tables, so skipping the recompute left descendants at
        // the stale colour — a colour transition on a DIV animated nothing
        // visible (found by the css_anim_perf_transition damage law). The
        // per-tick animation channel avoids this whole fn via
        // `set_user_property_override_fast` + display-list patching.
        //
        // The rebuild is UNCONDITIONAL. It used to be gated on
        // `can_trigger_relayout() || is_inheritable()`, which reads as "only
        // geometry and inheritance need the projection refreshed" - but the
        // compact cache also serves PAINT-ONLY properties that are neither:
        // `opacity`, the four border colours and radii, and the presence bits
        // for `background`, `box-shadow`, `transform`, `clip-path`,
        // `text-decoration` and the scrollbar rules. For those the override
        // was recorded, reported as changed, and then ignored by the display
        // list, which reads the cache - so a tooltip revealed by patching
        // `opacity: 0 -> 1` resolved to 1 in every query and still drew
        // nothing. A presence bit is worse than a stale value: `has_background
        // == false` means the slow path is never consulted at all, so a
        // background patched onto a node that had none can never appear.
        // Enumerating the served set here would be a list that rots against
        // `compact.rs`; the invariant the cache owes is simply that it agrees
        // with the override layer it is a projection of.
        self.recompute_inheritance_and_compact_cache();
        // The font phase is the one consumer that is genuinely about
        // inheritance and geometry, so it keeps its narrower gate.
        if overrides
            .iter()
            .any(|(_, p)| p.get_type().can_trigger_relayout() || p.get_type().is_inheritable())
        {
            self.get_css_property_cache_mut()
                .invalidate_resolved_font_sizes();
        }

        // The override layer is part of the resolved style whether or not the
        // compact cache was rebuilt above: a `color` override on a text node
        // changes what the display list paints without touching geometry.
        let cache = self.get_css_property_cache_mut();
        cache.cascade_epoch = cache.cascade_epoch.wrapping_add(1);

        map
    }

    /// Provide (or update) the window's `DynamicSelectorContext` - viewport
    /// size, theme, OS, media type - for this DOM's cascade.
    ///
    /// Inline conditional properties (`CssPropertyWithConditions` with
    /// viewport/@media/theme/OS selectors) evaluate against this context in
    /// BOTH production readers: `get_property_slow` (per lookup) and the
    /// compact-cache builder (at build time). A `StyledDom` created without
    /// one (`create` / `create_from_dom`) has NO context - non-pseudo
    /// conditions do not apply until a window adopts the DOM and calls this,
    /// which the layout funnel (`LayoutWindow::layout_and_generate_display_list`)
    /// does before every pass; one created through `create_with_context`
    /// (what the funnel's own producer, `LayoutWindow::style_user_dom_for`,
    /// uses) already cascaded under it.
    ///
    /// A context change re-runs exactly the parts of the cascade that read
    /// the context (theme-chain analysis 2026-09-12, item 1 — "a theme flip
    /// is a restyle"):
    ///
    /// * the author cascade, when the retained stylesheet has conditional rules (`@theme` /
    ///   `@media` / `@os` blocks, `env()` values) — those are baked at cascade time, so nothing
    ///   short of re-running it can move them; `restyle_retained` includes the tail below;
    /// * otherwise the tail — UA defaults, inheritance, compact cache, tags
    ///   ([`Self::recascade_ua_inheritance_and_compact`]) — when the THEME changed (the UA colour
    ///   defaults are themed) or when any node's resting style carries a conditional declaration
    ///   (`has_dynamic_conditions`: viewport / OS / theme selectors on inline properties, evaluated
    ///   by the compact builder and by the inheritance walk).
    ///
    /// For the common condition-free DOM under an unchanged theme a context
    /// change (a resize, a focus flip) costs one bool read. A DOM created
    /// with the context already installed (`create_with_context`) pays
    /// nothing at all here: the offer compares equal and returns.
    pub fn set_dynamic_selector_context(
        &mut self,
        context: azul_css::dynamic_selector::DynamicSelectorContext,
    ) {
        // Decided before the context is replaced; `None` (no window yet)
        // counts as a flip — the no-context cascade answered the light UA
        // table and dropped every conditional declaration, and only a
        // re-run can tell whether the real context agrees.
        let theme_changed;
        let activation_changed;
        // A resize that flips no condition: every condition answers as it
        // did, so the cascade would select what it selected (`vw` / `%`
        // lengths are layout's, resolved against the new size there).
        let unflipped_resize = self
            .get_css_property_cache()
            .dynamic_context
            .as_deref()
            .is_some_and(|old| {
                old.differs_only_in_viewport(&context) && !self.resize_flips_a_condition(old, &context)
            });
        {
            let cache = self.get_css_property_cache_mut();
            let same = cache.dynamic_context.as_deref() == Some(&context);
            cascade_trace(|| format!("dynamic context offered, unchanged={same}"));
            if same {
                return;
            }
            theme_changed = cache
                .dynamic_context
                .as_deref()
                .is_none_or(|c| c.mode != context.mode);
            activation_changed = cache
                .dynamic_context
                .as_deref()
                .is_none_or(|c| c.window_focused != context.window_focused);
            cache.dynamic_context = Some(Box::new(context));
            // A new generation even when nothing below re-runs: a context
            // change is a cascade input, and the DL cache keys on this.
            cache.cascade_epoch = cache.cascade_epoch.wrapping_add(1);
        }
        if unflipped_resize {
            return;
        }
        // Author-css @-rule conditions are baked at CASCADE time (restyle
        // drops non-matching rule blocks), so a context change must re-run
        // the author cascade — rebuilding the compact cache alone would
        // keep the stale rule selection. Only DOMs whose stylesheet
        // actually has conditional rules pay this. `env()` values are baked
        // the same way (resolved against the context's safe-area insets),
        // so a stylesheet using them counts as conditional too.
        let author_conditional = self
            .get_css_property_cache()
            .retained_author_css
            .rules
            .as_ref()
            .iter()
            .any(azul_css::css::CssRuleBlock::depends_on_dynamic_context);
        // Custom properties are resolved by the author cascade too (its
        // variable pass), so a node's OWN conditional `--name` definition or
        // `env()` needs the full re-run even with an EMPTY author sheet -
        // which `restyle_retained` would skip.
        let variables_conditional = {
            let cache = self.get_css_property_cache();
            cache.variables_depend_on_context
                || cache.env_readers.beyond_nodes
                || !cache.env_readers.nodes.is_empty()
        };
        // `.window:backdrop .title`: a rule that names the window's
        // activation left of its subject was matched under the old one.
        let backdrop_left = activation_changed
            && self.get_css_property_cache().left_state_mask
                & crate::style::state_bit(azul_css::dynamic_selector::PseudoStateType::Backdrop)
                != 0;
        if author_conditional || variables_conditional || backdrop_left {
            // Full: author cascade (variables included) + the tail;
            // `restyle` ends with the `:backdrop` sync (S2).
            let css = self
                .get_css_property_cache()
                .retained_author_css
                .clone();
            self.restyle(css);
            return;
        }
        let needs_recascade = theme_changed
            || self
                .get_css_property_cache()
                .compact_cache
                .as_ref()
                .is_none_or(|cc| cc.has_dynamic_conditions);
        if needs_recascade {
            self.recascade_ua_inheritance_and_compact();
        }
        // The window's activation is part of this context: `:backdrop`
        // follows it (a (de)activation alone re-runs nothing above).
        self.sync_backdrop_state();
    }

    /// Whether a resize from `old` to `new` (contexts that differ only in the
    /// viewport, [`DynamicSelectorContext::differs_only_in_viewport`]) can
    /// change a condition's answer in this DOM: it crosses one of the DOM's
    /// viewport thresholds ([`Self::viewport_breakpoints`]), or the DOM has a
    /// condition on the viewport's shape and the shape changed. A custom
    /// property defined under a condition counts as flipped, as its
    /// conditions are not harvested.
    /// Whether offering `context` would change what the cascade selects: any
    /// change but a resize that crosses no threshold a condition of this DOM
    /// names. (`set_dynamic_selector_context` still starts a new cascade
    /// generation for such a resize: the display-list cache keys on it.)
    #[must_use]
    pub fn context_moves_the_cascade(
        &self,
        context: &azul_css::dynamic_selector::DynamicSelectorContext,
    ) -> bool {
        self.get_css_property_cache()
            .dynamic_context
            .as_deref()
            .is_none_or(|old| {
                old != context
                    && (!old.differs_only_in_viewport(context)
                        || self.resize_flips_a_condition(old, context))
            })
    }

    fn resize_flips_a_condition(
        &self,
        old: &azul_css::dynamic_selector::DynamicSelectorContext,
        new: &azul_css::dynamic_selector::DynamicSelectorContext,
    ) -> bool {
        use azul_css::dynamic_selector::viewport_threshold_crossed;
        let cache = self.get_css_property_cache();
        if cache.variables_depend_on_context {
            return true;
        }
        // `env(titlebar-area-width)` follows the window's width.
        if cache.env_readers.follows_viewport
            && old.titlebar_area_width.to_bits() != new.titlebar_area_width.to_bits()
        {
            return true;
        }
        let Some((widths, heights)) = self.viewport_breakpoints() else {
            return true;
        };
        if viewport_threshold_crossed(&widths, old.viewport_width, new.viewport_width)
            || viewport_threshold_crossed(&heights, old.viewport_height, new.viewport_height)
        {
            return true;
        }
        let shape_conditions = cache.retained_author_css.depends_on_viewport_shape()
            || cache
                .compact_cache
                .as_ref()
                .is_some_and(|cc| cc.inline_viewport_shape);
        shape_conditions
            && (old.viewport_width.to_bits() != new.viewport_width.to_bits()
                || old.viewport_height.to_bits() != new.viewport_height.to_bits()
                || old.orientation != new.orientation
                || old.container_width.to_bits() != new.container_width.to_bits()
                || old.container_height.to_bits() != new.container_height.to_bits())
    }

    /// The viewport-size thresholds (widths, heights, logical px) at which
    /// any conditional styling in this DOM can flip: the author
    /// stylesheet's `@media (min-/max-width/height)` bounds plus every
    /// inline conditional property's `ViewportWidth`/`ViewportHeight`
    /// bounds (harvested by the compact-cache builder). Sorted, deduped.
    ///
    /// `None` when the compact cache has not been built yet (no styling
    /// pass) - callers should treat that as "unknown" and fall back to a
    /// conservative policy. The engine's resize decision uses this instead
    /// of the old hardcoded `CSS_BREAKPOINTS` guess list, which failed both
    /// ways: a widget breakpoint like the ribbon's 720px was not on it (so
    /// shrinking onto the mobile layout never regenerated), and its eight
    /// guessed thresholds fired ~66ms full regenerations on every drag
    /// across 640/768/1024/...
    #[must_use]
    pub fn viewport_breakpoints(&self) -> Option<(Vec<f32>, Vec<f32>)> {
        let cache = self.get_css_property_cache();
        let cc = cache.compact_cache.as_ref()?;
        let (mut w, mut h) = cache.retained_author_css.viewport_breakpoints();
        w.extend(cc.inline_viewport_w.iter().copied().map(f32::from_bits));
        h.extend(cc.inline_viewport_h.iter().copied().map(f32::from_bits));
        w.sort_by_key(|v| v.to_bits());
        w.dedup_by_key(|v| v.to_bits());
        h.sort_by_key(|v| v.to_bits());
        h.dedup_by_key(|v| v.to_bits());
        Some((w, h))
    }

    /// Migrate runtime CSS overrides (`user_overridden_properties`) from a
    /// previous generation's property cache onto this DOM, following the
    /// reconciliation node matches.
    ///
    /// State follows node identity across a `RefreshDom` rebuild - exactly
    /// like datasets (`diff::transfer_states`), scroll offsets and text
    /// cursors already do. Without this, every runtime patch
    /// (`set_css_property`) silently reverted on the next app-driven DOM
    /// rebuild: the ribbon's collapsed band and an open combobox/gallery
    /// panel "un-toggled" whenever any callback returned `RefreshDom` (the
    /// ribbon's own tab-click does), because the fresh cascade knows nothing
    /// of the old override layer.
    ///
    /// Rebuilds the compact cache when anything migrated, so the layout fast
    /// path sees the carried-over values immediately.
    pub fn migrate_user_overrides_from(
        &mut self,
        old_cache: &CssPropertyCache,
        node_moves: &[crate::diff::NodeMove],
    ) {
        let node_count = self.node_data.as_ref().len();
        let mut migrated_any = false;
        for m in node_moves {
            let Some(old_vec) = old_cache
                .user_overridden_properties
                .get(m.old_node_id.index())
                .filter(|v| !v.is_empty())
            else {
                continue;
            };
            let new_idx = m.new_node_id.index();
            if new_idx >= node_count {
                continue;
            }
            let old_vec = old_vec.clone();
            let cache = self.get_css_property_cache_mut();
            if cache.user_overridden_properties.len() < node_count {
                cache
                    .user_overridden_properties
                    .resize(node_count, Vec::new());
            }
            cache.text_color_override_seen |= old_vec
                .iter()
                .any(|(ty, _)| *ty == CssPropertyType::TextColor);
            cache.user_overridden_properties[new_idx] = old_vec;
            migrated_any = true;
        }
        if migrated_any {
            self.recompute_inheritance_and_compact_cache();
            self.get_css_property_cache_mut()
                .invalidate_resolved_font_sizes();
        }
    }

    /// Reconstruct a plain [`Dom`](crate::dom::Dom) from a subtree of this
    /// styled DOM by cloning each node's [`NodeData`](crate::dom::NodeData)
    /// (ids/classes, inline CSS, callbacks, dataset - `RefAny`/`ImageRef`
    /// fields are refcounted handles, so nothing heavy is copied).
    ///
    /// `root`: the subtree root, or `None` for the DOM's root node.
    ///
    /// The returned `Dom` CARRIES THE STYLESHEETS: the cascade retains the
    /// author CSS (`CssPropertyCache::retained_author_css`), and it is
    /// re-attached to the returned root's `css` field - re-styling the
    /// reconstruction reproduces the on-screen cascade. For a NON-root
    /// subtree this is an approximation: selectors that depended on
    /// ancestors OUTSIDE the subtree (descendant combinators through cut-off
    /// parents, `:nth-child` against removed siblings) may match differently
    /// in the new document. When exact pixel parity matters, hand the whole
    /// `StyledDom` clone to the consumer instead (e.g.
    /// `Pdf::from_styled_dom_with_resources`), which skips re-cascading
    /// entirely.
    #[must_use]
    pub fn reconstruct_dom_subtree(&self, root: Option<NodeId>) -> Dom {
        use crate::dom::NodeData;

        let hierarchy = self.node_hierarchy.as_container();
        let node_data = self.node_data.as_container();
        let root_id = root.unwrap_or(NodeId::ZERO);

        let make_dom = |id: NodeId| -> Dom {
            Dom {
                root: node_data
                    .get(id)
                    .cloned()
                    .unwrap_or_else(NodeData::create_div),
                children: Vec::new().into(),
                css: Vec::new().into(),
                estimated_total_children: 0,
            }
        };

        // Iterative post-order: a node is folded into its parent via
        // `add_child` (which maintains `estimated_total_children`) once all
        // of its own children are assembled, so arbitrary depth cannot
        // overflow the stack.
        let mut result_stack: Vec<Dom> = vec![make_dom(root_id)];
        let mut visit_stack: Vec<(NodeId, Option<NodeId>)> = vec![(
            root_id,
            hierarchy
                .get(root_id)
                .and_then(|n| n.first_child_id(root_id)),
        )];

        while let Some((node, next_child)) = visit_stack.pop() {
            if let Some(child) = next_child {
                // Come back to `node` for the sibling AFTER `child`,
                // then descend into `child`.
                let sibling = hierarchy
                    .get(child)
                    .and_then(NodeHierarchyItem::next_sibling_id);
                visit_stack.push((node, sibling));
                result_stack.push(make_dom(child));
                visit_stack.push((
                    child,
                    hierarchy.get(child).and_then(|c| c.first_child_id(child)),
                ));
            } else {
                let Some(finished) = result_stack.pop() else {
                    break;
                };
                if let Some(parent) = result_stack.last_mut() {
                    parent.add_child(finished);
                } else {
                    let mut finished = finished;
                    let author_css = self.get_css_property_cache().retained_author_css.clone();
                    if !author_css.is_empty() {
                        finished.css = vec![author_css].into();
                    }
                    return finished;
                }
            }
        }

        // Unreachable for a well-formed hierarchy; degrade to an empty div.
        Dom::create_div()
    }

    /// Returns a HTML-formatted version of the DOM for easier debugging.
    ///
    /// For example, a DOM with a parent div containing a child div would return:
    ///
    /// ```xml,no_run,ignore
    /// <div id="hello">
    ///      <div id="test" />
    /// </div>
    /// ```
    #[must_use]
    pub fn get_html_string(&self, custom_head: &str, custom_body: &str, test_mode: bool) -> String {
        let css_property_cache = self.get_css_property_cache();

        let mut output = String::new();

        // After which nodes should a close tag be printed?
        let mut should_print_close_tag_after_node: BTreeMap<NodeId, Vec<(NodeId, usize)>> =
            BTreeMap::new();

        let should_print_close_tag_debug = self
            .non_leaf_nodes
            .iter()
            .filter_map(|p| {
                let parent_node_id = p.node_id.into_crate_internal()?;
                let mut total_last_child = None;
                recursive_get_last_child(
                    parent_node_id,
                    self.node_hierarchy.as_ref(),
                    &mut total_last_child,
                );
                let total_last_child = total_last_child?;
                Some((parent_node_id, (total_last_child, p.depth)))
            })
            .collect::<BTreeMap<_, _>>();

        for (parent_id, (last_child, parent_depth)) in should_print_close_tag_debug {
            should_print_close_tag_after_node
                .entry(last_child)
                .or_default()
                .push((parent_id, parent_depth));
        }

        let mut all_node_depths = self
            .non_leaf_nodes
            .iter()
            .filter_map(|p| {
                let parent_node_id = p.node_id.into_crate_internal()?;
                Some((parent_node_id, p.depth))
            })
            .collect::<BTreeMap<_, _>>();

        for (parent_node_id, parent_depth) in self
            .non_leaf_nodes
            .iter()
            .filter_map(|p| Some((p.node_id.into_crate_internal()?, p.depth)))
        {
            for child_id in parent_node_id.az_children(&self.node_hierarchy.as_container()) {
                all_node_depths.insert(child_id, parent_depth + 1);
            }
        }

        for node_id in self.node_hierarchy.as_container().linear_iter() {
            // A single-node DOM (or any node not reached as a non-leaf parent or
            // one of their children, e.g. a lone root) has no entry here; treat
            // its depth as 0 instead of panic-indexing the map.
            let depth = all_node_depths.get(&node_id).copied().unwrap_or(0);

            let node_data = &self.node_data.as_container()[node_id];
            let node_state = &self.styled_nodes.as_container()[node_id].styled_node_state;
            let tabs = String::from("    ").repeat(depth);

            output.push_str("\r\n");
            output.push_str(&tabs);
            output.push_str(&node_data.debug_print_start(css_property_cache, &node_id, node_state));

            if let Some(content) = node_data.get_node_type().format().as_ref() {
                output.push_str(content);
            }

            let node_has_children = self.node_hierarchy.as_container()[node_id]
                .first_child_id(node_id)
                .is_some();
            if !node_has_children {
                let node_data = &self.node_data.as_container()[node_id];
                output.push_str(&node_data.debug_print_end());
            }

            if let Some(close_tag_vec) = should_print_close_tag_after_node.get(&node_id) {
                let mut close_tag_vec = close_tag_vec.clone();
                close_tag_vec.sort_by(|a, b| b.1.cmp(&a.1)); // sort by depth descending
                for (close_tag_parent_id, close_tag_depth) in close_tag_vec {
                    let node_data = &self.node_data.as_container()[close_tag_parent_id];
                    let tabs = String::from("    ").repeat(close_tag_depth);
                    output.push_str("\r\n");
                    output.push_str(&tabs);
                    output.push_str(&node_data.debug_print_end());
                }
            }
        }

        if test_mode {
            output
        } else {
            format!(
                "
                <html>
                    <head>
                    <style>* {{ margin:0px; padding:0px; }}</style>
                    {custom_head}
                    </head>
                {output}
                {custom_body}
                </html>
            "
            )
        }
    }

    /// Returns nodes grouped by their rendering order (respects z-index and position).
    ///
    /// # Returns
    ///
    /// The requested rects in rendering order as `ContentGroup` (passed as `ContentGroup`).
    #[must_use]
    pub fn get_rects_in_rendering_order(&self) -> ContentGroup {
        Self::determine_rendering_order(
            self.non_leaf_nodes.as_ref(),
            &self.node_hierarchy.as_container(),
            &self.styled_nodes.as_container(),
            &self.node_data.as_container(),
            self.get_css_property_cache(),
        )
    }

    /// Returns the rendering order of the items (the rendering
    /// order doesn't have to be the original order)
    fn determine_rendering_order(
        non_leaf_nodes: &[ParentWithNodeDepth],
        node_hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
        styled_nodes: &NodeDataContainerRef<'_, StyledNode>,
        node_data_container: &NodeDataContainerRef<'_, NodeData>,
        css_property_cache: &CssPropertyCache,
    ) -> ContentGroup {
        let children_sorted = non_leaf_nodes
            .iter()
            .filter_map(|parent| {
                Some((
                    parent.node_id,
                    sort_children_by_position(
                        parent.node_id.into_crate_internal()?,
                        node_hierarchy,
                        styled_nodes,
                        node_data_container,
                        css_property_cache,
                    ),
                ))
            })
            .collect::<Vec<_>>();

        let children_sorted: BTreeMap<NodeHierarchyItemId, Vec<NodeHierarchyItemId>> =
            children_sorted.into_iter().collect();

        let mut root_content_group = ContentGroup {
            root: NodeHierarchyItemId::from_crate_internal(Some(NodeId::ZERO)),
            children: Vec::new().into(),
        };

        fill_content_group_children(&mut root_content_group, &children_sorted);

        root_content_group
    }

    /// Replaces this StyledDom with default and returns the old value.
    ///
    /// # Returns
    ///
    /// Resulting `StyledDom` value from `StyledDom::swap_with_default`.
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut new = Self::default();
        core::mem::swap(self, &mut new);
        new
    }
}

/// Same as `Dom`, but arena-based for more efficient memory layout and faster traversal.
#[derive(Debug, PartialEq, PartialOrd, Eq)]
pub struct CompactDom {
    /// The arena containing the hierarchical relationships (parent, child, sibling) of all nodes.
    pub node_hierarchy: NodeHierarchy,
    /// The arena containing the actual data (`NodeData`) for each node.
    pub node_data: NodeDataContainer<NodeData>,
    /// The ID of the root node of the DOM tree.
    pub root: NodeId,
}

impl CompactDom {
    /// Returns the number of nodes in this DOM.
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.node_hierarchy.as_ref().len()
    }

    /// Returns `true` if this DOM has no nodes.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.node_hierarchy.as_ref().is_empty()
    }
}

impl From<Dom> for CompactDom {
    fn from(dom: Dom) -> Self {
        convert_dom_into_compact_dom(dom)
    }
}

/// Converts a tree-based Dom into an arena-based `CompactDom` for efficient traversal.
#[must_use]
pub fn convert_dom_into_compact_dom(mut dom: Dom) -> CompactDom {
    // note: somehow convert this into a non-recursive form later on!
    fn convert_dom_into_compact_dom_internal(
        dom: &mut Dom,
        node_hierarchy: &mut [Node],
        node_data: &mut Vec<NodeData>,
        parent_node_id: NodeId,
        node: Node,
        cur_node_id: &mut usize,
    ) {
        // - parent [0]
        //    - child [1]
        //    - child [2]
        //        - child of child 2 [2]
        //        - child of child 2 [4]
        //    - child [5]
        //    - child [6]
        //        - child of child 4 [7]

        // Write node into the arena here!
        node_hierarchy[parent_node_id.index()] = node;

        // MOVE the node's inline `style` AND its `extra` (NodeDataExt) box instead of relying on
        // copy_special's `self.style.clone()` / `self.extra.clone()`. Both derived Clones lower to
        // indirect-jump jump tables that remill mis-lifts on the web backend: CssProperty's clone
        // comes back with discriminant 0 (drops simple inline CSS) and for COMPLEX values
        // (AzButton's gradient; the NodeDataExt attributes Vec) the mis-lifted clone
        // reads/writes wrong-sized data, which clobbers the adjacent `style` temporary →
        // "memory access out of bounds" later in the cascade (StyledDom::create → restyle's
        // inheritance loop reads the corrupted style). 2026-06-02:
        // copy_special_moving_complex mem::takes BOTH style+extra before copy_special, so
        // copy_special clones an EMPTY style + None extra (no broken clone runs) and
        // restores them after. (Extra was added after the AzButton ids/classes node — which
        // lazily allocates NodeDataExt — OOB'd even with the style-only take.) The Dom is
        // consumed here, so the move is correct.
        let copy = dom.root.copy_special_moving_complex();

        node_data[parent_node_id.index()] = copy;

        *cur_node_id += 1;

        let mut previous_sibling_id = None;
        let children_len = dom.children.len();
        for (child_index, child_dom) in dom.children.as_mut().iter_mut().enumerate() {
            let child_node_id = NodeId::new(*cur_node_id);
            let is_last_child = (child_index + 1) == children_len;
            let child_dom_is_empty = child_dom.children.is_empty();
            let child_node = Node {
                parent: Some(parent_node_id),
                previous_sibling: previous_sibling_id,
                next_sibling: if is_last_child {
                    None
                } else {
                    Some(child_node_id + child_dom.estimated_total_children + 1)
                },
                last_child: if child_dom_is_empty {
                    None
                } else {
                    Some(child_node_id + child_dom.estimated_total_children)
                },
            };
            previous_sibling_id = Some(child_node_id);
            // recurse BEFORE adding the next child
            convert_dom_into_compact_dom_internal(
                child_dom,
                node_hierarchy,
                node_data,
                child_node_id,
                child_node,
                cur_node_id,
            );
        }

        // AUTHORITATIVE last_child. The per-child `last_child` set at construction used
        // `child_node_id + estimated_total_children`, which is the last node of the
        // whole SUBTREE (its deepest descendant), NOT the last DIRECT child — wrong
        // whenever that last child has children of its own. It corrupted `last_child_id()`
        // and, through it, append_child (which spliced onto the wrong node). The loop
        // above already tracked `previous_sibling_id`, which now holds the real last
        // direct child (None if there were none), so overwrite with it. This runs for
        // every node including the root, so it also corrects the root's own computation.
        node_hierarchy[parent_node_id.index()].last_child = previous_sibling_id;
    }

    // Pre-allocate all nodes (+ 1 root node)
    let sum_nodes = dom.fixup_children_estimated();

    let mut node_hierarchy = vec![Node::ROOT; sum_nodes + 1];
    let mut node_data = vec![NodeData::create_div(); sum_nodes + 1];
    let mut cur_node_id = 0;

    let root_node_id = NodeId::ZERO;
    let root_node = Node {
        parent: None,
        previous_sibling: None,
        next_sibling: None,
        last_child: if dom.children.is_empty() {
            None
        } else {
            Some(root_node_id + dom.estimated_total_children)
        },
    };

    convert_dom_into_compact_dom_internal(
        &mut dom,
        &mut node_hierarchy,
        &mut node_data,
        root_node_id,
        root_node,
        &mut cur_node_id,
    );

    CompactDom {
        node_hierarchy: NodeHierarchy {
            internal: node_hierarchy,
        },
        node_data: NodeDataContainer {
            internal: node_data,
        },
        root: root_node_id,
    }
}

/// #47: scope every node's inline css to its own subtree. Walks the tree in the
/// SAME pre-order `convert_dom_into_compact_dom` uses to assign flat `NodeIds`, so the
/// `[flat_id, flat_id + estimated_total_children]` range pushed onto each rule (via
/// `CssPath::push_front_scope`) matches the ids the cascade will later see. After
/// this, a node's `with_css`/`set_css` rules can only match nodes inside its subtree;
/// they can no longer leak to the whole tree. `fixup_children_estimated()` must
/// have run first so `estimated_total_children` is populated/exact.
fn scope_inline_css(dom: &mut Dom, next_id: &mut usize) {
    let start = *next_id;
    let end = start + dom.estimated_total_children;
    for css in dom.css.as_mut().iter_mut() {
        for rule in css.rules.as_mut().iter_mut() {
            // Bare-decl wrappers (INLINE priority, from set_css/with_css
            // selector-less declarations) are scoped node-only so a non-root
            // background can't leak to descendants (#47). A stylesheet's
            // `* { ... }` (AUTHOR/UA priority) scopes to the SUBTREE - the
            // classic `* { margin: 0 }` reset must reach every element of the
            // mounted document, not just the mount root.
            let node_only = rule.priority >= azul_css::css::rule_priority::INLINE;
            rule.path.push_front_scope_for(start, end, node_only);
        }
    }
    *next_id += 1;
    for child in dom.children.as_mut().iter_mut() {
        scope_inline_css(child, next_id);
    }
}

/// Recursively MOVE all CSS objects out of a Dom tree into `out`, in the
/// order [`collect_css_from_dom`] lists them (depth-first: a node's
/// children first, then its own in their order), leaving every node without
/// CSS as [`strip_css_from_dom`] does: the two in one walk, without a copy
/// of every sheet. Returns how many nodes it visited.
fn take_css_from_dom(dom: &mut Dom, out: &mut Vec<Css>) -> usize {
    let mut visited = 1;
    for child in dom.children.as_mut().iter_mut() {
        visited += take_css_from_dom(child, out);
    }
    let own = core::mem::replace(&mut dom.css, Vec::new().into());
    out.extend(own.into_library_owned_vec());
    visited
}

/// Recursively collect all CSS objects from a Dom tree (depth-first).
/// Inner (deeper) CSS objects come first, outer (shallower) CSS objects come last.
/// This means outer CSS has higher cascade priority when applied in order.
#[cfg(test)]
fn collect_css_from_dom(dom: &Dom, out: &mut Vec<Css>) {
    // First, recurse into children (inner CSS = lower priority)
    for child in &dom.children {
        collect_css_from_dom(child, out);
    }
    // Then, add this node's CSS objects (outer CSS = higher priority)
    for css in &dom.css {
        out.push(css.clone());
    }
}

/// Recursively strip CSS from all Dom nodes (sets css to empty vec).
/// Called after collecting CSS so the `CompactDom` doesn't carry CSS data.
#[cfg(test)]
fn strip_css_from_dom(dom: &mut Dom) {
    dom.css = Vec::new().into();
    for child in dom.children.as_mut().iter_mut() {
        strip_css_from_dom(child);
    }
}

fn fill_content_group_children(
    group: &mut ContentGroup,
    children_sorted: &BTreeMap<NodeHierarchyItemId, Vec<NodeHierarchyItemId>>,
) {
    if let Some(c) = children_sorted.get(&group.root) {
        // returns None for leaf nodes
        group.children = c
            .iter()
            .map(|child| ContentGroup {
                root: *child,
                children: Vec::new().into(),
            })
            .collect::<Vec<ContentGroup>>()
            .into();

        for c in group.children.as_mut() {
            fill_content_group_children(c, children_sorted);
        }
    }
}

fn sort_children_by_position(
    parent: NodeId,
    node_hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
    rectangles: &NodeDataContainerRef<'_, StyledNode>,
    node_data_container: &NodeDataContainerRef<'_, NodeData>,
    css_property_cache: &CssPropertyCache,
) -> Vec<NodeHierarchyItemId> {
    use azul_css::props::layout::LayoutPosition::Absolute;

    let children_positions = parent
        .az_children(node_hierarchy)
        .map(|nid| {
            let position = css_property_cache
                .get_position(
                    &node_data_container[nid],
                    &nid,
                    &rectangles[nid].styled_node_state,
                )
                .and_then(|p| (*p).get_property_or_default())
                .unwrap_or_default();
            let id = NodeHierarchyItemId::from_crate_internal(Some(nid));
            (id, position)
        })
        .collect::<Vec<_>>();

    let mut not_absolute_children = children_positions
        .iter()
        .filter_map(|(node_id, position)| {
            if *position == Absolute {
                None
            } else {
                Some(*node_id)
            }
        })
        .collect::<Vec<_>>();

    let mut absolute_children = children_positions
        .iter()
        .filter_map(|(node_id, position)| {
            if *position == Absolute {
                Some(*node_id)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();

    // Append the position:absolute children after the regular children
    not_absolute_children.append(&mut absolute_children);
    not_absolute_children
}

// calls get_last_child() recursively until the last child of the last child of the ... has been
// found
fn recursive_get_last_child(
    node_id: NodeId,
    node_hierarchy: &[NodeHierarchyItem],
    target: &mut Option<NodeId>,
) {
    match node_hierarchy[node_id.index()].last_child_id() {
        None => (),
        Some(s) => {
            *target = Some(s);
            recursive_get_last_child(s, node_hierarchy, target);
        }
    }
}

// ============================================================================
// DOM TRAVERSAL FOR MULTI-NODE SELECTION
// ============================================================================

/// Determine if `node_a` comes before `node_b` in document order.
///
/// Document order is defined as pre-order depth-first traversal order.
/// This is equivalent to the order nodes appear in HTML source.
///
/// ## Algorithm
/// 1. Find the path from root to each node
/// 2. Find the Lowest Common Ancestor (LCA)
/// 3. At the divergence point, the child that appears first in sibling order comes first
#[must_use]
pub fn is_before_in_document_order(
    hierarchy: &NodeHierarchyItemVec,
    node_a: NodeId,
    node_b: NodeId,
) -> bool {
    if node_a == node_b {
        return false;
    }

    let hierarchy = hierarchy.as_container();

    // Get paths from root to each node (stored as root-first order)
    let path_a = get_path_to_root(&hierarchy, node_a);
    let path_b = get_path_to_root(&hierarchy, node_b);

    // Find divergence point (last common ancestor)
    let min_len = path_a.len().min(path_b.len());

    for i in 0..min_len {
        if path_a[i] != path_b[i] {
            // Found divergence - check which sibling comes first
            let child_towards_a = path_a[i];
            let child_towards_b = path_b[i];

            // A smaller NodeId index means it was created earlier in DOM construction,
            // which means it comes first in document order for siblings
            return child_towards_a.index() < child_towards_b.index();
        }
    }

    // One path is a prefix of the other - the shorter path (ancestor) comes first
    path_a.len() < path_b.len()
}

/// Get the path from root to a node, returned in root-first order.
fn get_path_to_root(
    hierarchy: &NodeDataContainerRef<'_, NodeHierarchyItem>,
    node: NodeId,
) -> Vec<NodeId> {
    let mut path = Vec::new();
    let mut current = Some(node);

    while let Some(node_id) = current {
        path.push(node_id);
        current = hierarchy
            .get(node_id)
            .and_then(NodeHierarchyItem::parent_id);
    }

    // Reverse to get root-first order
    path.reverse();
    path
}

/// Collect all nodes between start and end (inclusive) in document order.
///
/// This performs a pre-order depth-first traversal starting from the root,
/// collecting nodes once we've seen `start` and stopping at `end`.
///
/// ## Parameters
/// * `hierarchy` - The node hierarchy
/// * `start_node` - First node in document order
/// * `end_node` - Last node in document order
///
/// ## Returns
/// Vector of `NodeIds` in document order, from start to end (inclusive)
#[must_use]
pub fn collect_nodes_in_document_order(
    hierarchy: &NodeHierarchyItemVec,
    start_node: NodeId,
    end_node: NodeId,
) -> Vec<NodeId> {
    if start_node == end_node {
        return vec![start_node];
    }

    let hierarchy_container = hierarchy.as_container();
    let hierarchy_slice = hierarchy.as_ref();

    let mut result = Vec::new();
    let mut in_range = false;

    // Pre-order DFS using a stack
    // We need to traverse in document order, which is pre-order DFS
    let mut stack: Vec<NodeId> = vec![NodeId::ZERO]; // Start from root

    while let Some(current) = stack.pop() {
        // Check if we've entered the range
        if current == start_node {
            in_range = true;
        }

        // Collect if in range
        if in_range {
            result.push(current);
        }

        // Check if we've exited the range
        if current == end_node {
            break;
        }

        // Push children in reverse order so they pop in correct order
        // (first child should be processed first)
        if let Some(item) = hierarchy_container.get(current) {
            // Get first child
            if let Some(first_child) = item.first_child_id(current) {
                // Collect all children by following next_sibling
                let mut children = Vec::new();
                let mut child = Some(first_child);
                while let Some(child_id) = child {
                    children.push(child_id);
                    child = hierarchy_container
                        .get(child_id)
                        .and_then(NodeHierarchyItem::next_sibling_id);
                }
                // Push in reverse order for correct DFS order
                for child_id in children.into_iter().rev() {
                    stack.push(child_id);
                }
            }
        }
    }

    result
}

/// Check if two `StyledDom`s are structurally equivalent for layout purposes.
///
/// Returns `true` if the DOMs have the same structure, node stylesheets
/// (`Dom::with_css`, compared through the author CSS the cascade ran with)
/// and states, and their nodes compare alike in every field the table of a
/// node's fields compares (`crate::layout_inputs::NodeField`): their types,
/// handlers' events, styles, flags, attributes, SVG data, accessibility,
/// menus and keys - meaning the layout output would be identical.
///
/// Image callback nodes are compared by function pointer and `RefAny` type ID
/// rather than heap pointer, since each `layout()` call creates new `ImageRef`
/// allocations even when the callback is the same.
///
/// This is used to short-circuit the expensive layout pipeline when the DOM
/// hasn't actually changed (e.g., an animation timer fires but only the GL
/// texture content changed, not the DOM structure).
#[must_use]
pub fn is_layout_equivalent(old: &StyledDom, new: &StyledDom) -> bool {
    // Quick check: node count must match
    let old_nodes = old.node_data.as_ref();
    let new_nodes = new.node_data.as_ref();
    if old_nodes.len() != new_nodes.len() {
        return false;
    }

    // Check hierarchy (parent/child/sibling structure)
    let old_hier = old.node_hierarchy.as_ref();
    let new_hier = new.node_hierarchy.as_ref();
    if old_hier.len() != new_hier.len() {
        return false;
    }
    if old_hier != new_hier {
        return false;
    }

    // Per node, every field the table of a node's fields says is compared
    // (`NodeField::reads_alike`): its type (an image callback by its
    // function and the type of its data), its handlers' events, its style,
    // flags, attributes, SVG data, accessibility, menus, key. What is carried
    // instead, the caller puts onto the DOM it keeps
    // (`crate::diff::carry_fresh_values`).
    let fields_alike = |old_node: &NodeData, new_node: &NodeData| {
        crate::layout_inputs::NodeField::ALL
            .into_iter()
            .all(|field| field.reads_alike(old_node, new_node))
    };
    if !old_nodes
        .iter()
        .zip(new_nodes.iter())
        .all(|(old_node, new_node)| fields_alike(old_node, new_node))
    {
        return false;
    }

    // Compare the author CSS the cascade ran with. The sheets nodes carry
    // (`Dom::with_css`, scoped to their subtrees) are collected into it, not
    // into `NodeData::style`, so a rebuild that changed only such a value
    // (a zoomed grid's `height: 72px` for `48px`) is compared here or nowhere.
    // A difference in scope ranges alone cannot occur: the hierarchies are
    // equal by now, and the scopes are derived from it.
    if old.get_css_property_cache().retained_author_css
        != new.get_css_property_cache().retained_author_css
    {
        return false;
    }

    // Compare styled node states (hover/focus/active flags affect CSS resolution)
    let old_styled = old.styled_nodes.as_ref();
    let new_styled = new.styled_nodes.as_ref();
    if old_styled.len() != new_styled.len() {
        return false;
    }
    if old_styled != new_styled {
        return false;
    }

    true
}

#[cfg(test)]
#[path = "styled_dom_test.rs"]
mod styled_dom_test;

#[cfg(feature = "std")]
std::thread_local! {
    /// Rebuilds of a DOM's compact cache and inheritance tables on this
    /// thread ([`compact_cache_rebuilds_on_this_thread`]).
    ///
    /// Thread-wide, not a field of a cache: the tests of azul-layout and azul-dll read it around a
    /// whole rebuild, which styles DOMs that are dropped before the rebuild returns (a DOM that is
    /// cascaded and then discarded is what they read it for), so no cache or window outlives what it
    /// counts.
    static COMPACT_CACHE_REBUILDS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Count one build of a DOM's compact cache (the compact builder calls it).
pub(crate) fn count_compact_cache_rebuild() {
    #[cfg(feature = "std")]
    COMPACT_CACHE_REBUILDS.with(|n| n.set(n.get() + 1));
}

/// How many times this thread built a DOM's compact cache (with its
/// inheritance tables).
///
/// Every cascade, restyle and override refresh ends in one ([`StyledDom::recompute_inheritance_and_compact_cache`],
/// `StyledDom::restyle`). Each walks the whole DOM, so a change pays it once
/// at most, and a change no style depends on not at all; the tests that keep
/// it so read this count. Always 0 without `std`.
#[must_use]
pub fn compact_cache_rebuilds_on_this_thread() -> usize {
    #[cfg(feature = "std")]
    {
        COMPACT_CACHE_REBUILDS.with(core::cell::Cell::get)
    }
    #[cfg(not(feature = "std"))]
    {
        0
    }
}

#[cfg(feature = "std")]
std::thread_local! {
    /// Nodes the cascade ran for on this thread ([`nodes_cascaded_on_this_thread`]).
    ///
    /// Thread-wide for the reason of [`COMPACT_CACHE_REBUILDS`].
    static NODES_CASCADED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Count `nodes` nodes a cascade ran for: every node of the DOM for a whole cascade
/// (`CssPropertyCache::restyle_cascade`), the named ones for a cascade over a few nodes
/// (`CssPropertyCache::recascade_nodes`).
pub(crate) fn count_nodes_cascaded(nodes: usize) {
    #[cfg(feature = "std")]
    NODES_CASCADED.with(|n| n.set(n.get() + nodes));
    #[cfg(not(feature = "std"))]
    let _ = nodes;
}

/// For how many nodes this thread ran the cascade (matched rules, inherited rows, computed values,
/// compact entries).
///
/// What the tests of a rebuild read to say it styled the nodes it changed and not the DOM. Always 0
/// without `std`.
#[must_use]
pub fn nodes_cascaded_on_this_thread() -> usize {
    #[cfg(feature = "std")]
    {
        NODES_CASCADED.with(core::cell::Cell::get)
    }
    #[cfg(not(feature = "std"))]
    {
        0
    }
}

/// A6-16b / A6-18b: the lists a styled DOM derives from its node data.
#[cfg(test)]
mod audit_a6_tests {
    use azul_css::css::Css;

    use super::*;
    use crate::dom::{Dom, NodeType, TabIndex};

    fn ids(list: &NodeHierarchyItemIdVec) -> Vec<usize> {
        list.as_ref()
            .iter()
            .filter_map(|id| id.into_crate_internal())
            .map(|node| node.index())
            .collect()
    }

    /// body (0): div (1), div with a tab index (2), div with a marker (3), div (4), a
    /// button (5), div with a marker and tab index -1 (6).
    fn page() -> StyledDom {
        let mut dom = Dom::create_body().with_children(
            vec![
                Dom::create_div(),
                Dom::create_div().with_tab_index(TabIndex::OverrideInParent(0)),
                Dom::create_div().with_marker(Some("a".into()).into()),
                Dom::create_div(),
                Dom::create_node(NodeType::Button),
                Dom::create_div()
                    .with_marker(Some("b".into()).into())
                    .with_tab_index(TabIndex::NoKeyboardFocus),
            ]
            .into(),
        );
        StyledDom::create(&mut dom, Css::empty())
    }

    /// `create` lists the nodes that can take focus and the nodes with a marker, ascending;
    /// `append_child` carries the lists with the appended nodes' new ids (3 higher under a
    /// parent of 3 nodes); and what is carried is what `rebuild_derived_node_lists` makes
    /// from the node data: ONE function decides what is in a list.
    ///
    /// Mutations: a list left out of `append_child_with_index` fails "carried"; a predicate
    /// changed in `DerivedNodeLists::of` fails the first two lines.
    #[test]
    fn the_derived_lists_are_made_once_and_carried_by_an_append() {
        let dom = page();
        assert_eq!(ids(&dom.focusable_nodes), vec![2, 5, 6]);
        assert_eq!(ids(&dom.nodes_with_markers), vec![3, 6]);
        let mut again = dom.clone();
        again.rebuild_derived_node_lists();
        assert!(again == dom, "made again from the same node data: the same DOM");

        let mut parent_dom = Dom::create_body().with_children(
            vec![
                Dom::create_div(),
                Dom::create_div().with_tab_index(TabIndex::OverrideInParent(0)),
            ]
            .into(),
        );
        let mut parent = StyledDom::create(&mut parent_dom, Css::empty());
        assert_eq!(ids(&parent.focusable_nodes), vec![2]);
        parent.append_child(page());
        assert_eq!(ids(&parent.focusable_nodes), vec![2, 5, 8, 9], "carried");
        assert_eq!(ids(&parent.nodes_with_markers), vec![6, 9], "carried");
        let carried = (
            ids(&parent.focusable_nodes),
            ids(&parent.nodes_with_markers),
            ids(&parent.nodes_with_window_callbacks),
            ids(&parent.nodes_with_datasets),
        );
        parent.rebuild_derived_node_lists();
        assert_eq!(
            carried,
            (
                ids(&parent.focusable_nodes),
                ids(&parent.nodes_with_markers),
                ids(&parent.nodes_with_window_callbacks),
                ids(&parent.nodes_with_datasets),
            ),
            "what an append carries is what the node data gives"
        );
    }
}
