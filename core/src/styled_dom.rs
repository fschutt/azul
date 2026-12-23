//! `StyledDom` - a DOM tree after applying CSS styles, cascade tables, and derived node indices.
//!
//! Produced from [`Dom`] and [`Css`] via [`StyledDom::create`]; supports incremental pseudo-state
//! restyling and serves as the primary input to layout.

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
            OutlineColorValue, OutlineOffsetValue, OutlineStyleValue, OutlineWidthValue,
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

/// The two states a drag gives to nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragPseudoClass {
    /// `:dragging`: the node that is dragged.
    Dragging,
    /// `:drag-over`: the node it would be dropped on.
    DragOver,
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
    /// Highest `RelayoutScope` across all changed properties.
    ///
    /// - `None`: repaint only, no layout work
    /// - `IfcOnly`: re-shape and reposition the affected IFC only
    /// - `SizingOnly`: node size changed; parent repositions siblings
    /// - `Full`: full subtree relayout
    pub max_relayout_scope: RelayoutScope,
}

impl RestyleResult {
    /// Returns true if any changes occurred
    #[must_use]
    pub fn has_changes(&self) -> bool {
        !self.changed_nodes.is_empty()
    }

    /// Takes in the properties a change of state gave some nodes, and what they ask for: a layout, a list, or neither
    /// (`gpu_only_changes`, which starts as `true`).
    fn take_in(&mut self, changes: RestyleNodes) {
        for (node_id, props) in changes {
            for change in &props {
                let prop_type = change.current_prop.get_type();
                // Counted as a member of a line, where a font or text property moves the text (`IfcOnly`).
                let scope = prop_type.relayout_scope(true);
                self.max_relayout_scope = self.max_relayout_scope.max(scope);
                if scope != RelayoutScope::None {
                    self.needs_layout = true;
                    self.gpu_only_changes = false;
                }
                if !prop_type.is_gpu_only_property() {
                    self.gpu_only_changes = false;
                }
                self.needs_display_list = true;
            }
            self.changed_nodes.entry(node_id).or_default().extend(props);
        }
    }

    /// The part of this restyle that something is painted or laid out from: without the properties that paint nothing
    /// (`cursor`), and with what the others alone ask for.
    #[must_use]
    pub fn what_is_painted(&self) -> Self {
        let mut painted = Self { gpu_only_changes: true, ..Self::default() };
        painted.take_in(
            self.changed_nodes
                .iter()
                .filter_map(|(node, changes)| {
                    let paints: Vec<ChangedCssProperty> = changes
                        .iter()
                        .filter(|change| !crate::diff::paints_nothing(change.current_prop.get_type()))
                        .cloned()
                        .collect();
                    (!paints.is_empty()).then_some((*node, paints))
                })
                .collect(),
        );
        painted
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
    /// Internal flag set when resolving `::placeholder` pseudo-element styles for an empty
    /// editable node.
    ///
    /// Never set on real DOM nodes during cascade; temporarily enabled during placeholder style
    /// resolution so `::placeholder` rules reuse standard state bucketing and lookup.
    pub placeholder: bool,
    /// Whether a non-primary pointer seat focuses this node (`:seat-focus`), independent of
    /// primary `focused`.
    pub seat_focused: bool,
    /// Whether the node's focus indicator should be shown (`:focus-visible`, set from
    /// `FocusManager::focus_is_visible` for keyboard or assistive-technology focus alongside `focused`).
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
            // Exclude `::placeholder` from the resting state so rules targeting
            // it do not get skipped by the normal-state compact-cache fast path.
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

/// Regression test verifying `recompute_inheritance_and_compact_cache()` writes
/// the same `hot_flags` (such as `HOT_FLAG_HAS_BACKGROUND`) as `create_from_compact_dom`.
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
///   for array indexing: `nodes[node_id.index()]`.
///
/// - **`NodeHierarchyItemId`**: A 1-based encoded `Option<NodeId>`. `inner = 0` means `None`,
///   `inner = 1` means `Some(NodeId(0))`. **Never use `inner` as an array index!** Always decode
///   first.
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
    // Do not use directly as an array index!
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

/// Walks ancestors of `node` in `hierarchy`, nearest first, optionally including `node` itself
/// per `inclusivity`.
///
/// Bounded by `hierarchy.len()` so cyclic parent chains terminate safely.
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
    /// Returns the number of descendants under `parent_id`.
    ///
    /// Descendants occupy a contiguous pre-order range ending at the node's next sibling (or its
    /// nearest ancestor's next sibling for a last child, or the end of the tree).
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

/// Node-index lists derived from node data (ascending by `NodeId`), built once by [`Self::of`]
/// during `StyledDom::create` / [`StyledDom::rebuild_derived_node_lists`] and updated by
/// `StyledDom::append_child_with_index`.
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
    /// Sorted list of focusable node IDs (`NodeData::is_focusable`: links, buttons, inputs,
    /// contenteditable elements, `tabindex` nodes, or focus-callback nodes), precomputed in
    /// `DerivedNodeLists` for Tab traversal.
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

/// Diagnostic trace hook enabled by `AZ_CASCADE_TRACE=1`, logging cascade-invalidating
/// decisions (compact-cache rebuilds and dynamic selector context updates).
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

    /// Creates a new `StyledDom` by applying CSS styles to a DOM tree, resetting `dom` to empty.
    // This is for memory optimization, so that the DOM does not need to be cloned.
    //
    // The CSS will be left in-place, but will be re-ordered
    pub fn create(dom: &mut Dom, css: Css) -> Self {
        Self::create_with_context(dom, css, None)
    }

    /// Equivalent to [`Self::create`], running the initial cascade under a known window `context`
    /// (`CssPropertyCache::dynamic_context`) so `@theme`/`@media`/`@os` rules and themed UA defaults
    /// resolve on the first pass without a follow-up restyle.
    pub fn create_with_context(
        dom: &mut Dom,
        css: Css,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
    ) -> Self {
        Self::create_with_context_inheriting(dom, css, context, Vec::new())
    }

    /// Equivalent to [`Self::create_with_context`] for a hosted DOM whose root inherits
    /// `inherited_from_host` properties from its host node on the initial cascade.
    fn create_with_context_inheriting(
        dom: &mut Dom,
        css: Css,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        use core::mem;

        let mut swap_dom = Dom::create_body();
        mem::swap(dom, &mut swap_dom);

        // Collect and subtree-scope node-attached stylesheets (`Dom::with_css` /
        // `add_component_css`) after the caller's stylesheet; inline rules carry
        // `rule_priority::INLINE` so cascade precedence is preserved.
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

    /// Flattens and cascades a prepared `Dom` whose `estimated_total_children` are finalized and
    /// whose node-attached stylesheets have already been scoped and extracted into `css`.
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

    /// Equivalent to [`Self::create_from_fast_dom`] with explicit window `context`, unscoped
    /// user-origin `user_sheets` (appended after the DOM's own sheets), and `inherited_from_host`.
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

    /// Builds an unstyled [`StyledDom`] from `fast_dom` (scoping `fast_dom.css` and merging
    /// `user_sheets`) without running the cascade.
    #[must_use]
    pub fn unstyled_from_fast_dom_inheriting(
        fast_dom: crate::dom::FastDom,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        user_sheets: &[Css],
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        use azul_css::css::Css;

        // 1. Merge `CssWithNodeIdVec` into one `Css`, scoping each node-attached sheet to its
        //    owner's subtree (`Root([owner, owner + subtree_len])`) so rules do not leak globally.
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
                    // Inline bare-declaration rules remain node-scoped; author/UA stylesheets
                    // scope to the full subtree (see `push_front_scope_for`).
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

    /// First half of [`Self::create_from_compact_dom`]: builds an unstyled `StyledDom` with
    /// finalized arenas, tree tables (`cascade_info`, `non_leaf_nodes`, derived node lists), and
    /// initial cache inputs (`dynamic_context`, `inherited_from_host`, `retained_author_css`).
    ///
    /// Call [`Self::cascade_at_rest`] or [`Self::cascade_reusing`] before querying properties or
    /// hit-test tags; used by diff-first rebuilds that reconcile and raise states before styling.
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

        // Lower HTML presentational hints (`<table width cellpadding>`, `<td bgcolor align nowrap>`)
        // into inline declarations ahead of each element's style before cascading.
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
        // Set `dynamic_context` before cascading so `@`-rule gating, themed UA defaults, and
        // conditional inline declarations resolve for the target window.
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

        // Build derived node lists (window callbacks, datasets, focusable nodes, markers) in one pass.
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

    /// Second half of [`Self::create_from_compact_dom`]: runs the full cascade (author rules,
    /// UA defaults, inheritance, compact cache, generated-node text, pruning, hit-test tags,
    /// and `:backdrop`) on a DOM from [`Self::unstyled_from_compact_dom`] under current node states.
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

        // Retain the author stylesheet on the cache so runtime-inserted nodes can be styled later.
        self.css_property_cache.downcast_mut().retained_author_css = css;

        // Compute UA defaults and inherited values in `computed_values` for web/HTML rendering
        // consumers (`emit_css_from_cache`); the desktop path uses the compact cache below.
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
            .map_or_default(|c| c.prev_font_hashes.clone());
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

    /// Equivalent to [`Self::create_from_dom`] with a known window `context` (see [`Self::create_with_context`]).
    #[must_use]
    pub fn create_from_dom_with_context(
        dom: Dom,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
    ) -> Self {
        Self::create_from_dom_with_user_sheets(dom, context, &[])
    }

    /// Equivalent to [`Self::create_from_dom_with_context`] with unscoped user-origin stylesheets
    /// (`azul_css::rice`) appended after the DOM's own sheets.
    #[must_use]
    pub fn create_from_dom_with_user_sheets(
        dom: Dom,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        user_sheets: &[Css],
    ) -> Self {
        Self::create_from_dom_inheriting(dom, context, user_sheets, Vec::new())
    }

    /// Equivalent to [`Self::create_from_dom_with_user_sheets`] for a hosted DOM (such as a
    /// `VirtualView`), whose root inherits `inherited_from_host` from its parent on the first pass.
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

    /// Flattens `dom`, scopes node stylesheets, and merges `user_sheets` without running the
    /// cascade; pair with [`Self::cascade_at_rest`] or [`Self::cascade_reusing`].
    #[must_use]
    pub fn unstyled_from_dom_inheriting(
        dom: Dom,
        context: Option<azul_css::dynamic_selector::DynamicSelectorContext>,
        user_sheets: &[Css],
        inherited_from_host: Vec<(CssPropertyType, crate::prop_cache::CssPropertyWithOrigin)>,
    ) -> Self {
        use azul_css::css::Css;

        // Fast path for flat `DomBuilder::finish` DOMs: skip building and flattening a recursive tree.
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

        // Scope each node's inline CSS to its subtree before collecting (uses the same pre-order
        // IDs as `convert_dom_into_compact_dom`; requires `fixup_children_estimated()` first).
        dom.fixup_children_estimated();
        let mut next_scope_id = 0usize;
        scope_inline_css(&mut dom, &mut next_scope_id);

        // 1. Move scoped CSS objects out of the recursive `Dom` tree to avoid cloning per sheet.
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
            // Defer sorting until all appends complete; callers run `finalize_non_leaf_nodes()`.
        }
    }

    /// Rebuilds derived node-index lists (`nodes_with_window_callbacks`, `nodes_with_datasets`,
    /// `focusable_nodes`, `nodes_with_markers`) from `node_data` in a single pass.
    ///
    /// Call after mutating `node_data` in place (for example, setting a tab index or marker).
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

    /// Recomputes inherited CSS values and rebuilds the compact layout cache across the tree.
    ///
    /// Must be called after merging subtrees with `append_child()`, which concatenates property
    /// caches without propagating parent inheritance or updating compact entries.
    pub fn recompute_inheritance_and_compact_cache(&mut self) {
        cascade_trace(|| "compact cache REBUILT from css_props".to_string());
        // `_with_inheritance` propagates parent compact fields and populates `hot_flags`
        // (plain `build_compact_cache` leaves `HOT_FLAG_HAS_BACKGROUND` / `HAS_CLIP_PATH` zeroed).
        let prev_font_hashes: Vec<u64> = self
            .css_property_cache
            .downcast_mut()
            .compact_cache
            .as_ref()
            .map_or_default(|c| c.prev_font_hashes.clone());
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

    /// [`Self::recompute_inheritance_and_compact_cache`] after the values of `changed` moved and nothing
    /// else did: the rows of these nodes and of everything inside them, which inherits from them, are
    /// built again and every other row stays. (A pointer that comes onto a button starts its fade with
    /// an override of one node: the rows of a page of 2,700 nodes were built again for it.)
    ///
    /// The whole table where there is none for this tree, or where one is owed.
    fn recompute_compact_rows_inside(&mut self, changed: &[NodeId]) {
        if self.build_rows_inside(changed) {
            let cache = self.css_property_cache.downcast_mut();
            cache.cascade_epoch = cache.cascade_epoch.wrapping_add(1);
        }
    }

    /// The style rows of `nodes`, which a fade wrote its steps into, are what the cascade says again. (Nothing else
    /// moves: a node shows the value of its state, and that is where its fade ended.)
    pub fn hand_rows_back_to_the_cascade(&mut self, nodes: &[NodeId]) {
        if !nodes.is_empty() {
            let _in_part = self.build_rows_inside(nodes);
        }
    }

    /// Builds the rows of `changed` and of everything inside them again. `false`: it had to be the whole table, and
    /// the epoch of the cascade is moved already.
    fn build_rows_inside(&mut self, changed: &[NodeId]) -> bool {
        let count = self.node_data.as_ref().len();
        let cache = self.get_css_property_cache();
        let Some(kept) = cache
            .compact_cache
            .as_ref()
            .filter(|kept| kept.node_count() == count && !cache.composed_since_recompute)
        else {
            self.recompute_inheritance_and_compact_cache();
            return false;
        };
        let prev_font_hashes = kept.prev_font_hashes.clone();
        let hierarchy = self.node_hierarchy.as_container();
        let mut inside = vec![false; count];
        for node in changed.iter().filter(|node| node.index() < count) {
            let end = (node.index() + hierarchy.subtree_len(*node)).min(count - 1);
            inside[node.index()..=end].fill(true);
        }
        let states = self.node_states();
        let compact = self.get_css_property_cache().rebuild_compact_rows(
            self.node_data.as_container().internal,
            self.node_hierarchy.as_container().internal,
            &states,
            &prev_font_hashes,
            &inside,
        );
        self.css_property_cache.downcast_mut().compact_cache = Some(compact);
        true
    }

    /// Returns `true` if `append_child` merged subtrees since the last inheritance and compact-cache recompute.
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

    /// Re-runs the full cascade in place under current node states after a state change alters an
    /// inherited property (such as `.bar:hover { color: red }`).
    ///
    /// Necessary because completed cascades prune compact-encoded resting rows needed by
    /// inheritance; prefer [`Self::recascade_subtrees`] when the affected subtrees are known.
    pub fn recompute_inheritance_for_states(&mut self) {
        let css = self.get_css_property_cache().retained_author_css.clone();
        self.restyle(css);
        self.get_css_property_cache_mut().prune_compact_normal_props();
    }

    /// Re-cascades `roots` and their descendants under current node states while preserving all
    /// other nodes; falls back to an in-place full cascade when unsupported (e.g. >50% dirty or `var()`).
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

    /// Returns `true` if `node`'s subtree ends at the end of the arena (allowing O(1) last-child appends).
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

    /// Appends `child` as the last child of `parent` if `parent` is on the rightmost spine,
    /// returning `false` without modifying the DOM otherwise; `child` keeps its own cascade until restyled.
    ///
    /// Costs the depth of the tree and the size of `child`, not the size of this DOM: the parents by
    /// depth ([`Self::non_leaf_nodes`]) gain the entries of `child` and, if `parent` had no child
    /// before, `parent` itself, each at its place.
    pub fn append_under_rightmost(&mut self, parent: NodeId, child: Self) -> bool {
        if !self.is_on_rightmost_spine(parent) {
            return false;
        }
        let root = self.root.into_crate_internal().unwrap_or(NodeId::ZERO);
        let new_id = NodeId::new(self.node_data.as_ref().len());
        let root_last_before = self.node_hierarchy.as_container()[root].last_child_id();
        let parent_last_before = self.node_hierarchy.as_container()[parent].last_child_id();
        // The index of the new child is one past the one of the child before it.
        let index_in_parent = parent_last_before.map_or(0, |last| {
            self.cascade_info.as_ref()[last.index()]
                .index_in_parent
                .saturating_add(1)
        });
        let parent_depth = {
            let hierarchy = self.node_hierarchy.as_container();
            let mut depth = 0_usize;
            let mut at = parent;
            while let Some(up) = hierarchy[at].parent_id() {
                depth += 1;
                at = up;
            }
            depth
        };
        let table_before = self.non_leaf_nodes.len();
        // `append_child_with_index` hangs the child under the root; it then moves to
        // `parent`, which the spine puts right before it in document order.
        self.append_child_with_index(child, index_in_parent as usize);
        // The parents of the child came in with the depth they have under the root; the table is
        // sorted by depth only after the entries stand at theirs.
        let mut entering: Vec<ParentWithNodeDepth> = self.non_leaf_nodes.as_ref()[table_before..]
            .iter()
            .map(|entry| ParentWithNodeDepth {
                depth: entry.depth + parent_depth,
                node_id: entry.node_id,
            })
            .collect();
        self.non_leaf_nodes.truncate(table_before);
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
        cascade[new_id.index()].index_in_parent = index_in_parent;
        cascade[new_id.index()].is_last_child = true;
        if parent_last_before.is_none() {
            // The parent was a leaf.
            entering.push(ParentWithNodeDepth {
                depth: parent_depth,
                node_id: NodeHierarchyItemId::from_crate_internal(Some(parent)),
            });
        }
        for entry in entering {
            let at = self.non_leaf_nodes.as_ref().partition_point(|held| *held < entry);
            self.non_leaf_nodes.insert(at, entry);
        }
        true
    }

    /// The parents by depth of the tree as it stands: every node that has a child with its depth,
    /// by depth and, within a depth, in document order. In document order a parent comes before
    /// its children, so one pass gives every depth. What [`Self::append_under_rightmost`] keeps
    /// without building it again.
    #[must_use]
    pub fn non_leaf_nodes_from_hierarchy(&self) -> ParentWithNodeDepthVec {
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
        parents.into()
    }

    /// Inserts `node` as the last child of `parent` (or under the root, returning `false`, if
    /// `parent` is not on the rightmost spine) and cascades it.
    ///
    /// Only the nodes this adds are cascaded, and the sibling that stops being the last child when a
    /// rule reads `:last`. The rows of every other node stay as they are, so a batch of inserts costs
    /// what the inserts add and not the square of the DOM. A rule or a node the incremental cascade
    /// does not take (generated content, `var()`, more than half of the DOM named) falls back to the
    /// whole cascade.
    pub fn insert_runtime_child(&mut self, parent: NodeId, node: NodeData) -> bool {
        let mut dom = Dom::create_node(crate::dom::NodeType::Div);
        dom.root = node;
        let styled = Self::create(&mut dom, Css::empty());
        let root = self.root.into_crate_internal().unwrap_or(NodeId::ZERO);
        let new_id = NodeId::new(self.node_data.as_ref().len());
        let placed = self.is_on_rightmost_spine(parent);
        let parent = if placed { parent } else { root };
        let previous_last = self.node_hierarchy.as_container()[parent].last_child_id();
        // An append drops the compact cache because node ids shift. The nodes before the new ones
        // keep their ids, so their rows stay right and the new rows are added to them.
        let kept_compact = self.css_property_cache.downcast_mut().compact_cache.take();
        // The root is always on the spine.
        self.append_under_rightmost(parent, styled);
        self.extend_author_scopes_for_appended(new_id, parent);
        self.append_generated_nodes_of(new_id);
        if !self.cascade_appended(new_id, previous_last, kept_compact) {
            self.restyle_retained();
            self.recompute_inheritance_and_compact_cache();
        }
        placed
    }

    /// Cascades the nodes from `first_new` to the end of the arena, which an append added, over the
    /// compact cache `compact` the DOM had before it. Returns `false`, with the cascade of the old
    /// nodes untouched, when the whole cascade has to run.
    fn cascade_appended(
        &mut self,
        first_new: NodeId,
        previous_last: Option<NodeId>,
        compact: Option<azul_css::compact_cache::CompactLayoutCache>,
    ) -> bool {
        let count = self.node_data.as_ref().len();
        let first = first_new.index();
        let Some(mut compact) = compact else {
            return false;
        };
        if compact.node_count() != first || first >= count {
            return false;
        }
        let mut dirty = vec![false; count];
        for named in &mut dirty[first..] {
            *named = true;
        }
        // The sibling before is the last child no more: what a `:last` rule says of it, and of
        // what is below it, is read again.
        let reads_last = self
            .get_css_property_cache()
            .retained_author_css
            .rules()
            .any(|rule| crate::style::has_structural_pseudo(&rule.path));
        if let (true, Some(sibling)) = (reads_last, previous_last) {
            let end = (sibling.index()
                + self.node_hierarchy.as_container().subtree_len(sibling)
                + 1)
            .min(first);
            for named in &mut dirty[sibling.index()..end] {
                *named = true;
            }
        }
        compact.extend_with_defaults(count - first);
        let cache = self.css_property_cache.downcast_mut();
        cache.compact_cache = Some(compact);
        cache.composed_since_recompute = false;
        if self.restyle_changed_nodes(&dirty) {
            return true;
        }
        // The cascade refused: the cache goes back to what composing leaves, and the caller runs the
        // whole cascade.
        let cache = self.css_property_cache.downcast_mut();
        cache.compact_cache = None;
        cache.composed_since_recompute = true;
        false
    }

    /// Extends retained author-CSS `Root([start, end])` subtree scopes that contain `parent` to
    /// also cover `new_node` appended along the rightmost spine.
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

    /// Per-tick override channel: writes `user_overridden_properties` without recomputing
    /// inheritance, rebuilding the compact cache, or bumping `cascade_epoch`.
    ///
    /// Intended only for transition drivers that patch the display list directly each tick; use
    /// [`Self::restyle_user_property`] for general style overrides.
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

    /// Returns a per-node mask of nodes whose cascade can be affected by data changes on `changed`
    /// (each changed node, its descendants, and following siblings/subtrees when sibling combinators exist).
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

    /// Re-cascades only nodes marked in `dirty`, updating hit-test tags and `:backdrop` flags.
    ///
    /// Returns `false` without modifying styles if a full cascade ([`Self::restyle`]) is required.
    pub fn restyle_changed_nodes(&mut self, dirty: &[bool]) -> bool {
        self.restyle_changed_nodes_moving(dirty, &[])
    }

    /// Variant of [`Self::restyle_changed_nodes`] that refreshes compact entries in place for nodes
    /// in `moved_in_place` without re-running their cascade rows.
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

    /// Cascades a DOM produced by [`Self::unstyled_from_dom_inheriting`] while reusing cascade rows
    /// from `old` for nodes paired via `old_of_new` whose styling inputs are unchanged.
    ///
    /// Returns `None` without modifying styles when reuse is ineligible (caller falls back to
    /// [`Self::cascade_at_rest`]); otherwise returns an `unchanged[n]` mask. Nodes in
    /// `own_style_moved_in_place` keep their rows with refreshed compact entries, and remaining
    /// nodes are re-cascaded via [`CssPropertyCache::recascade_nodes`].
    ///
    /// A node `n` reuses rows from `o = old_of_new[n]` when its node fields (`NodeField::reads_alike`),
    /// attached sheet hash (`new_sheets` vs. `old_sheets`), and pseudo-state match `o`, its parent
    /// (and, if sibling/child-index selectors exist, previous sibling and `CascadeInfo`) also reuse
    /// matching predecessors, and `o` carries no runtime user overrides or drag state under an alike
    /// window context (equal, or different only in what no node of `old` reads: the safe area and
    /// the keyboard where no `env()` reads them, a resize across no breakpoint), the same host
    /// inheritance, and non-`var()` rules.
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
                || !old_cache.context_is_alike_to(cache)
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
            // Reuse ineligible: restore the retained sheet for a full cascade.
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
        // Unchanged: keeps both cascade rows and own style from the old node.
        for (unchanged, moved) in kept.iter_mut().zip(&moved) {
            *unchanged = *unchanged && !*moved;
        }
        Some(kept)
    }

    /// Returns `true` if `old` and `new` differ only in inline inset, `transform`, or `opacity`
    /// values (`crate::diff::inline_style_moved_in_place`) without presentational hints or CSS-wide keywords.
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
        // An empty sheet still needs the cascade variable pass if nodes define or reference `var()`.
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
        // Generate hit-test tag IDs after inheritance and compact-cache recompute so display and
        // overflow reads see current values; `states` preserves active pseudo-state selectors.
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

        // (Before the rows, which are built for the states of the nodes.)
        self.sync_backdrop_state();
        self.recascade_ua_inheritance_and_compact();
        // `content` and the counters may have moved with the cascade.
        self.refill_generated_text();
        // The new sheet may add or drop `:backdrop` rules.
        self.sync_backdrop_state();
    }

    /// Updates [`CssPropertyCache::inherited_from_host`] and re-runs the cascade if the inherited
    /// host values changed (such as for a hosted `VirtualView` DOM); returns `false` if unchanged.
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

    /// Synchronizes per-node `:backdrop` flags from `DynamicSelectorContext::window_focused` on
    /// nodes that declare or inherit `:backdrop` styles. Whether a flag changed.
    pub fn sync_backdrop_state(&mut self) -> bool {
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
        let mut changed = false;
        for (i, backdrop) in flags.into_iter().enumerate() {
            if let Some(styled) = self.styled_nodes.as_container_mut().get_mut(NodeId::new(i)) {
                changed |= styled.styled_node_state.backdrop != backdrop;
                styled.styled_node_state.backdrop = backdrop;
            }
        }
        changed
    }

    /// Re-runs the context-dependent cascade tail (UA defaults, inheritance, compact cache,
    /// resolved font sizes, hit-test tags) without re-matching author selectors (used on theme changes).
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

        // Drop and rebuild the compact cache via `_with_inheritance` (populating `hot_flags`) and
        // invalidate cached resolved font sizes so layout-hot properties reflect the restyle.
        let prev_font_hashes: Vec<u64> = self
            .css_property_cache
            .downcast_mut()
            .compact_cache
            .as_ref()
            .map_or_default(|c| c.prev_font_hashes.clone());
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

    /// Returns the total number of nodes in this `StyledDom`.
    ///
    /// # Returns
    ///
    /// Computed `usize` result (for example `0` or `1`).
    #[inline]
    #[must_use]
    pub const fn node_count(&self) -> usize {
        self.node_data.len()
    }

    /// The node an event bubbles to from `node` inside THIS dom: its parent - except that the path
    /// ENDS at a popup `<transient-window>` (`dock="popup"`): a press, a key or a focus inside what
    /// it shows stays inside it. As an OS window of its own, the window boundary did that: what
    /// happened in a popup never reached the nodes around the control that opened it, and the
    /// widgets (a dialog's keys, a dropdown's rows) are written against that. On a window with one
    /// surface the same node is shown inside the page and the boundary is this.
    #[must_use]
    pub fn event_parent_of(&self, node: NodeId) -> Option<NodeId> {
        if let Some(crate::dom::NodeType::TransientWindow(config)) = self
            .node_data
            .as_container()
            .get(node)
            .map(NodeData::get_node_type)
        {
            if config.dock == crate::transient::TransientDock::Popup {
                return None;
            }
        }
        self.node_hierarchy
            .as_container()
            .get(node)
            .and_then(NodeHierarchyItem::parent_id)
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

    /// Sets `:focus-within` on `focused`, its ancestors, and their parts without restyling.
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

    /// Re-runs the cascade if any stylesheet rule matches a raised pseudo-state left of its
    /// subject (e.g. `.btn:hover .ink`), returning `true` if the cascade ran.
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

    /// Returns `true` if any node has a raised state that changes an inherited value for its descendants.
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

    /// Applies raised pseudo-states to a DOM cascaded at rest, running either a full cascade or
    /// subtree inheritance updates as needed.
    pub fn let_raised_states_in(&mut self) {
        if self.restyle_for_raised_states() {
            return;
        }
        // Re-cascade only the subtrees of nodes whose raised state modifies an inherited property.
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
        let old_chain = lost.map_or_default(|n| self.self_and_ancestors(n));
        let new_chain = gained
            .map_or_default(|n| self.self_and_ancestors(n));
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

    /// Cascades the subtrees of the nodes whose state change (`result`) moved a value that is inherited: the icon in a
    /// button that takes another colour.
    fn hand_down(&mut self, result: &RestyleResult) {
        let handed_down: Vec<NodeId> = result
            .changed_nodes
            .iter()
            .filter(|(_, changes)| changes.iter().any(|c| c.current_prop.get_type().is_inheritable()))
            .map(|(node, _)| *node)
            .collect();
        if !handed_down.is_empty() {
            self.recascade_subtrees(&handed_down);
        }
    }

    /// Updates `:focus-visible` on `node` after a focus change and returns the resulting property changes.
    #[must_use]
    pub fn restyle_on_focus_visibility(&mut self, node: NodeId, visible: bool) -> RestyleResult {
        let mut result = RestyleResult {
            gpu_only_changes: true,
            ..RestyleResult::default()
        };
        let changes = self.restyle_nodes_focus_visible(&[node], visible);
        result.take_in(changes);
        self.hand_down(&result);
        result
    }

    /// `node` takes or drops a state of the drag, as [`Self::restyle_on_state_change`] does it for the pointer and the focus.
    #[must_use]
    pub fn restyle_on_drag_state(&mut self, node: NodeId, state: DragPseudoClass, on: bool) -> RestyleResult {
        let changes = match state {
            DragPseudoClass::Dragging => self.restyle_nodes_state(
                &[node],
                on,
                |node_state, val| node_state.dragging = val,
                azul_css::dynamic_selector::PseudoStateType::Dragging,
            ),
            DragPseudoClass::DragOver => self.restyle_nodes_state(
                &[node],
                on,
                |node_state, val| node_state.drag_over = val,
                azul_css::dynamic_selector::PseudoStateType::DragOver,
            ),
        };
        let mut result = RestyleResult {
            gpu_only_changes: true,
            ..RestyleResult::default()
        };
        result.take_in(changes);
        self.hand_down(&result);
        result
    }

    /// Toggles `:seat-focus` on `nodes` and returns the resulting property changes.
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
        if let Some(old) = lost {
            let changes = self.restyle_nodes_seat_focus(&[old], false);
            result.take_in(changes);
        }
        if let Some(new) = gained {
            let changes = self.restyle_nodes_seat_focus(&[new], true);
            result.take_in(changes);
        }
        self.hand_down(&result);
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
        // Filter out stale NodeIds outside `node_data` bounds to keep downstream zips aligned.
        let node_count = self.node_count();
        let nodes: Vec<NodeId> = nodes
            .iter()
            .copied()
            .filter(|nid| nid.index() < node_count)
            .collect();
        // A node's parts change state with it, as `::before` / `::after` do.
        let mut nodes = self.with_parts(nodes);
        if !new_state_value {
            // Propagate held hover/active states along part-of-parent chains until fixed point.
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

    /// Restyles nodes affected by rules that match `changed`'s state left of the subject (e.g.
    /// `.btn:hover .ink`), merging property diffs into `out`.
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

        // 1. Process focus changes
        if let Some(focus) = focus_changes {
            if let Some(old) = focus.lost_focus {
                // A node that loses focus loses its seen focus with it.
                let changes = self.restyle_nodes_focus_visible(&[old], false);
                result.take_in(changes);
                let changes = self.restyle_nodes_focus(&[old], false);
                result.take_in(changes);
            }
            if let Some(new) = focus.gained_focus {
                let changes = self.restyle_nodes_focus(&[new], true);
                result.take_in(changes);
            }
        }
        // `:focus-within` follows the focus up the tree: the chain the focus
        // left drops it, the chain it entered takes it, and the ancestors
        // both share keep it without a restyle.
        if let Some((lost, gained)) = within {
            let (dropped, taken) = self.focus_within_change(lost, gained);
            if !dropped.is_empty() {
                let changes = self.restyle_nodes_focus_within(&dropped, false);
                result.take_in(changes);
            }
            if !taken.is_empty() {
                let changes = self.restyle_nodes_focus_within(&taken, true);
                result.take_in(changes);
            }
        }

        // 2. Process hover changes
        if let Some(hover) = hover_changes {
            if !hover.left_nodes.is_empty() {
                let changes = self.restyle_nodes_hover(&hover.left_nodes, false);
                result.take_in(changes);
            }
            if !hover.entered_nodes.is_empty() {
                let changes = self.restyle_nodes_hover(&hover.entered_nodes, true);
                result.take_in(changes);
            }
        }

        // 3. Process active changes
        if let Some(active) = active_changes {
            if !active.deactivated.is_empty() {
                let changes = self.restyle_nodes_active(&active.deactivated, false);
                result.take_in(changes);
            }
            if !active.activated.is_empty() {
                let changes = self.restyle_nodes_active(&active.activated, true);
                result.take_in(changes);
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

        self.hand_down(&result);

        result
    }

    /// Applies a focus change where `:focus-within` updates (`within`) differ from `:focus`
    /// (such as on a `VirtualView` host node).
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
    /// Passing a property whose value is `Initial` removes any override for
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

    /// Batch variant of [`Self::restyle_user_property`], applying `(node, property)` overrides in
    /// order and rebuilding derived cascade tables once at the end.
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

        // Bring the compact cache and inheritance tables up to date after overrides, whatever they
        // set: layout getters and display-list presence bits (e.g. `has_background`, `opacity`,
        // border radii) read the compact cache before `user_overridden_properties`, and font
        // resolution plus inherited paint properties (such as `color`) rely on the rebuilt tables.
        let changed: Vec<NodeId> = overrides.iter().map(|(node_id, _)| *node_id).collect();
        self.recompute_compact_rows_inside(&changed);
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

    /// Says what size this document is laid out in: the window's page, or the box of the view that
    /// hosts it. A `font-size` in `vw`, `vh`, `vmin` or `vmax` is computed against it.
    ///
    /// Answers the nodes whose text has another size now, each with everything below it (an `em`
    /// a line height or a letter spacing was measured in is handed down as a length): the layout
    /// pass that follows owes them a new box. A document that has no such size pays one look at
    /// a flag.
    ///
    /// The size of an axis that has none (`f32::MAX`, infinity) is no size to measure by: it
    /// changes nothing.
    pub fn set_document_size(&mut self, size: crate::geom::LogicalSize) -> Vec<NodeId> {
        /// Wider and taller than any document: from here on a caller means "no bound".
        const NO_BOUND: f32 = 1.0e9;
        if !(size.width < NO_BOUND && size.height < NO_BOUND) {
            return Vec::new();
        }
        let cache = self.get_css_property_cache_mut();
        if cache.document_size == Some(size) {
            return Vec::new();
        }
        cache.document_size = Some(size);
        if !cache.has_viewport_font_sizes() {
            return Vec::new();
        }
        // The lists and rows kept for the cascade before show the old sizes.
        cache.cascade_epoch = cache.cascade_epoch.wrapping_add(1);
        let sizes_before = self.compact_font_sizes();
        self.recascade_ua_inheritance_and_compact();
        // (The cascade may hand a `:backdrop` value to more nodes.)
        self.sync_backdrop_state();
        let sizes_now = self.compact_font_sizes();

        let hierarchy = self.node_hierarchy.as_ref();
        let mut resized = vec![false; hierarchy.len()];
        for (node, item) in hierarchy.iter().enumerate() {
            // Pre-order: a parent is decided before its children.
            let above = item
                .parent_id()
                .is_some_and(|parent| resized.get(parent.index()).copied().unwrap_or(false));
            resized[node] = above || sizes_before.get(node) != sizes_now.get(node);
        }
        resized
            .iter()
            .enumerate()
            .filter(|(_, resized)| **resized)
            .map(|(node, _)| NodeId::new(node))
            .collect()
    }

    /// Every node's font size as its compact row holds it: in the state the node is in.
    fn compact_font_sizes(&self) -> Vec<u32> {
        self.get_css_property_cache()
            .compact_cache
            .as_ref()
            .map_or_default(|cc| cc.tier2_dims.iter().map(|dims| dims.font_size).collect())
    }

    /// Updates the window's [`DynamicSelectorContext`] (viewport, theme, OS, media type) and
    /// re-runs the dependent cascade stages when the context changes.
    ///
    /// - Re-runs the author cascade if the retained stylesheet has conditional `@`-rules or `env()`.
    /// - Otherwise re-runs [`Self::recascade_ua_inheritance_and_compact`] if the theme changed or
    ///   any node has dynamic inline conditions (`has_dynamic_conditions`).
    pub fn set_dynamic_selector_context(
        &mut self,
        context: azul_css::dynamic_selector::DynamicSelectorContext,
    ) {
        // Treat an initial `None` context as a theme flip so themed UA defaults and conditional
        // declarations are evaluated against the new window context.
        let theme_changed;
        let activation_changed;
        // A resize that flips no condition, or a change of the environment that no declaration
        // reads: every condition answers as it did, so the cascade would select what it selected
        // (`vw` / `%` lengths are layout's, resolved against the new size there; `env()` values
        // are read by the nodes the cascade noted, which are none here).
        let unflipped_resize = {
            let cache = self.get_css_property_cache();
            cache.dynamic_context.is_some() && !cache.context_moves_the_cascade(&context)
        };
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
            // Always advance the cascade generation on context change because the DL cache keys on it.
            cache.cascade_epoch = cache.cascade_epoch.wrapping_add(1);
        }
        if unflipped_resize {
            return;
        }
        // Re-run the author cascade when conditional `@`-rules or `env()` values may have changed,
        // since rule selection and `env()` resolution are baked during restyle.
        let author_conditional = self
            .get_css_property_cache()
            .retained_author_css
            .rules
            .as_ref()
            .iter()
            .any(azul_css::css::CssRuleBlock::depends_on_dynamic_context);
        // Custom properties and node-level `env()` need the author cascade variable pass even if
        // the author stylesheet is empty.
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
        // Sync `:backdrop` from `dynamic_context.window_focused` without re-running earlier stages. FIRST: the rows are
        // built for the states of the nodes. The ink of a title that came back to the front was built for the window
        // behind, and stayed grey until the next build of all rows.
        let needs_recascade = self.sync_backdrop_state()
            || theme_changed
            || self
                .get_css_property_cache()
                .compact_cache
                .as_ref()
                .is_none_or(|cc| cc.has_dynamic_conditions);
        if needs_recascade {
            self.recascade_ua_inheritance_and_compact();
            // (The cascade may hand a `:backdrop` value to more nodes.)
            self.sync_backdrop_state();
        }
    }

    /// Returns `true` if applying `context` could alter cascade selection.
    ///
    /// See [`CssPropertyCache::context_moves_the_cascade`]. `set_dynamic_selector_context` still
    /// advances the cascade generation on a resize that moves nothing, for display-list cache keying.
    #[must_use]
    pub fn context_moves_the_cascade(
        &self,
        context: &azul_css::dynamic_selector::DynamicSelectorContext,
    ) -> bool {
        self.get_css_property_cache().context_moves_the_cascade(context)
    }

    /// Returns sorted, deduplicated viewport width and height breakpoints (logical px), or `None`
    /// if no compact cache has been built yet ([`CssPropertyCache::viewport_breakpoints`]).
    #[must_use]
    pub fn viewport_breakpoints(&self) -> Option<(Vec<f32>, Vec<f32>)> {
        self.get_css_property_cache().viewport_breakpoints()
    }

    /// Migrates runtime CSS overrides (`user_overridden_properties`) from `old_cache` onto this
    /// DOM along `node_moves`, rebuilding the compact cache if any overrides moved.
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

    /// Reconstructs a plain [`Dom`](crate::dom::Dom) from the subtree at `root` (or the DOM root if
    /// `None`), cloning each node's [`NodeData`](crate::dom::NodeData) and re-attaching
    /// `retained_author_css` to the returned root.
    ///
    /// For non-root subtrees, selectors depending on cut-off ancestors or sibling indices may not
    /// match identically when re-styled; pass the full `StyledDom` when exact parity is required.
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
                // Come back to `node` for the sibling after `child`,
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
                close_tag_vec.sort_by_key(|a| core::cmp::Reverse(a.1)); // sort by depth descending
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

    /// Replaces this `StyledDom` with default and returns the old value.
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

        // Move `style` and `extra` out via `copy_special_moving_complex` before cloning the rest
        // of `NodeData` so derived `Clone` on complex `CssProperty` / `NodeDataExt` fields is bypassed
        // (avoids web-backend clone mis-lifting; safe because `dom` is consumed here).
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
            // Recurse before advancing to the next sibling.
            convert_dom_into_compact_dom_internal(
                child_dom,
                node_hierarchy,
                node_data,
                child_node_id,
                child_node,
                cur_node_id,
            );
        }

        // Overwrite `last_child` with the actual last direct child tracked by `previous_sibling_id`
        // (the initial estimate pointed to the deepest subtree descendant rather than direct child).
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

/// Scopes each node's inline CSS rules to its subtree (`[flat_id, flat_id + estimated_total_children]`)
/// using the same pre-order traversal as `convert_dom_into_compact_dom` (requires `fixup_children_estimated()`).
fn scope_inline_css(dom: &mut Dom, next_id: &mut usize) {
    let start = *next_id;
    let end = start + dom.estimated_total_children;
    for css in dom.css.as_mut().iter_mut() {
        for rule in css.rules.as_mut().iter_mut() {
            // Node-local scope for `INLINE` bare declarations; subtree scope for `AUTHOR`/`UA` stylesheets.
            let node_only = rule.priority >= azul_css::css::rule_priority::INLINE;
            rule.path.push_front_scope_for(start, end, node_only);
        }
    }
    *next_id += 1;
    for child in dom.children.as_mut().iter_mut() {
        scope_inline_css(child, next_id);
    }
}

/// Moves all CSS objects out of a `Dom` tree into `out` in depth-first post-order (matching
/// [`collect_css_from_dom`]), leaving nodes without CSS; returns the number of nodes visited.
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

// DOM traversal for multi-node selection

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

/// Returns `true` if `old` and `new` have identical tree structure, retained author CSS, node states,
/// and layout-relevant node fields (`crate::layout_inputs::NodeField`).
///
/// Image callbacks are compared by function pointer and `RefAny` type ID rather than heap pointer.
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

    // Compare all layout-relevant fields (`NodeField::reads_alike`); carried values are applied separately.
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

    // Compare retained author CSS (includes scoped node stylesheets; scopes agree since hierarchies match).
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
    /// Thread-local count of compact-cache and inheritance rebuilds ([`compact_cache_rebuilds_on_this_thread`]).
    static COMPACT_CACHE_REBUILDS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Count one build of a DOM's compact cache (the compact builder calls it).
pub(crate) fn count_compact_cache_rebuild() {
    #[cfg(feature = "std")]
    COMPACT_CACHE_REBUILDS.with(|n| n.set(n.get() + 1));
}

/// Returns how many compact-cache and inheritance rebuilds occurred on the current thread (always `0` without `std`).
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

/// Returns how many nodes were cascaded on the current thread (always `0` without `std`).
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

/// Tests for node lists derived from node data.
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

    /// Verifies `create`, `append_child`, and `rebuild_derived_node_lists` maintain identical focusable and marker node lists.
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
