//! DOM tree reconciliation and incremental change detection.
//!
//! - [`reconcile_dom`] matches old and new nodes (explicit keys, CSS IDs, subtree hashes,
//!   bottom-up child identity, structural keys, and parent-gated content/structural hashes) to
//!   emit `Mount`, `Unmount`, `Resize`, and `Update` events.
//! - [`NodeDataFingerprint`], [`DomFingerprints`], and [`ChangeAccumulator`] classify layout,
//!   paint, and text-only rebuild changes and transfer retained state (`transfer_states`).

use alloc::{
    collections::{BTreeMap, VecDeque},
    string::{String, ToString},
    vec::Vec,
};
use core::hash::Hash;

use azul_css::props::property::{CssPropertyType, RelayoutScope};

use crate::{
    dom::{AttributeType, DomId, DomNodeHash, DomNodeId, IdOrClass, NodeData, NodeType},
    events::{
        ComponentEventFilter, EventData, EventFilter, EventPhase, EventSource, EventType,
        LifecycleEventData, LifecycleReason, SyntheticEvent,
    },
    geom::LogicalRect,
    id::NodeId,
    refany::RefAny,
    styled_dom::{
        ChangedCssProperty, NodeHierarchyItem, NodeHierarchyItemId, RestyleResult, StyledNodeState,
    },
    task::Instant,
    OrderedMap,
};

// NodeChangeSet: granular per-node change flags

/// Bit flags describing per-node changes between the old and new DOM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NodeChangeSet {
    pub bits: u32,
}

impl NodeChangeSet {
    // Layout-affecting changes (require relayout and repaint)

    /// Node type changed entirely (e.g., Text -> Image).
    pub const NODE_TYPE_CHANGED: u32 = 0b0000_0000_0000_0001;
    /// Text content changed (for Text nodes).
    pub const TEXT_CONTENT: u32 = 0b0000_0000_0000_0010;
    /// CSS IDs or classes changed (may cause restyle -> relayout).
    pub const IDS_AND_CLASSES: u32 = 0b0000_0000_0000_0100;
    /// Inline CSS properties changed that affect layout.
    pub const INLINE_STYLE_LAYOUT: u32 = 0b0000_0000_0000_1000;
    /// Children added, removed, or reordered.
    pub const CHILDREN_CHANGED: u32 = 0b0000_0000_0001_0000;
    /// Image source changed (may affect intrinsic size).
    pub const IMAGE_CHANGED: u32 = 0b0000_0000_0010_0000;
    /// Contenteditable flag changed.
    pub const CONTENTEDITABLE: u32 = 0b0000_0000_0100_0000;
    /// Tab index changed.
    pub const TAB_INDEX: u32 = 0b0000_0000_1000_0000;

    // Paint-only changes (no relayout required)

    /// Inline CSS properties changed that affect paint only.
    pub const INLINE_STYLE_PAINT: u32 = 0b0000_0001_0000_0000;
    /// Only inline inset values (`top`, `right`, `bottom`, `left` via
    /// [`NodeDataFingerprint::inline_inset_hash`]) changed; declared inset properties match.
    ///
    /// Included in [`Self::AFFECTS_LAYOUT`] (sizes can depend on `left`/`right` with `auto`
    /// width) while kept distinct from [`Self::INLINE_STYLE_LAYOUT`] so placement-only passes
    /// can skip interior relayout.
    pub const INLINE_STYLE_INSETS: u32 = 0b0100_0000_0000_0000_0000;
    /// Styled node state changed (hover, active, focus, etc.).
    pub const STYLED_STATE: u32 = 0b0000_0010_0000_0000;

    // Changes affecting neither layout nor paint

    /// Callbacks changed (new `RefAny`, different event handlers).
    pub const CALLBACKS: u32 = 0b0000_0100_0000_0000;
    /// Dataset changed.
    pub const DATASET: u32 = 0b0000_1000_0000_0000;
    /// Accessibility info changed.
    pub const ACCESSIBILITY: u32 = 0b0001_0000_0000_0000;
    /// Node hit-test target status changed (event handler, tab stop, or context menu added or
    /// removed; [`crate::layout_inputs::HitTestInputs`]); triggers display-list repaint only.
    pub const HIT_TEST_TARGET: u32 = 0b0010_0000_0000_0000_0000;

    // Subtree-wide changes

    /// Custom-property (`--name`) definition in the node's own style changed; affects every
    /// descendant reading it via `var()` (including layout properties).
    pub const CUSTOM_PROPERTIES: u32 = 0b0010_0000_0000_0000;
    /// Node `lang` attribute changed, affecting inherited content language and `hyphens: auto`
    /// line breaking across descendant inline formatting contexts.
    pub const CONTENT_LANGUAGE: u32 = 0b0100_0000_0000_0000;
    /// Descendant-read node input changed ([`crate::layout_inputs::LayoutReach::Descendants`],
    /// such as `align`, SVG `<g>` `transform`/stroke, or `<svg>` `viewBox`); relayouts descendants.
    pub const DESCENDANT_INPUTS: u32 = 0b0001_0000_0000_0000_0000;

    // Node-local box input changes

    /// Node-local layout/paint input changed ([`crate::layout_inputs::LayoutReach::OwnBox`],
    /// such as table cell span, SVG text position, or shape geometry).
    pub const OWN_BOX_INPUTS: u32 = 0b1000_0000_0000_0000;

    // Composite masks

    /// Any change that requires a layout pass.
    pub const AFFECTS_LAYOUT: u32 = Self::NODE_TYPE_CHANGED
        | Self::TEXT_CONTENT
        | Self::IDS_AND_CLASSES
        | Self::INLINE_STYLE_LAYOUT
        | Self::INLINE_STYLE_INSETS
        | Self::CHILDREN_CHANGED
        | Self::IMAGE_CHANGED
        | Self::CONTENTEDITABLE
        | Self::CUSTOM_PROPERTIES
        | Self::CONTENT_LANGUAGE
        | Self::OWN_BOX_INPUTS
        | Self::DESCENDANT_INPUTS;

    /// Any change that requires a paint/display-list update (but not layout).
    /// (`CUSTOM_PROPERTIES` is a layout change: a relayout repaints anyway,
    /// and the two masks stay disjoint.)
    pub const AFFECTS_PAINT: u32 = Self::INLINE_STYLE_PAINT | Self::STYLED_STATE;

    #[must_use]
    pub const fn empty() -> Self {
        Self { bits: 0 }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.bits == 0
    }

    #[must_use]
    pub const fn contains(&self, flag: u32) -> bool {
        (self.bits & flag) == flag
    }

    #[must_use]
    pub const fn intersects(&self, mask: u32) -> bool {
        (self.bits & mask) != 0
    }

    pub const fn insert(&mut self, flag: u32) {
        self.bits |= flag;
    }

    /// Returns true if no visual change occurred (only callbacks/dataset/a11y).
    #[must_use]
    pub const fn is_visually_unchanged(&self) -> bool {
        !self.intersects(Self::AFFECTS_LAYOUT) && !self.intersects(Self::AFFECTS_PAINT)
    }

    /// Returns true if layout is needed.
    #[must_use]
    pub const fn needs_layout(&self) -> bool {
        self.intersects(Self::AFFECTS_LAYOUT)
    }

    /// Returns true if paint is needed (but not necessarily layout).
    #[must_use]
    pub const fn needs_paint(&self) -> bool {
        self.intersects(Self::AFFECTS_PAINT)
    }
}

impl core::ops::BitOrAssign for NodeChangeSet {
    fn bitor_assign(&mut self, rhs: Self) {
        self.bits |= rhs.bits;
    }
}

impl core::ops::BitOr for NodeChangeSet {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self {
            bits: self.bits | rhs.bits,
        }
    }
}

/// Extended diff result that includes per-node change information.
#[derive(Debug, Clone, Default)]
pub struct ExtendedDiffResult {
    /// Original diff result (lifecycle events + node moves).
    pub diff: DiffResult,
    /// Per-node change report for matched (moved) nodes.
    /// Each entry: (`old_node_id`, `new_node_id`, `what_changed`).
    /// Only contains entries for nodes that were matched.
    pub node_changes: Vec<(NodeId, NodeId, NodeChangeSet)>,
}

/// The declarations of a node's own style that are not static properties:
/// its `var()` / `env()` references and its custom-property definitions,
/// each with its rule's conditions, in declaration order.
#[allow(clippy::type_complexity)] // two parallel (declaration, conditions) lists
fn non_static_declarations(
    node: &NodeData,
) -> (
    Vec<(
        &azul_css::css::DynamicCssProperty,
        &azul_css::dynamic_selector::DynamicSelectorVec,
    )>,
    Vec<(
        &azul_css::css::CssCustomProperty,
        &azul_css::dynamic_selector::DynamicSelectorVec,
    )>,
) {
    use azul_css::css::CssDeclaration;
    let mut refs = Vec::new();
    let mut defs = Vec::new();
    for rule in node.style.rules.as_ref() {
        for d in rule.declarations.as_ref() {
            match d {
                CssDeclaration::Static(_) => {}
                CssDeclaration::Dynamic(r) => refs.push((r, &rule.conditions)),
                CssDeclaration::CustomProperty(c) => defs.push((c, &rule.conditions)),
            }
        }
    }
    (refs, defs)
}

/// Hashes a node's inline style declarations (including `var()` references and `--name`
/// definitions) along with each rule's condition count.
pub(crate) fn hash_inline_style<H: core::hash::Hasher>(style: &azul_css::css::Css, h: &mut H) {
    use azul_css::css::CssDeclaration;
    for rule in style.rules.as_ref() {
        // The conditions are part of the style: the same declaration for
        // `:hover` and for `:focus` is another style.
        rule.conditions.as_slice().hash(h);
        for d in rule.declarations.as_ref() {
            match d {
                CssDeclaration::Static(p) => p.hash(h),
                other => other.hash(h),
            }
        }
    }
}

/// How far a change of ONE static declaration of a node's own style reaches, for the node's
/// change fingerprint ([`NodeDataFingerprint`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineReach {
    /// The node's layout may depend on it: everything that is neither of the two below.
    Layout,
    /// An inset (`top`, `right`, `bottom`, `left`): where a positioned box is placed.
    Inset,
    /// Exact `transform` (with at least one function) or `opacity` value bound live in the
    /// display list; transform presence stays in [`InlineReach::Layout`] as a containing block.
    GpuValue,
}

fn inline_reach(property: &azul_css::props::property::CssProperty) -> InlineReach {
    use azul_css::props::property::{CssProperty, CssPropertyType};
    match property {
        CssProperty::Transform(value)
            if value
                .get_property()
                .is_some_and(|functions| !functions.is_empty()) =>
        {
            InlineReach::GpuValue
        }
        CssProperty::Opacity(value) if value.get_property().is_some() => InlineReach::GpuValue,
        other => match other.get_type() {
            CssPropertyType::Top
            | CssPropertyType::Right
            | CssPropertyType::Bottom
            | CssPropertyType::Left => InlineReach::Inset,
            _ => InlineReach::Layout,
        },
    }
}

/// Hashes a node's inline style into three [`InlineReach`] buckets: `(layout, inset_values, gpu_values)`.
///
/// Inset and transform/opacity declarations still contribute their property type, rule conditions,
/// and declaration order to the first hash (excluding only their values) so structural or cascade
/// changes still trigger layout.
fn hash_inline_style_by_reach(style: &azul_css::css::Css) -> (u64, u64, u64) {
    use azul_css::css::CssDeclaration;
    use core::hash::Hasher;

    let mut rest = crate::hash::FastHasher::new();
    let mut insets = crate::hash::FastHasher::new();
    let mut gpu_values = crate::hash::FastHasher::new();
    for rule in style.rules.as_ref() {
        // The conditions are part of the style: the same declaration for
        // `:hover` and for `:focus` is another style.
        rule.conditions.as_slice().hash(&mut rest);
        for d in rule.declarations.as_ref() {
            match d {
                CssDeclaration::Static(p) => match inline_reach(p) {
                    InlineReach::Layout => p.hash(&mut rest),
                    InlineReach::Inset => {
                        p.get_type().hash(&mut rest);
                        rule.conditions.as_slice().hash(&mut insets);
                        p.hash(&mut insets);
                    }
                    InlineReach::GpuValue => {
                        p.get_type().hash(&mut rest);
                        rule.conditions.as_slice().hash(&mut gpu_values);
                        p.hash(&mut gpu_values);
                    }
                },
                other => other.hash(&mut rest),
            }
        }
    }
    (rest.finish(), insets.finish(), gpu_values.finish())
}

/// Returns `true` if two matched nodes' inline styles differ only in inset values
/// ([`NodeChangeSet::INLINE_STYLE_INSETS`]) and/or exact `transform`/`opacity` values.
///
/// The exact values are [`NodeChangeSet::INLINE_STYLE_PAINT`]; layout-affecting declarations or
/// conditions must not differ.
#[must_use]
pub fn inline_style_moved_in_place(old: &NodeData, new: &NodeData) -> bool {
    let (old_rest, old_insets, old_gpu_values) = hash_inline_style_by_reach(&old.style);
    let (new_rest, new_insets, new_gpu_values) = hash_inline_style_by_reach(&new.style);
    old_rest == new_rest && (old_insets != new_insets || old_gpu_values != new_gpu_values)
}

/// Compare two matched `NodeData` instances field-by-field and return
/// a `NodeChangeSet` describing what changed.
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose parser/builder/dispatch (one branch per input variant)
#[must_use]
pub fn compute_node_changes(
    old_node: &NodeData,
    new_node: &NodeData,
    old_styled_state: Option<&StyledNodeState>,
    new_styled_state: Option<&StyledNodeState>,
) -> NodeChangeSet {
    let mut changes = NodeChangeSet::empty();

    // 1. Node type discriminant
    if core::mem::discriminant(old_node.get_node_type())
        != core::mem::discriminant(new_node.get_node_type())
    {
        changes.insert(NodeChangeSet::NODE_TYPE_CHANGED);
        return changes; // everything else is irrelevant
    }

    // 2. Content-specific comparison (same discriminant)
    match (old_node.get_node_type(), new_node.get_node_type()) {
        (NodeType::Text(old_text), NodeType::Text(new_text)) => {
            if old_text.as_str() != new_text.as_str() {
                changes.insert(NodeChangeSet::TEXT_CONTENT);
            }
        }
        (NodeType::Image(old_img), NodeType::Image(new_img)) => {
            // Use Hash-based comparison (pointer identity for decoded images,
            // callback identity for callback images)
            use core::hash::Hasher;
            let hash_img = |img: &crate::resources::ImageRef| -> u64 {
                let mut h = crate::hash::DefaultHasher::new();
                img.hash(&mut h);
                h.finish()
            };
            if hash_img(old_img) != hash_img(new_img) {
                changes.insert(NodeChangeSet::IMAGE_CHANGED);
            }
        }
        _ => {} // Same non-content type → no content change
    }

    // 3. Layout-read attribute and SVG inputs (IDs/classes, `lang`, own box, descendant inputs),
    // hashed identically to `LayoutInputHashes`.
    {
        use crate::layout_inputs::{reads_alike, LayoutReach};
        for (reach, flag) in [
            (LayoutReach::Selectors, NodeChangeSet::IDS_AND_CLASSES),
            (LayoutReach::Lines, NodeChangeSet::CONTENT_LANGUAGE),
            (LayoutReach::OwnBox, NodeChangeSet::OWN_BOX_INPUTS),
            (LayoutReach::Descendants, NodeChangeSet::DESCENDANT_INPUTS),
        ] {
            if !reads_alike(old_node, new_node, reach) {
                changes.insert(flag);
            }
        }
    }

    // 4. Inline CSS properties: classify into layout-affecting vs. paint-only via the
    // `(property, conditions)` flat view.
    if old_node.style != new_node.style {
        let mut has_layout = false;
        let mut has_paint = false;

        // Classify a changed/added/removed property into the layout vs paint bucket.
        #[allow(clippy::items_after_statements)]
        fn mark(prop_type: CssPropertyType, has_layout: &mut bool, has_paint: &mut bool) {
            if prop_type.relayout_scope(true) == RelayoutScope::None {
                *has_paint = true;
            } else {
                *has_layout = true;
            }
        }

        // Key the diff by `(prop_type, conditions)` rather than `prop_type` alone so distinct
        // conditional variants (e.g. default vs. `:hover`) do not collide.
        let old_props: Vec<(CssPropertyType, _, _)> = old_node
            .style
            .iter_inline_properties()
            .map(|(prop, conds)| (prop.get_type(), prop, conds))
            .collect();
        let mut old_matched = vec![false; old_props.len()];

        for (prop, conds) in new_node.style.iter_inline_properties() {
            let prop_type = prop.get_type();
            // Find an as-yet-unmatched old entry with the same (type, conditions).
            let mut found_unchanged = false;
            for (i, (old_type, old_prop, old_conds)) in old_props.iter().enumerate() {
                if old_matched[i]
                    || *old_type != prop_type
                    || old_conds.as_slice() != conds.as_slice()
                {
                    continue;
                }
                old_matched[i] = true;
                if *old_prop == prop {
                    found_unchanged = true;
                }
                break;
            }
            // Unchanged only when we matched an old (type, conditions) slot whose
            // value is identical; otherwise the property was added or changed.
            if !found_unchanged {
                mark(prop_type, &mut has_layout, &mut has_paint);
            }
        }

        // Check for removed properties (old (type, conditions) slots never matched)
        for (i, (old_type, _, _)) in old_props.iter().enumerate() {
            if !old_matched[i] {
                mark(*old_type, &mut has_layout, &mut has_paint);
            }
        }

        // Non-static declarations skipped above: `var()`/`env()` references affect this node's
        // property type, while `--name` definitions affect the whole subtree.
        let (old_references, old_definitions) = non_static_declarations(old_node);
        let (new_references, new_definitions) = non_static_declarations(new_node);
        for (d, _) in new_references.iter().filter(|r| !old_references.contains(r)) {
            mark(d.default_value.get_type(), &mut has_layout, &mut has_paint);
        }
        for (d, _) in old_references.iter().filter(|r| !new_references.contains(r)) {
            mark(d.default_value.get_type(), &mut has_layout, &mut has_paint);
        }
        if old_definitions != new_definitions {
            changes.insert(NodeChangeSet::CUSTOM_PROPERTIES);
        }

        if has_layout {
            changes.insert(NodeChangeSet::INLINE_STYLE_LAYOUT);
        }
        if has_paint {
            changes.insert(NodeChangeSet::INLINE_STYLE_PAINT);
        }
    }

    // 5. Callbacks
    {
        let old_cbs = old_node.callbacks.as_ref();
        let new_cbs = new_node.callbacks.as_ref();
        if old_cbs.len() == new_cbs.len() {
            for (o, n) in old_cbs.iter().zip(new_cbs.iter()) {
                if o.event != n.event || o.callback != n.callback {
                    changes.insert(NodeChangeSet::CALLBACKS);
                    break;
                }
            }
        } else {
            changes.insert(NodeChangeSet::CALLBACKS);
        }
    }

    // 6. Dataset
    if old_node.get_dataset() != new_node.get_dataset() {
        changes.insert(NodeChangeSet::DATASET);
    }

    // 7. Contenteditable
    if old_node.is_contenteditable() != new_node.is_contenteditable() {
        changes.insert(NodeChangeSet::CONTENTEDITABLE);
    }

    // 8. Tab index
    if old_node.get_tab_index() != new_node.get_tab_index() {
        changes.insert(NodeChangeSet::TAB_INDEX);
    }

    // 8b. Whether the node itself is a hit-test target, read as the
    // fingerprint and the tag generator read it.
    {
        use crate::layout_inputs::HitTestInputs;
        let target = |node: &NodeData| HitTestInputs::of(node).make_a_target();
        if target(old_node) != target(new_node) {
            changes.insert(NodeChangeSet::HIT_TEST_TARGET);
        }
    }

    // 9. Styled node state (hover, active, focused, etc.)
    if old_styled_state != new_styled_state {
        changes.insert(NodeChangeSet::STYLED_STATE);
    }

    changes
}

/// Configures how DOM reconciliation matches nodes across frame rebuilds (`AppConfig::node_identity`).
///
/// - Matched nodes preserve dataset, focus, scroll, hover, and text-edit state; unmatched nodes unmount and remount (`BeforeUnmount` / `AfterMount`).
/// - Explicit keys (`with_key`) and node type changes always take precedence over keyless positional matching.
/// - Defaults to React-style rules: index across all siblings, ignoring class and CSS id changes.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub struct NodeIdentityConfig {
    /// Which siblings count for a keyless node's place. Default: `All`.
    pub siblings_counted: SiblingsCounted,
    /// Whether a node whose class list changed is a new node, so toggling a
    /// class such as `active` resets its state. Default: `false`, as in
    /// React, where a changed `className` keeps the element.
    pub class_change_remounts: bool,
    /// When `true`, the CSS `id` acts as a stable reconciliation key across sibling reorderings and triggers a remount if changed (default: `false`).
    pub id_is_key: bool,
}

/// Which siblings count for a keyless node's place, see
/// `NodeIdentityConfig::siblings_counted`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum SiblingsCounted {
    /// Every sibling, as React's child index: a node inserted in front
    /// moves every later sibling one place, so each of them is the node
    /// that stood at its new place before, if that one had the same type.
    #[default]
    All,
    /// Counts only siblings of the same node type (matching CSS `:nth-of-type`), so inserting a sibling of a different type does not shift identity.
    SameType,
}

impl NodeIdentityConfig {
    /// The key a node carries wherever it stands: its explicit key, else its
    /// CSS id when the id acts as a key. `None` for a node known by its place.
    pub(crate) fn terminal_key(self, node: &NodeData) -> Option<u64> {
        use core::hash::Hasher;
        if let Some(key) = node.get_key() {
            return Some(key);
        }
        if !self.id_is_key {
            return None;
        }
        node.attributes().as_ref().iter().find_map(|attr| {
            attr.as_id().map(|id| {
                let mut hasher = crate::hash::DefaultHasher::new();
                id.hash(&mut hasher);
                hasher.finish()
            })
        })
    }

    /// Whether `old` and `new` differ in what this config makes part of a
    /// node's identity beyond its type, place and key: its class list.
    fn classes_differ(self, old: &NodeData, new: &NodeData) -> bool {
        fn classes(node: &NodeData) -> Vec<&str> {
            node.attributes()
                .as_ref()
                .iter()
                .filter_map(AttributeType::as_class)
                .collect::<Vec<_>>()
        }
        self.class_change_remounts && classes(old) != classes(new)
    }
}

/// Step counters recorded across [`reconcile_dom_metered`] and
/// [`precompute_reconciliation_keys_metered`] for linear-time complexity checks in tests.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReconcileWork {
    /// The reconciliation keys: a sibling visited, a node placed.
    pub(crate) keys: usize,
    /// Steps in shallow tiers (B2, B3): old nodes indexed and queue entries popped.
    pub(crate) shallow: usize,
    /// Steps in the subtree pass (A2): old nodes indexed and queue entries popped.
    pub(crate) subtree: usize,
}

/// Parent-matching gate required by shallow tiers (B2, B3) before claiming an old node,
/// preventing keyless matches from transferring state across unrelated parents.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum ParentGate {
    /// The new node's parent matched this old node (so the old node must be its child).
    Node(NodeId),
    /// The new node's parent is unmatched (or absent); requires the old node's parent to share
    /// this reconciliation key (`None` for root).
    Key(Option<u64>),
}

/// Per-`(hash, ParentGate)` FIFO queues of unconsumed old nodes for shallow passes (B2 content
/// hash, B3 structural hash) in document order, so each claim pops from a single matching queue.
#[derive(Default)]
struct ShallowTiers {
    content: OrderedMap<(DomNodeHash, ParentGate), VecDeque<NodeId>>,
    structural: OrderedMap<(DomNodeHash, ParentGate), VecDeque<NodeId>>,
}

impl ShallowTiers {
    /// Builds queues for old nodes not yet marked in `consumed`.
    fn of(
        old_node_data: &[NodeData],
        old_hierarchy: &[NodeHierarchyItem],
        old_rec_keys: &[u64],
        consumed: &[bool],
        work: &mut ReconcileWork,
    ) -> Self {
        let mut tiers = Self::default();
        for (idx, node) in old_node_data.iter().enumerate() {
            if consumed.get(idx).copied().unwrap_or(false) {
                continue;
            }
            work.shallow += 1;
            let id = NodeId::new(idx);
            let parent = old_hierarchy
                .get(idx)
                .and_then(NodeHierarchyItem::parent_id);
            let parent_key = parent.and_then(|p| old_rec_keys.get(p.index()).copied());
            let content = node.calculate_node_data_hash();
            let structural = node.calculate_structural_hash();
            // Under its parent's reconciliation key, and - when it has a parent - under the
            // parent itself: the two things a new node's gate can name.
            let by_key = ParentGate::Key(parent_key);
            tiers.content.entry((content, by_key)).or_default().push_back(id);
            tiers
                .structural
                .entry((structural, by_key))
                .or_default()
                .push_back(id);
            if let Some(parent) = parent {
                let by_node = ParentGate::Node(parent);
                tiers.content.entry((content, by_node)).or_default().push_back(id);
                tiers
                    .structural
                    .entry((structural, by_node))
                    .or_default()
                    .push_back(id);
            }
        }
        tiers
    }

    /// Pops and returns the first unconsumed old node in document order for `(hash, gate)`.
    fn claim(
        queues: &mut OrderedMap<(DomNodeHash, ParentGate), VecDeque<NodeId>>,
        hash: DomNodeHash,
        gate: ParentGate,
        consumed: &[bool],
        work: &mut ReconcileWork,
    ) -> Option<NodeId> {
        let queue = queues.get_mut(&(hash, gate))?;
        while let Some(old_id) = queue.pop_front() {
            work.shallow += 1;
            if !consumed.get(old_id.index()).copied().unwrap_or(true) {
                return Some(old_id);
            }
        }
        None
    }
}

/// Calculates the reconciliation key for a node using the priority hierarchy:
/// 1. Explicit key (`.with_key()`).
/// 2. CSS ID (`.with_id(...)`) when `identity.id_is_key` is enabled.
/// 3. Structural key from node type, sibling position (`identity.siblings_counted`), classes
///    (when `identity.class_change_remounts`), and parent key.
///
/// When `hierarchy` is empty or missing an entry, the structural key falls back to node type
/// (and classes) without parent or sibling position.
#[must_use]
pub fn calculate_reconciliation_key(
    node_data: &[NodeData],
    hierarchy: &[NodeHierarchyItem],
    node_id: NodeId,
    identity: NodeIdentityConfig,
) -> u64 {
    calculate_reconciliation_key_metered(node_data, hierarchy, node_id, identity, &mut 0)
}

/// [`calculate_reconciliation_key`], adding the steps it took to `key_steps`
/// ([`ReconcileWork::keys`]).
#[must_use]
pub(crate) fn calculate_reconciliation_key_metered(
    node_data: &[NodeData],
    hierarchy: &[NodeHierarchyItem],
    node_id: NodeId,
    identity: NodeIdentityConfig,
    key_steps: &mut usize,
) -> u64 {
    use core::hash::Hasher;

    let n = node_data.len();

    // Terminal (parent-independent) key for a node: Priority 1 explicit key,
    // else Priority 2 CSS ID, else `None` (structural — needs the parent chain).
    let terminal_key = |nid: NodeId| identity.terminal_key(&node_data[nid.index()]);

    // Fast path: the node itself has an explicit key or CSS ID.
    if let Some(key) = terminal_key(node_id) {
        return key;
    }

    // Priority 3: structural key, computed iteratively up the parent chain (bounded by `n` to
    // prevent stack overflow on deep trees and infinite loops on cyclic hierarchies).
    // Stop at root, a terminal (explicit-key/CSS-ID) ancestor, or `n` steps.
    let mut chain: Vec<NodeId> = Vec::new();
    let mut seed_parent_key: Option<u64> = None;
    let mut cur = node_id;
    for _ in 0..n {
        if cur.index() >= n {
            break;
        }
        chain.push(cur);
        match hierarchy
            .get(cur.index())
            .and_then(NodeHierarchyItem::parent_id)
        {
            None => break,
            Some(parent) => {
                if let Some(k) = terminal_key(parent) {
                    seed_parent_key = Some(k);
                    break;
                }
                cur = parent;
            }
        }
    }

    // Fold bottom-up from the topmost collected ancestor down to `node_id`.
    let mut parent_key: Option<u64> = seed_parent_key;
    for &nid in chain.iter().rev() {
        let node = &node_data[nid.index()];
        let mut hasher = crate::hash::DefaultHasher::new();

        core::mem::discriminant(node.get_node_type()).hash(&mut hasher);
        if identity.class_change_remounts {
            for attr in node.attributes().as_ref() {
                if let Some(class) = attr.as_class() {
                    class.hash(&mut hasher);
                }
            }
        }

        if let Some(parent_id) = hierarchy
            .get(nid.index())
            .and_then(NodeHierarchyItem::parent_id)
        {
            // The node's place: the siblings before `nid` that count.
            let mut sibling_index: usize = 0;
            let mut current = hierarchy
                .get(parent_id.index())
                .and_then(|h| h.first_child_id(parent_id));
            while let Some(sibling_id) = current {
                *key_steps += 1;
                if sibling_id == nid {
                    break;
                }
                let sibling = &node_data[sibling_id.index()];
                let counts = match identity.siblings_counted {
                    SiblingsCounted::All => true,
                    SiblingsCounted::SameType => {
                        core::mem::discriminant(sibling.get_node_type())
                            == core::mem::discriminant(node.get_node_type())
                    }
                };
                if counts {
                    sibling_index += 1;
                }
                current = hierarchy
                    .get(sibling_id.index())
                    .and_then(NodeHierarchyItem::next_sibling_id);
            }

            sibling_index.hash(&mut hasher);
            parent_key.unwrap_or(0).hash(&mut hasher);
        }

        parent_key = Some(hasher.finish());
    }

    parent_key.unwrap_or(0)
}

/// Precomputes reconciliation keys for all nodes in a DOM tree in one O(n) top-down pass,
/// returning a vector indexed by `node_id.index()` for O(1) lookup during [`reconcile_dom`].
#[must_use]
pub fn precompute_reconciliation_keys(
    node_data: &[NodeData],
    hierarchy: &[NodeHierarchyItem],
    identity: NodeIdentityConfig,
) -> Vec<u64> {
    precompute_reconciliation_keys_metered(node_data, hierarchy, identity, &mut 0)
}

/// [`precompute_reconciliation_keys`], adding the steps it took to `key_steps`
/// ([`ReconcileWork::keys`]).
#[must_use]
pub(crate) fn precompute_reconciliation_keys_metered(
    node_data: &[NodeData],
    hierarchy: &[NodeHierarchyItem],
    identity: NodeIdentityConfig,
    key_steps: &mut usize,
) -> Vec<u64> {
    use core::hash::Hasher;

    let n = node_data.len();
    // A hierarchy that does not cover the nodes (a caller that tracks none): the keys degrade to
    // the node's type, which the per-node function answers.
    if hierarchy.len() < n {
        return (0..n)
            .map(|idx| {
                calculate_reconciliation_key_metered(
                    node_data,
                    hierarchy,
                    NodeId::new(idx),
                    identity,
                    key_steps,
                )
            })
            .collect();
    }
    let mut keys = vec![0_u64; n];
    let mut placed = vec![false; n];
    // (node, its parent's key, its place among its siblings, whether it has a parent)
    let mut pending: Vec<(usize, Option<u64>, usize, bool)> = (0..n)
        .filter(|idx| hierarchy[*idx].parent_id().is_none())
        .map(|idx| (idx, None, 0, false))
        .collect();
    while let Some((idx, parent_key, place, has_parent)) = pending.pop() {
        if placed[idx] {
            continue;
        }
        placed[idx] = true;
        *key_steps += 1;
        let node = &node_data[idx];
        let key = identity.terminal_key(node).unwrap_or_else(|| {
            let mut hasher = crate::hash::DefaultHasher::new();
            core::mem::discriminant(node.get_node_type()).hash(&mut hasher);
            if identity.class_change_remounts {
                for attr in node.attributes().as_ref() {
                    if let Some(class) = attr.as_class() {
                        class.hash(&mut hasher);
                    }
                }
            }
            if has_parent {
                place.hash(&mut hasher);
                parent_key.unwrap_or(0).hash(&mut hasher);
            }
            hasher.finish()
        });
        keys[idx] = key;
        // The children, each with its place: counted as the identity says, the siblings before it.
        let mut all_before = 0_usize;
        let mut of_type: Vec<(core::mem::Discriminant<NodeType>, usize)> = Vec::new();
        let mut child = hierarchy[idx].first_child_id(NodeId::new(idx));
        let mut walked = 0_usize;
        while let Some(child_id) = child {
            // A corrupt sibling chain: stop at the node count, as the per-node walk does.
            if child_id.index() >= n || walked >= n {
                break;
            }
            walked += 1;
            *key_steps += 1;
            let kind = core::mem::discriminant(node_data[child_id.index()].get_node_type());
            let child_place = match identity.siblings_counted {
                SiblingsCounted::All => all_before,
                SiblingsCounted::SameType => {
                    of_type.iter().find(|(d, _)| *d == kind).map_or(0, |(_, count)| *count)
                }
            };
            all_before += 1;
            if matches!(identity.siblings_counted, SiblingsCounted::SameType) {
                match of_type.iter_mut().find(|(d, _)| *d == kind) {
                    Some((_, count)) => *count += 1,
                    None => of_type.push((kind, 1)),
                }
            }
            pending.push((child_id.index(), Some(key), child_place, true));
            child = hierarchy[child_id.index()].next_sibling_id();
        }
    }
    // Whatever no root reaches (a cyclic or corrupt hierarchy): the per-node walk, which stops
    // at the node count.
    for idx in 0..n {
        if !placed[idx] {
            keys[idx] = calculate_reconciliation_key_metered(
                node_data,
                hierarchy,
                NodeId::new(idx),
                identity,
                key_steps,
            );
        }
    }
    keys
}

/// Represents a mapping between a node in the old DOM and the new DOM.
#[derive(Debug, Clone, Copy)]
pub struct NodeMove {
    /// The `NodeId` in the old DOM array
    pub old_node_id: NodeId,
    /// The `NodeId` in the new DOM array
    pub new_node_id: NodeId,
}

/// The result of a DOM diff, containing lifecycle events and node mappings.
#[derive(Debug, Clone, Default)]
pub struct DiffResult {
    /// Lifecycle events generated by the diff (Mount, Unmount, Resize, Update)
    pub events: Vec<SyntheticEvent>,
    /// Maps Old `NodeId` -> New `NodeId` for state migration (focus, scroll, etc.)
    pub node_moves: Vec<NodeMove>,
}

/// Computes per-node hashes folding each node's own content and its entire subtree in document
/// order.
///
/// Because the arena is depth-first pre-order (parents precede children), a single reverse walk
/// processes every child before its parent.
fn compute_subtree_hashes(node_data: &[NodeData], hierarchy: &[NodeHierarchyItem]) -> Vec<u64> {
    use core::hash::{Hash, Hasher};
    let mut hashes = vec![0u64; node_data.len()];
    for idx in (0..node_data.len()).rev() {
        let mut h = crate::hash::DefaultHasher::new();
        node_data[idx].calculate_node_data_hash().hash(&mut h);
        let mut child = hierarchy
            .get(idx)
            .and_then(|item| item.first_child_id(NodeId::new(idx)));
        while let Some(c) = child {
            if c.index() >= hashes.len() {
                break;
            }
            hashes[c.index()].hash(&mut h);
            child = hierarchy
                .get(c.index())
                .and_then(NodeHierarchyItem::next_sibling_id);
        }
        hashes[idx] = h.finish();
    }
    hashes
}

/// For each node of a text that can be edited, the name of that text: the key of the editable element, else
/// its id, else the id of the nearest element around it that has one. `None` beside every such text.
///
/// Nodes are known by their place, and two fields of two screens often stand at the same one. The words a
/// person typed belong to the field they were typed in: a field with another name is another field, or the
/// name typed into a dialog stands in the message field of the page behind it.
fn names_of_edited_texts(node_data: &[NodeData], hierarchy: &[NodeHierarchyItem]) -> Vec<Option<u64>> {
    use core::hash::{Hash, Hasher};

    if !node_data.iter().any(NodeData::is_contenteditable) {
        return vec![None; node_data.len()];
    }
    let hash_of = |name: &str| {
        let mut hasher = crate::hash::DefaultHasher::new();
        name.hash(&mut hasher);
        hasher.finish()
    };
    let mut names: Vec<Option<u64>> = vec![None; node_data.len()];
    // The nearest id at or above each node. The arena is in document order: a parent comes before its children.
    let mut ids: Vec<Option<u64>> = vec![None; node_data.len()];
    for (idx, node) in node_data.iter().enumerate() {
        let parent = hierarchy
            .get(idx)
            .and_then(NodeHierarchyItem::parent_id)
            .map(|parent| parent.index())
            .filter(|parent| *parent < idx);
        let own_id = node.attributes().as_ref().iter().find_map(AttributeType::as_id).map(hash_of);
        ids[idx] = own_id.or_else(|| parent.and_then(|parent| ids[parent]));
        names[idx] = if node.is_contenteditable() {
            Some(node.get_key().or(ids[idx]).unwrap_or(0))
        } else {
            parent.and_then(|parent| names[parent])
        };
    }
    names
}

/// Diffs two DOM frames and generates lifecycle events (`Mount`, `Unmount`, `Resize`, `Update`).
///
/// Matches nodes in passes from strongest to weakest identity:
/// 1. Terminal reconciliation keys (`.with_key()`, or CSS ID when `identity.id_is_key`),
///    exact subtree hashes, and bottom-up parent identity inferred from matched children.
/// 2. Positional structural reconciliation keys.
/// 3. Parent-gated shallow content and structural hashes.
///
/// # Arguments
/// * `old_node_data` / `new_node_data` - Per-node data for each frame
/// * `old_hierarchy` / `new_hierarchy` - Parent/sibling pointers (pass `&[]` if unavailable)
/// * `old_layout` / `new_layout` - Layout bounds used to detect `Resize` events
/// * `dom_id` - DOM identifier
/// * `timestamp` - Event timestamp
/// * `identity` - Node identity rules from `AppConfig::node_identity`
#[allow(clippy::needless_pass_by_value)] // owned azul value taken by value (public API / ownership-transfer convention)
#[must_use]
pub fn reconcile_dom(
    old_node_data: &[NodeData],
    new_node_data: &[NodeData],
    old_hierarchy: &[NodeHierarchyItem],
    new_hierarchy: &[NodeHierarchyItem],
    old_layout: &OrderedMap<NodeId, LogicalRect>,
    new_layout: &OrderedMap<NodeId, LogicalRect>,
    dom_id: DomId,
    timestamp: Instant,
    identity: NodeIdentityConfig,
) -> DiffResult {
    reconcile_dom_metered(
        old_node_data,
        new_node_data,
        old_hierarchy,
        new_hierarchy,
        old_layout,
        new_layout,
        dom_id,
        timestamp,
        identity,
        &mut ReconcileWork::default(),
    )
}

/// [`reconcile_dom`], adding the steps its passes took to `work`.
#[allow(clippy::needless_pass_by_value)] // owned azul value taken by value (public API / ownership-transfer convention)
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive: single-purpose parser/builder/dispatch (one branch per input variant)
#[allow(clippy::too_many_arguments)] // `reconcile_dom`'s inputs plus the meter
#[must_use]
pub(crate) fn reconcile_dom_metered(
    old_node_data: &[NodeData],
    new_node_data: &[NodeData],
    old_hierarchy: &[NodeHierarchyItem],
    new_hierarchy: &[NodeHierarchyItem],
    old_layout: &OrderedMap<NodeId, LogicalRect>,
    new_layout: &OrderedMap<NodeId, LogicalRect>,
    dom_id: DomId,
    timestamp: Instant,
    identity: NodeIdentityConfig,
    work: &mut ReconcileWork,
) -> DiffResult {
    // Helper: pop the first non-consumed NodeId from a queue.
    fn pop_first_unconsumed(queue: &mut VecDeque<NodeId>, consumed: &[bool]) -> Option<NodeId> {
        while let Some(&old_id) = queue.front() {
            queue.pop_front();
            if !consumed[old_id.index()] {
                return Some(old_id);
            }
        }
        None
    }

    let mut result = DiffResult::default();

    // Step 1: Precompute reconciliation keys and index old nodes in document-order FIFO queues.

    let old_rec_keys =
        precompute_reconciliation_keys_metered(old_node_data, old_hierarchy, identity, &mut work.keys);
    // Precompute new keys for Tier 1 lookup and B2/B3 parent-key gating.
    let new_rec_keys =
        precompute_reconciliation_keys_metered(new_node_data, new_hierarchy, identity, &mut work.keys);

    let mut old_by_rec_key: OrderedMap<u64, VecDeque<NodeId>> = OrderedMap::default();
    let mut old_nodes_consumed = vec![false; old_node_data.len()];

    // Tier 1 queues; shallow B2/B3 queues are built lazily in `ShallowTiers`.
    for (idx, rec_key) in old_rec_keys.iter().enumerate().take(old_node_data.len()) {
        old_by_rec_key
            .entry(*rec_key)
            .or_default()
            .push_back(NodeId::new(idx));
    }

    // Step 2: Claim matches in passes, strongest identity first so prepended subtrees or
    // wrapper containers cannot steal positional identity:
    //   A1: terminal identity (explicit `.with_key()` or keyed CSS ID)
    //   A2: unique subtree hash within the same terminal container
    //   A3: bottom-up parent identity inferred from already-matched children
    //   B1: positional structural key
    //   B2: parent-gated shallow content hash
    //   B3: parent-gated shallow structural hash (e.g. text edits under a matched parent)
    let old_subtree_hashes = compute_subtree_hashes(old_node_data, old_hierarchy);
    let new_subtree_hashes = compute_subtree_hashes(new_node_data, new_hierarchy);

    let has_terminal_identity = |node: &NodeData| identity.terminal_key(node).is_some();

    let n_new = new_node_data.len();
    let mut matched: Vec<Option<NodeId>> = vec![None; n_new];
    let mut matched_by_rec_key: Vec<bool> = vec![false; n_new];

    // Pass A1: terminal identity (explicit key / CSS ID). Their reconciliation
    // key IS the terminal key, so the existing queue serves them.
    for (new_idx, new_node) in new_node_data.iter().enumerate() {
        if !has_terminal_identity(new_node) {
            continue;
        }
        if let Some(queue) = old_by_rec_key.get_mut(&new_rec_keys[new_idx]) {
            if let Some(old_id) = pop_first_unconsumed(queue, &old_nodes_consumed) {
                old_nodes_consumed[old_id.index()] = true;
                matched[new_idx] = Some(old_id);
                matched_by_rec_key[new_idx] = true;
            }
        }
    }

    // Pass A2: unique subtree hash within the same nearest terminal-identity container.
    // Nodes with explicit terminal keys that missed A1 stay unmatched (`Mount`), and
    // identical twin subtrees in the same container are left to B1 positional matching.
    // Anonymous containers (such as re-pagination pages) may be crossed, while distinct
    // terminal containers (`#left` -> `#right`) act as a boundary.
    let terminal_key_of = |node: &NodeData| identity.terminal_key(node);
    // Nearest ancestor with terminal identity (computed in one pre-order pass) so
    // anonymous intermediate wrappers inherit their enclosing keyed container's gate.
    let container_identities =
        |data: &[NodeData], hierarchy: &[NodeHierarchyItem]| -> Vec<Option<u64>> {
            let mut out: Vec<Option<u64>> = vec![None; data.len()];
            for idx in 0..data.len() {
                let container = hierarchy
                    .get(idx)
                    .and_then(NodeHierarchyItem::parent_id)
                    .filter(|p| p.index() < idx)
                    .and_then(|p| terminal_key_of(&data[p.index()]).or_else(|| out[p.index()]));
                out[idx] = container;
            }
            out
        };
    let old_texts = names_of_edited_texts(old_node_data, old_hierarchy);
    let new_texts = names_of_edited_texts(new_node_data, new_hierarchy);
    let is_another_text = |old: NodeId, new_idx: usize| match (old_texts[old.index()], new_texts[new_idx]) {
        (Some(old), Some(new)) => old != new,
        _ => false,
    };
    let old_containers = container_identities(old_node_data, old_hierarchy);
    let new_containers = container_identities(new_node_data, new_hierarchy);
    // Duplicate subtrees within a container are deferred to B1 positional matching so
    // editing one item does not shift subsequent twins; A2 handles unique moved subtrees.
    let twin_counts = |hashes: &[u64], containers: &[Option<u64>]| {
        let mut counts: BTreeMap<(u64, Option<u64>), usize> = BTreeMap::new();
        for (idx, h) in hashes.iter().enumerate() {
            let container = containers.get(idx).copied().flatten();
            *counts.entry((*h, container)).or_default() += 1;
        }
        counts
    };
    let old_twins = twin_counts(&old_subtree_hashes, &old_containers);
    let new_twins = twin_counts(&new_subtree_hashes, &new_containers);
    // Index unconsumed old nodes in document order keyed by `(subtree_hash, container)` so
    // each A2 claim pops from the front of its matching queue in O(1) amortized time.
    let mut old_by_subtree: OrderedMap<(u64, Option<u64>), VecDeque<NodeId>> =
        OrderedMap::default();
    for (idx, h) in old_subtree_hashes.iter().enumerate() {
        work.subtree += 1;
        let container = old_containers.get(idx).copied().flatten();
        old_by_subtree
            .entry((*h, container))
            .or_default()
            .push_back(NodeId::new(idx));
    }
    for new_idx in 0..n_new {
        if matched[new_idx].is_some() || new_node_data[new_idx].get_key().is_some() {
            continue;
        }
        let new_container = new_containers.get(new_idx).copied().flatten();
        let identity = (new_subtree_hashes[new_idx], new_container);
        if old_twins.get(&identity) != Some(&1) || new_twins.get(&identity) != Some(&1) {
            continue;
        }
        if let Some(queue) = old_by_subtree.get_mut(&identity) {
            // The entries in front of the first unconsumed one are consumed for good (A1 took
            // them) and leave the queue with it: every entry is looked at once.
            while let Some(old_id) = queue.pop_front() {
                work.subtree += 1;
                if !old_nodes_consumed[old_id.index()] && !is_another_text(old_id, new_idx) {
                    old_nodes_consumed[old_id.index()] = true;
                    matched[new_idx] = Some(old_id);
                    break;
                }
            }
        }
    }

    // Pass A3: bottom-up parent identity.
    //
    // When chrome or wrapper nodes are injected above a subtree whose content changed,
    // A2 misses the ancestors and B1's positional keys shift. If every matched child of a
    // new node descends from the same unconsumed old parent of the same kind, match them
    // without consulting ancestors above. A single reverse pass visits children before
    // parents in the pre-order arena and stops before any injected root wrapper (since the
    // old root has no parent).
    for new_idx in (0..n_new).rev() {
        if matched[new_idx].is_some() || new_node_data[new_idx].get_key().is_some() {
            continue;
        }
        let new_id = NodeId::new(new_idx);
        let mut candidate: Option<NodeId> = None;
        let mut agreed = true;
        let mut child = new_hierarchy
            .get(new_idx)
            .and_then(|item| item.first_child_id(new_id));
        // Bounded like the key walk above: a sibling chain is at most `n_new`
        // long, so exceeding that means the hierarchy is cyclic — stop.
        let mut guard = n_new;
        while let Some(c) = child {
            if c.index() >= n_new || guard == 0 {
                break;
            }
            guard -= 1;
            if let Some(old_child) = matched[c.index()] {
                // An old root has no parent, so any wrapper node above it stays unmatched (Mount).
                let old_parent = old_hierarchy
                    .get(old_child.index())
                    .and_then(NodeHierarchyItem::parent_id);
                match (old_parent, candidate) {
                    (Some(p), None) => candidate = Some(p),
                    (Some(p), Some(existing)) if existing == p => {}
                    _ => {
                        agreed = false;
                        break;
                    }
                }
            }
            child = new_hierarchy
                .get(c.index())
                .and_then(NodeHierarchyItem::next_sibling_id);
        }
        if !agreed {
            continue;
        }
        let Some(old_id) = candidate else {
            continue;
        };
        if old_id.index() >= old_node_data.len() || old_nodes_consumed[old_id.index()] {
            continue;
        }
        let old_node = &old_node_data[old_id.index()];
        let new_node = &new_node_data[new_idx];
        // Require matching element discriminant, terminal identity, and (when configured) classes.
        if core::mem::discriminant(old_node.get_node_type())
            != core::mem::discriminant(new_node.get_node_type())
            || terminal_key_of(old_node) != terminal_key_of(new_node)
            || identity.classes_differ(old_node, new_node)
            || is_another_text(old_id, new_idx)
        {
            continue;
        }
        old_nodes_consumed[old_id.index()] = true;
        matched[new_idx] = Some(old_id);
        // Bottom-up match represents logical identity, so content changes still emit `Update`.
        matched_by_rec_key[new_idx] = true;
    }

    // Pass B1: positional structural key for nodes not matched by passes A1..A3.
    for (new_idx, new_node) in new_node_data.iter().enumerate() {
        if matched[new_idx].is_some() || new_node.get_key().is_some() {
            continue;
        }
        if let Some(queue) = old_by_rec_key.get_mut(&new_rec_keys[new_idx]) {
            if let Some(old_id) = pop_first_unconsumed(queue, &old_nodes_consumed)
                .filter(|old_id| !is_another_text(*old_id, new_idx))
            {
                old_nodes_consumed[old_id.index()] = true;
                matched[new_idx] = Some(old_id);
                matched_by_rec_key[new_idx] = true;
            }
        }
    }

    // Passes B2/B3: parent-gated shallow content and structural hashes (built lazily via `ShallowTiers`).
    let mut shallow: Option<ShallowTiers> = None;
    for (new_idx, new_node) in new_node_data.iter().enumerate() {
        if matched[new_idx].is_some() || new_node.get_key().is_some() {
            continue;
        }
        // Gate shallow tiers on parent agreement so identical nodes under different parents
        // do not migrate state across unrelated subtrees (no-op when hierarchy is absent).
        let new_parent_key: Option<u64> = new_hierarchy
            .get(new_idx)
            .and_then(NodeHierarchyItem::parent_id)
            .map(|p| new_rec_keys[p.index()]);

        // Prefer the parent's matched old `NodeId` over its positional key (which breaks if
        // ancestors above were reparented), falling back to key comparison when unmatched.
        let new_parent_match: Option<NodeId> = new_hierarchy
            .get(new_idx)
            .and_then(NodeHierarchyItem::parent_id)
            .and_then(|p| matched.get(p.index()).copied().flatten());
        // Match old nodes whose parent is the matched node, or shares `new_parent_key` when unmatched.
        let gate = new_parent_match.map_or(ParentGate::Key(new_parent_key), ParentGate::Node);
        let tiers = shallow.get_or_insert_with(|| {
            ShallowTiers::of(
                old_node_data,
                old_hierarchy,
                &old_rec_keys,
                &old_nodes_consumed,
                work,
            )
        });

        // B2: Content hash (exact match — catches pure reorders)
        let hash = new_node.calculate_node_data_hash();
        if let Some(old_id) =
            ShallowTiers::claim(&mut tiers.content, hash, gate, &old_nodes_consumed, work)
                .filter(|old_id| !is_another_text(*old_id, new_idx))
        {
            old_nodes_consumed[old_id.index()] = true;
            matched[new_idx] = Some(old_id);
            continue;
        }

        // B3: Structural hash (text-node fallback — ignores text content)
        let structural_hash = new_node.calculate_structural_hash();
        if let Some(old_id) = ShallowTiers::claim(
            &mut tiers.structural,
            structural_hash,
            gate,
            &old_nodes_consumed,
            work,
        )
        .filter(|old_id| !is_another_text(*old_id, new_idx))
        {
            old_nodes_consumed[old_id.index()] = true;
            matched[new_idx] = Some(old_id);
        }
    }

    // Step 3: Emit matches and mounts in new-document order

    for (new_idx, new_node) in new_node_data.iter().enumerate() {
        let new_id = NodeId::new(new_idx);
        let matched_old_id = matched[new_idx];
        let matched_by_rec_key = matched_by_rec_key[new_idx];

        if let Some(old_id) = matched_old_id {
            // Matched node (possibly moved to a different index)

            result.node_moves.push(NodeMove {
                old_node_id: old_id,
                new_node_id: new_id,
            });

            // Check for Resize
            let old_rect = old_layout
                .get(&old_id)
                .copied()
                .unwrap_or(LogicalRect::zero());
            let new_rect = new_layout
                .get(&new_id)
                .copied()
                .unwrap_or(LogicalRect::zero());

            if old_rect.size != new_rect.size {
                // Fire Resize Event
                if has_resize_callback(new_node) {
                    result.events.push(create_lifecycle_event(
                        EventType::Resize,
                        new_id,
                        dom_id,
                        &timestamp,
                        LifecycleEventData {
                            reason: LifecycleReason::Resize,
                            previous_bounds: Some(old_rect),
                            current_bounds: new_rect,
                        },
                    ));
                }
            }

            // Emit `Update` when matched by logical identity with changed content (B2/B3 matches
            // do not emit `Update`: B2 is content-identical and B3 is handled by text reconciliation).
            // Check `has_update_callback` first to avoid hashing nodes without a handler.
            if matched_by_rec_key && has_update_callback(new_node) {
                let old_hash = old_node_data[old_id.index()].calculate_node_data_hash();
                let new_hash = new_node.calculate_node_data_hash();

                if old_hash != new_hash {
                    result.events.push(create_lifecycle_event(
                        EventType::Update,
                        new_id,
                        dom_id,
                        &timestamp,
                        LifecycleEventData {
                            reason: LifecycleReason::Update,
                            previous_bounds: Some(old_rect),
                            current_bounds: new_rect,
                        },
                    ));
                }
            }
        } else {
            // No match found: emit Mount
            if has_mount_callback(new_node) {
                let bounds = new_layout
                    .get(&new_id)
                    .copied()
                    .unwrap_or(LogicalRect::zero());
                result.events.push(create_lifecycle_event(
                    EventType::Mount,
                    new_id,
                    dom_id,
                    &timestamp,
                    LifecycleEventData {
                        reason: LifecycleReason::InitialMount,
                        previous_bounds: None,
                        current_bounds: bounds,
                    },
                ));
            }
        }
    }

    // Step 4: Emit Unmount for remaining unclaimed old nodes

    for (old_idx, consumed) in old_nodes_consumed.iter().enumerate() {
        if !consumed {
            let old_id = NodeId::new(old_idx);
            let old_node = &old_node_data[old_idx];

            if has_unmount_callback(old_node) {
                let bounds = old_layout
                    .get(&old_id)
                    .copied()
                    .unwrap_or(LogicalRect::zero());
                result.events.push(create_lifecycle_event(
                    EventType::Unmount,
                    old_id,
                    dom_id,
                    &timestamp,
                    LifecycleEventData {
                        reason: LifecycleReason::Unmount,
                        previous_bounds: Some(bounds),
                        current_bounds: LogicalRect::zero(),
                    },
                ));
            }
        }
    }

    result
}

/// Creates a lifecycle event with all necessary fields.
fn create_lifecycle_event(
    event_type: EventType,
    node_id: NodeId,
    dom_id: DomId,
    timestamp: &Instant,
    data: LifecycleEventData,
) -> SyntheticEvent {
    let dom_node_id = DomNodeId {
        dom: dom_id,
        node: NodeHierarchyItemId::from_crate_internal(Some(node_id)),
    };
    SyntheticEvent {
        event_type,
        source: EventSource::Lifecycle,
        phase: EventPhase::Target,
        target: dom_node_id,
        current_target: dom_node_id,
        timestamp: timestamp.clone(),
        data: EventData::Lifecycle(data),
        stopped: false,
        stopped_immediate: false,
        prevented_default: false,
        at_target_only: false,
    }
}

/// Builds the [`EventType::Dismiss`] lifecycle event emitted when a user closes a
/// `<transient-window>` (via outside click or Escape, as opposed to toggling `open`).
///
/// Uses `EventSource::Lifecycle` / `EventPhase::Target` with `bounds` set to the popup's
/// anchor rect in the parent.
#[must_use]
pub fn create_dismiss_event(
    node_id: NodeId,
    dom_id: DomId,
    timestamp: &Instant,
    bounds: LogicalRect,
) -> SyntheticEvent {
    create_lifecycle_event(
        EventType::Dismiss,
        node_id,
        dom_id,
        timestamp,
        LifecycleEventData {
            reason: LifecycleReason::Dismiss,
            previous_bounds: None,
            current_bounds: bounds,
        },
    )
}

/// Builds the tear-off or dock lifecycle event for a `<transient-window>`.
///
/// When `torn` is `true`, `bounds` is the toplevel rect in the parent; when `false`, the anchor rect.
#[must_use]
pub fn create_tearoff_event(
    node_id: NodeId,
    dom_id: DomId,
    timestamp: &Instant,
    torn: bool,
    bounds: LogicalRect,
) -> SyntheticEvent {
    let (ty, reason) = if torn {
        (EventType::TearOff, LifecycleReason::TearOff)
    } else {
        (EventType::Dock, LifecycleReason::Dock)
    };
    create_lifecycle_event(
        ty,
        node_id,
        dom_id,
        timestamp,
        LifecycleEventData {
            reason,
            previous_bounds: None,
            current_bounds: bounds,
        },
    )
}

/// Check if the node has an `AfterMount` callback registered.
fn has_mount_callback(node: &NodeData) -> bool {
    node.get_callbacks().iter().any(|cb| {
        matches!(
            cb.event,
            EventFilter::Component(ComponentEventFilter::AfterMount)
        )
    })
}

/// Check if the node has a `BeforeUnmount` callback registered.
fn has_unmount_callback(node: &NodeData) -> bool {
    node.get_callbacks().iter().any(|cb| {
        matches!(
            cb.event,
            EventFilter::Component(ComponentEventFilter::BeforeUnmount)
        )
    })
}

/// Check if the node has a `NodeResized` callback registered.
fn has_resize_callback(node: &NodeData) -> bool {
    node.get_callbacks().iter().any(|cb| {
        matches!(
            cb.event,
            EventFilter::Component(ComponentEventFilter::NodeResized)
        )
    })
}

/// Check if the node has any lifecycle callback that would respond to updates.
fn has_update_callback(node: &NodeData) -> bool {
    node.get_callbacks().iter().any(|cb| {
        matches!(
            cb.event,
            EventFilter::Component(ComponentEventFilter::Updated)
        )
    })
}

/// Migrate state (focus, scroll, etc.) from old node IDs to new node IDs.
///
/// This function should be called after reconciliation to update any state
/// that references old `NodeIds` to use the new `NodeIds`.
///
/// # Example
/// ```rust,ignore
/// let diff = reconcile_dom(...);
/// let migration_map = create_migration_map(&diff.node_moves);
///
/// // Migrate focus
/// if let Some(current_focus) = focus_manager.focused_node {
///     if let Some(&new_id) = migration_map.get(&current_focus) {
///         focus_manager.focused_node = Some(new_id);
///     } else {
///         // Focused node was unmounted, clear focus
///         focus_manager.focused_node = None;
///     }
/// }
/// ```
#[must_use]
pub fn create_migration_map(node_moves: &[NodeMove]) -> OrderedMap<NodeId, NodeId> {
    let mut map = OrderedMap::default();
    for m in node_moves {
        map.insert(m.old_node_id, m.new_node_id);
    }
    map
}

/// Suppression tag for the image-churn lint, honored from `AZ_SUPPRESS`.
pub const IMAGE_CHURN_SUPPRESS_TAG: &str = "image_churn";

/// Re-initializations per second above which an image node is flagged as churning.
const IMAGE_CHURN_PER_SEC: u32 = 10;

/// Tracks per-node image re-initializations across DOM rebuilds to detect frame-rate flicker.
///
/// Emits a diagnostic when a live image node reverts to a placeholder repeatedly (typically
/// due to a missing dataset and merge callback in [`transfer_states`]). Stored per window via
/// [`transfer_states_tracking`] so instances stay isolated and testable.
#[derive(Debug, Default, Clone)]
pub struct ImageChurn {
    /// By node index: `(count, window_start, warned)`. The clock is `std::time::Instant`, which
    /// panics where there is no system clock (wasm32), so the detector is absent there.
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    nodes: BTreeMap<usize, (u32, std::time::Instant, bool)>,
}

impl ImageChurn {
    /// Returns how many times `node_index` has re-initialized inside the current 1-second window.
    #[cfg(all(feature = "std", not(target_arch = "wasm32"), test))]
    pub(crate) fn count(&self, node_index: usize) -> u32 {
        self.nodes.get(&node_index).map_or(0, |entry| entry.0)
    }

    /// Records that the image at `node_index` re-initialized (`carried` indicates the previous
    /// frame was preserved) and emits a warning once if churning.
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    fn note(&mut self, node_index: usize, carried: bool) {
        use std::time::Instant;

        // The environment's `AZ_SUPPRESS` (installed once at the start): it is the configuration
        // of the process, as it is for every lint.
        if crate::diagnostics::settings()
            .suppress
            .contains(IMAGE_CHURN_SUPPRESS_TAG)
        {
            return;
        }

        // Track per-node re-initialization count, window start time, and whether a warning was emitted.
        let now = Instant::now();
        let entry = self.nodes.entry(node_index).or_insert((0, now, false));
        if now.duration_since(entry.1).as_secs_f32() >= 1.0 {
            *entry = (1, now, entry.2);
            return;
        }
        entry.0 += 1;

        // Warn once per node. This runs on every rebuild of a resizing window; a
        // warning per frame would bury the message it is trying to deliver.
        if entry.0 < IMAGE_CHURN_PER_SEC || entry.2 {
            return;
        }
        entry.2 = true;
        let rate = entry.0;

        if carried {
            crate::diagnostics::emit(format!(
                "[azul][image-churn] node {node_index} rebuilt its image as a PLACEHOLDER {rate}x in \
                 one second. The previous frame was carried forward each time, so nothing flickers — \
                 but a live image node is being reconstructed every frame. If this is not a capture \
                 widget, build the node once and update it through the image cache. (suppress with \
                 AZ_SUPPRESS={IMAGE_CHURN_SUPPRESS_TAG})"
            ));
        } else {
            crate::diagnostics::emit(format!(
                "[azul][image-churn] node {node_index} rebuilt its image as a PLACEHOLDER {rate}x in \
                 one second and the previous frame could NOT be carried forward: this node has NO \
                 DATASET + merge callback, so the reconciler cannot tell the rebuilt node is the same \
                 widget. The live image is discarded every frame and the node falls back to its \
                 placeholder until the next one arrives — a continuous flicker. If this is a video or \
                 camera node, it is almost certainly missing its dataset: attach one with a \
                 DatasetMergeCallback (see MapWidget / ScreenCaptureWidget). (suppress with \
                 AZ_SUPPRESS={IMAGE_CHURN_SUPPRESS_TAG})"
            ));
        }
    }

    #[cfg(not(all(feature = "std", not(target_arch = "wasm32"))))]
    fn note(&mut self, _node_index: usize, _carried: bool) {}
}

/// Executes state migration between the old DOM and the new DOM based on diff results.
///
/// For each matched node with both a merge callback and a dataset, invokes the callback to
/// transfer state from the old node to the new node. Must be called before `old_dom` is dropped.
///
/// # Arguments
/// * `old_node_data` - Mutable reference to the old DOM's node data (source of heavy state)
/// * `new_node_data` - Mutable reference to the new DOM's node data (target for heavy state)
/// * `node_moves` - The matched nodes from the reconciliation diff
///
/// # Example
/// ```rust,ignore
/// let diff_result = reconcile_dom(&old_data, &new_data, ...);
///
/// // Execute state migration BEFORE old_dom is dropped
/// transfer_states(&mut old_data, &mut new_data, &diff_result.node_moves);
///
/// // Now safe to drop old_dom - heavy resources have been transferred
/// drop(old_dom);
/// ```
pub fn transfer_states(
    old_node_data: &mut [NodeData],
    new_node_data: &mut [NodeData],
    node_moves: &[NodeMove],
) -> crate::refany::Repointing {
    transfer_states_tracking(
        old_node_data,
        new_node_data,
        node_moves,
        &mut ImageChurn::default(),
    )
}

/// Like [`transfer_states`], recording image nodes that reverted to a placeholder in `churn`.
///
/// Pass the window's persistent [`ImageChurn`] state across rebuilds.
pub fn transfer_states_tracking(
    old_node_data: &mut [NodeData],
    new_node_data: &mut [NodeData],
    node_moves: &[NodeMove],
    churn: &mut ImageChurn,
) -> crate::refany::Repointing {
    use crate::refany::OptionRefAny;

    let mut replaced = crate::refany::Repointing::default();
    // Track `RefAny` holders lazily: the first merge dropping an allocation scans the arena
    // once, and subsequent merges build `RefAnyHolders` so each merge visits only matching nodes.
    let mut walked_the_arena = false;
    let mut holders: Option<RefAnyHolders> = None;
    for movement in node_moves {
        let old_idx = movement.old_node_id.index();
        let new_idx = movement.new_node_id.index();

        // Bounds check
        if old_idx >= old_node_data.len() || new_idx >= new_node_data.len() {
            continue;
        }

        // 1. Check if the NEW node has requested a merge callback
        let Some(merge_callback) = new_node_data[new_idx].get_merge_callback() else {
            // Without a merge callback no state carries forward; check for live images reverting
            // to placeholders at frame rate.
            if new_node_data[new_idx].image_is_placeholder()
                && !old_node_data[old_idx].image_is_placeholder()
            {
                churn.note(new_idx, false);
            }
            continue; // No merge callback, skip
        };

        // 2. Check if BOTH nodes have datasets
        // We need to temporarily take the datasets to satisfy borrow checker
        let old_dataset = old_node_data[old_idx].take_dataset();
        let new_dataset = new_node_data[new_idx].take_dataset();

        match (new_dataset, old_dataset) {
            (Some(new_data), Some(old_data)) => {
                // Fresh DOM dataset allocation shared by the widget's dataset, `VirtualView`, and
                // callbacks. Because the merge keeps the persistent allocation, clones of the
                // fresh one (`sharing_info.ptr`) must be repointed to prevent split state.
                let orphan = new_data.clone();
                // The one before goes too when the merge keeps the fresh one:
                // what still holds it (a timer, a thread started from the
                // node) has to follow.
                let held = old_data.clone();

                // 3. Execute the merge callback on both datasets
                let merged = merge_callback.invoke(new_data, old_data);

                // 3b. Carry live images forward when the new node still holds a placeholder
                // (common for capture widgets before writeback) while preserving explicit
                // replacements with real images.
                if new_node_data[new_idx].image_is_placeholder()
                    && !old_node_data[old_idx].image_is_placeholder()
                {
                    if let Some(prev) = old_node_data[old_idx].get_image_ref_cloned() {
                        new_node_data[new_idx].set_image_ref(prev);
                    }
                    // Handled — but still worth saying if it happens every
                    // frame, because rebuilding a live image node at 60 Hz is
                    // work nobody asked for.
                    churn.note(new_idx, true);
                }

                // 4. Store the merged result back in the new node
                new_node_data[new_idx].set_dataset(OptionRefAny::Some(merged.clone()));

                // 5. Repoint all `RefAny` clones of the discarded fresh dataset across `new_node_data`
                // (including `VirtualView`s, callbacks, and child datasets) to the merged result.
                let mut merge = crate::refany::Repointing::default();
                merge.replace(&orphan, &merged);
                merge.replace(&held, &merged);
                // Update the holder index for this node before querying holders for repointing.
                if let Some(index) = holders.as_mut() {
                    index.enter(new_node_data, new_idx);
                }
                // Skip arena/index traversal when the fresh, old, and merged datasets share one allocation.
                if !merge.is_empty() {
                    if walked_the_arena {
                        if holders.is_none() {
                            holders = Some(RefAnyHolders::of(new_node_data));
                        }
                        if let Some(index) = holders.as_mut() {
                            index.repoint(
                                new_node_data,
                                &merge,
                                [
                                    orphan.sharing_info.ptr as usize,
                                    held.sharing_info.ptr as usize,
                                ],
                                merged.sharing_info.ptr as usize,
                            );
                        }
                    } else {
                        walked_the_arena = true;
                        repoint_orphaned_refanys(new_node_data, &merge);
                    }
                }
                replaced.extend(merge);
            }
            (new_ds, old_ds) => {
                // One or both datasets missing - restore what we had
                if let Some(ds) = new_ds {
                    new_node_data[new_idx].set_dataset(OptionRefAny::Some(ds));
                }
                if let Some(ds) = old_ds {
                    old_node_data[old_idx].set_dataset(OptionRefAny::Some(ds));
                }
            }
        }
    }
    if let Some(index) = &holders {
        replaced.visits.add(index.visits as u64);
    }
    replaced
}

/// Repoints every `RefAny` across `node_data` matching an allocation replaced during state merge,
/// scanning the whole arena so clones stored on child nodes (e.g. `VirtualView` inside `MapWidget`)
/// stay unified with the parent's dataset and callbacks.
fn repoint_orphaned_refanys(node_data: &mut [NodeData], replaced: &crate::refany::Repointing) {
    replaced.visits.add(node_data.len() as u64);
    for node in node_data.iter_mut() {
        replaced.repoint(node);
    }
}

/// Inverted index mapping `RefAny` allocation pointers (`sharing_info.ptr`) to node indices
/// so [`transfer_states`] only visits nodes affected by a dropped dataset.
///
/// Acts as a conservative superset: entries are updated via [`Self::enter`] and [`Self::repoint`],
/// and stale or duplicate indices are safely skipped by `Repointing::repoint`. Dropped
/// allocations remain alive in the returned `Repointing` for this index's lifetime, preventing
/// address reuse collisions.
#[derive(Default)]
struct RefAnyHolders {
    by_allocation: OrderedMap<usize, Vec<usize>>,
    /// How many nodes were entered and repointed: what [`transfer_states`] adds to the
    /// `visits` of the `Repointing` it returns.
    visits: usize,
}

impl RefAnyHolders {
    /// The index of the whole arena as it is now.
    fn of(node_data: &mut [NodeData]) -> Self {
        let mut holders = Self::default();
        for idx in 0..node_data.len() {
            holders.enter(node_data, idx);
        }
        holders
    }

    /// Lists node `idx` under every allocation it holds a `RefAny` of now.
    fn enter(&mut self, node_data: &mut [NodeData], idx: usize) {
        use crate::refany::RefAnyHolder;

        let Some(node) = node_data.get_mut(idx) else {
            return;
        };
        self.visits += 1;
        let by_allocation = &mut self.by_allocation;
        node.for_each_refany(&mut |refany: &mut RefAny| {
            let nodes = by_allocation
                .entry(refany.sharing_info.ptr as usize)
                .or_default();
            // A node's dataset and its handlers' data are mostly clones of one `RefAny` and
            // come one after the other: listed once.
            if nodes.last() != Some(&idx) {
                nodes.push(idx);
            }
        });
    }

    /// Repoints clones of `dropped` allocations to `kept` across indexed nodes in arena order
    /// (matching full-arena traversal order for `instance_id`) and re-indexes them under `kept`.
    fn repoint(
        &mut self,
        node_data: &mut [NodeData],
        merge: &crate::refany::Repointing,
        dropped: [usize; 2],
        kept: usize,
    ) {
        let mut nodes: Vec<usize> = Vec::new();
        for at in dropped {
            // `merge` has no entry for an allocation that is the kept one
            // (`Repointing::replace`): its holders stay as they are, and listed where they are.
            if at == kept {
                continue;
            }
            if let Some(listed) = self.by_allocation.remove(&at) {
                nodes.extend(listed);
            }
        }
        nodes.sort_unstable();
        nodes.dedup();
        for idx in &nodes {
            if let Some(node) = node_data.get_mut(*idx) {
                self.visits += 1;
                merge.repoint(node);
            }
        }
        if !nodes.is_empty() {
            self.by_allocation.entry(kept).or_default().extend(nodes);
        }
    }
}

/// Pre-cascade fast-path equivalent of [`transfer_states`] for a single node.
///
/// Merges `fresh_dataset` into the retained node at `idx` (or replaces it if no merge callback
/// exists) and repoints all clones of `fresh_dataset` across `node_data` onto the merged
/// allocation. Must be called after fresh callbacks have been installed.
pub fn merge_fresh_dataset(
    node_data: &mut [NodeData],
    idx: usize,
    fresh: RefAny,
) -> crate::refany::Repointing {
    merge_fresh_datasets(node_data, alloc::vec![(idx, fresh)])
}

/// Merges fresh datasets across the entire retained arena for the pre-cascade fast path.
///
/// Installs every fresh dataset before running merge callbacks and repointing clones so
/// widgets sharing one fresh `RefAny` across multiple nodes (e.g. wrapper + panel) stay unified.
pub fn merge_fresh_datasets(
    node_data: &mut [NodeData],
    fresh: Vec<(usize, RefAny)>,
) -> crate::refany::Repointing {
    use crate::refany::OptionRefAny;

    let mut replaced = crate::refany::Repointing::default();
    // 1. Every fresh dataset goes in; what each node held is kept for its
    //    merge callback.
    let mut merges: Vec<(usize, usize, RefAny)> = Vec::new();
    for (idx, fresh) in fresh {
        let Some(nd) = node_data.get_mut(idx) else {
            continue;
        };
        let retained = nd.take_dataset();
        let fresh_alloc = fresh.sharing_info.ptr as usize;
        nd.set_dataset(OptionRefAny::Some(fresh));
        if let (Some(_), Some(old)) = (nd.get_merge_callback(), retained) {
            merges.push((idx, fresh_alloc, old));
        }
    }
    // 2. Merge where the widget asked for it, and re-point every clone of
    //    the fresh allocation - on any node - at the result.
    for (idx, fresh_alloc, old) in merges {
        let Some(nd) = node_data.get_mut(idx) else {
            continue;
        };
        let Some(merge_callback) = nd.get_merge_callback() else {
            continue;
        };
        let Some(current) = nd.take_dataset() else {
            continue;
        };
        if current.sharing_info.ptr as usize != fresh_alloc {
            // An earlier merge of the same allocation already re-pointed
            // this node: it is unified, and merging again would fork it.
            nd.set_dataset(OptionRefAny::Some(current));
            continue;
        }
        let (fresh, held) = (current.clone(), old.clone());
        let merged_state = merge_callback.invoke(current, old);
        nd.set_dataset(OptionRefAny::Some(merged_state.clone()));
        let mut merge = crate::refany::Repointing::default();
        merge.replace(&fresh, &merged_state);
        merge.replace(&held, &merged_state);
        repoint_orphaned_refanys(node_data, &merge);
        replaced.extend(merge);
    }
    replaced
}

/// Transfers carried payloads from `fresh` onto a retained DOM whose fingerprints match.
///
/// Copies carried [`crate::layout_inputs::NodeField`] values (callbacks, image/view data,
/// menus, markers) first, then merges datasets so shared `RefAny` allocations stay unified.
pub fn adopt_fresh_payloads(
    node_data: &mut [NodeData],
    transfers: &PreCascadeTransfers,
) -> crate::refany::Repointing {
    use crate::layout_inputs::NodeField;

    for (idx, values) in &transfers.nodes {
        if let Some(nd) = node_data.get_mut(*idx) {
            for field in NodeField::ALL {
                if field.retained().carries() && field != NodeField::Dataset {
                    field.carry(values, nd);
                }
            }
        }
    }
    let datasets = transfers
        .nodes
        .iter()
        .filter_map(|(idx, values)| Some((*idx, values.get_dataset()?.clone())))
        .collect();
    merge_fresh_datasets(node_data, datasets)
}

/// Copies carried [`crate::layout_inputs::NodeField`] values from a layout-equivalent `fresh`
/// DOM onto `retained` (datasets are assumed to be already merged on `fresh`).
pub fn carry_fresh_values(retained: &mut [NodeData], fresh: &[NodeData]) {
    use crate::layout_inputs::NodeField;

    for (held, new) in retained.iter_mut().zip(fresh) {
        for field in NodeField::ALL {
            if field.retained().carries() {
                field.carry(new, held);
            }
        }
    }
}

/// Calculate a stable key for a contenteditable node using the hierarchy:
///
/// 1. **Explicit Key** - If `.with_key()` was called, use that
/// 2. **CSS ID** - If the node has a CSS ID (e.g., `#my-editor`), hash that
/// 3. **Structural Key** - Hash of `(nth-of-type, parent_key)` recursively
///
/// The structural key prevents shifting when elements are inserted before siblings.
/// For example, in `<div><p>A</p><p contenteditable>B</p></div>`, if we insert
/// a new `<p>` at the start, the contenteditable `<p>` becomes nth-child(3) but
/// its nth-of-type stays stable (it's still the 2nd `<p>`).
///
/// # Arguments
/// * `node_data` - All nodes in the DOM
/// * `hierarchy` - Parent-child relationships
/// * `node_id` - The node to calculate the key for
///
/// # Returns
/// A stable u64 key for the node
#[must_use]
pub fn calculate_contenteditable_key(
    node_data: &[NodeData],
    hierarchy: &[NodeHierarchyItem],
    node_id: NodeId,
) -> u64 {
    use core::hash::Hasher;

    let n = node_data.len();

    // Terminal (parent-independent) key: Priority 1 explicit key, else
    // Priority 2 CSS ID, else `None` (structural — needs the parent chain).
    let terminal_key = |nid: NodeId| -> Option<u64> {
        let node = &node_data[nid.index()];
        // Priority 1: Explicit key (from .with_key())
        if let Some(explicit_key) = node.get_key() {
            return Some(explicit_key);
        }
        // Priority 2: CSS ID
        for attr in node.attributes().as_ref() {
            if let Some(id) = attr.as_id() {
                let mut hasher = crate::hash::DefaultHasher::new(); // Different seed for ID keys
                hasher.write(id.as_bytes());
                return Some(hasher.finish());
            }
        }
        None
    };

    // Fast path: the node itself has an explicit key or CSS ID.
    if let Some(key) = terminal_key(node_id) {
        return key;
    }

    // Priority 3: structural key, computed iteratively up the parent chain (bounded by `n`
    // to prevent stack overflow and guard against cyclic hierarchies).
    let mut chain: Vec<NodeId> = Vec::new();
    let mut seed_parent_key: Option<u64> = None;
    let mut cur = node_id;
    for _ in 0..n {
        if cur.index() >= n {
            break;
        }
        chain.push(cur);
        match hierarchy
            .get(cur.index())
            .and_then(NodeHierarchyItem::parent_id)
        {
            None => break,
            Some(parent) => {
                if let Some(k) = terminal_key(parent) {
                    seed_parent_key = Some(k);
                    break;
                }
                cur = parent;
            }
        }
    }

    // Fold bottom-up from the topmost ancestor to `node_id`, unconditionally hashing
    // `parent_key` and `nth_of_type` (both 0 at root) at every level.
    let mut parent_key: u64 = seed_parent_key.unwrap_or(0);
    for &nid in chain.iter().rev() {
        let node = &node_data[nid.index()];
        let mut hasher = crate::hash::DefaultHasher::new(); // Different seed for structural keys

        let node_parent = hierarchy
            .get(nid.index())
            .and_then(NodeHierarchyItem::parent_id);

        // parent_key: 0 at the root, else the accumulated key of the level above.
        let level_parent_key = if node_parent.is_some() { parent_key } else { 0 };
        hasher.write(&level_parent_key.to_le_bytes());

        // nth-of-type: count same-discriminant siblings before `nid`.
        let node_discriminant = core::mem::discriminant(node.get_node_type());
        let nth_of_type = node_parent.map_or(0u32, |parent_id| {
            let mut count = 0u32;
            let mut sibling_id = hierarchy
                .get(parent_id.index())
                .and_then(|h| h.first_child_id(parent_id));
            while let Some(sib_id) = sibling_id {
                if sib_id == nid {
                    break;
                }
                let sibling_discriminant =
                    core::mem::discriminant(node_data[sib_id.index()].get_node_type());
                if sibling_discriminant == node_discriminant {
                    count += 1;
                }
                sibling_id = hierarchy
                    .get(sib_id.index())
                    .and_then(NodeHierarchyItem::next_sibling_id);
            }
            count
        });
        hasher.write(&nth_of_type.to_le_bytes());

        // Hash the node type discriminant (Discriminant<T> implements Hash)
        node_discriminant.hash(&mut hasher);

        // Also hash the classes for additional stability
        for attr in node.attributes().as_ref() {
            if let Some(class) = attr.as_class() {
                hasher.write(class.as_bytes());
            }
        }

        parent_key = hasher.finish();
    }

    parent_key
}

/// Reconcile cursor byte position when text content changes.
///
/// This function maps a cursor position from old text to new text, preserving
/// the cursor's logical position as much as possible:
///
/// 1. If cursor is in unchanged prefix -> stays at same byte offset
/// 2. If cursor is in unchanged suffix -> adjusts by length difference
/// 3. If cursor is in changed region -> places at end of new content
///
/// # Arguments
/// * `old_text` - The previous text content
/// * `new_text` - The new text content
/// * `old_cursor_byte` - Cursor byte offset in old text
///
/// # Returns
/// The reconciled cursor byte offset in new text
///
/// # Example
/// ```rust,ignore
/// let old_text = "Hello";
/// let new_text = "Hello World";
/// let old_cursor = 5; // cursor at end of "Hello"
/// let new_cursor = reconcile_cursor_position(old_text, new_text, old_cursor);
/// assert_eq!(new_cursor, 5); // cursor stays at same position (prefix unchanged)
/// ```
#[must_use]
pub fn reconcile_cursor_position(old_text: &str, new_text: &str, old_cursor_byte: usize) -> usize {
    // Snap returned byte offsets down to a valid UTF-8 char boundary in `new_text` since
    // byte-wise prefix/suffix scans can stop mid-codepoint.
    let snap = |offset: usize| -> usize {
        let mut o = offset.min(new_text.len());
        while o > 0 && !new_text.is_char_boundary(o) {
            o -= 1;
        }
        o
    };

    // If texts are equal, cursor is unchanged
    if old_text == new_text {
        return snap(old_cursor_byte);
    }

    // Empty old text - place cursor at end of new text
    if old_text.is_empty() {
        return new_text.len();
    }

    // Empty new text - place cursor at 0
    if new_text.is_empty() {
        return 0;
    }

    // Find common prefix (how many bytes from the start are identical)
    let common_prefix_bytes = old_text
        .bytes()
        .zip(new_text.bytes())
        .take_while(|(a, b)| a == b)
        .count();

    // If cursor was in the unchanged prefix, it stays at the same byte offset
    if old_cursor_byte <= common_prefix_bytes {
        return snap(old_cursor_byte);
    }

    // Find common suffix (how many bytes from the end are identical)
    let common_suffix_bytes = old_text
        .bytes()
        .rev()
        .zip(new_text.bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();

    // Calculate where the suffix starts in old and new text
    let old_suffix_start = old_text.len().saturating_sub(common_suffix_bytes);
    let new_suffix_start = new_text.len().saturating_sub(common_suffix_bytes);

    // If cursor was in the unchanged suffix, adjust by length difference
    if old_cursor_byte >= old_suffix_start {
        // saturating: an out-of-range cursor (> old_text.len()) must clamp to the
        // end of the new text like every other path here, not underflow-panic.
        let offset_from_end = old_text.len().saturating_sub(old_cursor_byte);
        return snap(new_text.len().saturating_sub(offset_from_end));
    }

    // Cursor was in the changed region - place at end of inserted content
    // This handles insertions (cursor moves with new text) and deletions (cursor at edit point)
    snap(new_suffix_start)
}

/// Get the text content from a `NodeData` if it's a Text node.
///
/// Returns the text string if the node is `NodeType::Text`, otherwise `None`.
#[must_use]
pub fn get_node_text_content(node: &NodeData) -> Option<&str> {
    if let NodeType::Text(ref text) = node.get_node_type() {
        Some(text.as_str())
    } else {
        None
    }
}

// ChangeAccumulator: unifies all change input paths

/// Text change info for cursor/selection reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextChange {
    /// The text content before the change.
    pub old_text: String,
    /// The text content after the change.
    pub new_text: String,
}

/// Per-node change report combining multiple information sources.
#[derive(Debug, Clone, Default)]
pub struct NodeChangeReport {
    /// Bitflags from DOM-level field comparison.
    pub change_set: NodeChangeSet,

    /// Highest `RelayoutScope` among CSS properties that changed on this node (more granular
    /// than `NodeChangeSet`):
    /// - `None` -> repaint only (color, opacity, transform)
    /// - `IfcOnly` -> reshape text in the containing IFC
    /// - `SizingOnly` -> recompute this node's intrinsic size
    /// - `Full` -> full subtree relayout (display, position, float, etc.)
    pub relayout_scope: RelayoutScope,

    /// Individual CSS properties that changed (for fine-grained cache invalidation).
    /// Empty if the change was structural (text content, node type, etc.)
    pub changed_css_properties: Vec<CssPropertyType>,

    /// If text content changed, the old and new text for cursor reconciliation.
    pub text_change: Option<TextChange>,
}

impl NodeChangeReport {
    /// Returns the `DirtyFlag` level needed for this change report,
    /// mapping `RelayoutScope` + `NodeChangeSet` -> tri-state.
    #[must_use]
    pub fn needs_layout(&self) -> bool {
        self.change_set.needs_layout() || self.relayout_scope > RelayoutScope::None
    }

    #[must_use]
    pub const fn needs_paint(&self) -> bool {
        self.change_set.needs_paint()
    }

    #[must_use]
    pub fn is_visually_unchanged(&self) -> bool {
        self.change_set.is_visually_unchanged() && self.relayout_scope == RelayoutScope::None
    }
}

/// Unified change report that merges information from all three change paths:
///
/// 1. **DOM reconciliation** (`compute_node_changes` after `reconcile_dom`)
/// 2. **CSS restyle** (`restyle_on_state_change` for hover/focus/active)
/// 3. **Runtime edits** (`words_changed`, `css_properties_changed`, `images_changed`)
///
/// This is the single source of truth for "what work needs to happen this frame".
#[derive(Debug, Clone, Default)]
pub struct ChangeAccumulator {
    /// Per-node change info. Key is the new-DOM `NodeId`.
    pub per_node: BTreeMap<NodeId, NodeChangeReport>,

    /// Maximum `RelayoutScope` across all changed nodes.
    /// Quick check: if this is `None`, we can skip layout entirely.
    pub max_scope: RelayoutScope,

    /// Nodes that are newly mounted (no old counterpart).
    /// These always need full layout.
    pub mounted_nodes: Vec<NodeId>,

    /// Nodes that were unmounted (no new counterpart).
    /// Used for cleanup (remove from scroll/focus/cursor managers).
    pub unmounted_nodes: Vec<NodeId>,
}

/// Returns `true` if changes to `prop_type` require neither repaint nor layout (e.g. `cursor`).
#[must_use]
pub const fn paints_nothing(ty: CssPropertyType) -> bool {
    matches!(ty, CssPropertyType::Cursor)
}

impl ChangeAccumulator {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns true if no changes were detected at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.per_node.is_empty() && self.mounted_nodes.is_empty() && self.unmounted_nodes.is_empty()
    }

    /// Returns true if layout work is needed (any node has scope > None).
    #[must_use]
    pub fn needs_layout(&self) -> bool {
        self.max_scope > RelayoutScope::None
            || !self.mounted_nodes.is_empty()
            || self.per_node.values().any(NodeChangeReport::needs_layout)
    }

    /// Returns true if only paint work is needed (no layout).
    #[must_use]
    pub fn needs_paint_only(&self) -> bool {
        !self.needs_layout() && self.per_node.values().any(NodeChangeReport::needs_paint)
    }

    /// Returns true if only non-visual changes occurred (callbacks, dataset, a11y).
    #[must_use]
    pub fn is_visually_unchanged(&self) -> bool {
        self.mounted_nodes.is_empty()
            && self.unmounted_nodes.is_empty()
            && self.max_scope == RelayoutScope::None
            && self
                .per_node
                .values()
                .all(NodeChangeReport::is_visually_unchanged)
    }

    /// Add a node change from DOM reconciliation (Path A).
    pub fn add_dom_change(
        &mut self,
        new_node_id: NodeId,
        change_set: NodeChangeSet,
        relayout_scope: RelayoutScope,
        text_change: Option<TextChange>,
        changed_css_properties: Vec<CssPropertyType>,
    ) {
        if relayout_scope > self.max_scope {
            self.max_scope = relayout_scope;
        }

        let report = self.per_node.entry(new_node_id).or_default();
        report.change_set |= change_set;
        if relayout_scope > report.relayout_scope {
            report.relayout_scope = relayout_scope;
        }
        if text_change.is_some() {
            report.text_change = text_change;
        }
        report.changed_css_properties.extend(changed_css_properties);
    }

    /// Add a text change (from runtime edit or DOM reconciliation).
    pub fn add_text_change(&mut self, node_id: NodeId, old_text: String, new_text: String) {
        let scope = RelayoutScope::IfcOnly;
        if scope > self.max_scope {
            self.max_scope = scope;
        }

        let report = self.per_node.entry(node_id).or_default();
        report.change_set.insert(NodeChangeSet::TEXT_CONTENT);
        if scope > report.relayout_scope {
            report.relayout_scope = scope;
        }
        report.text_change = Some(TextChange { old_text, new_text });
    }

    /// Add a CSS property change (from runtime edit or restyle).
    pub fn add_css_change(
        &mut self,
        node_id: NodeId,
        prop_type: CssPropertyType,
        scope: RelayoutScope,
    ) {
        if scope > self.max_scope {
            self.max_scope = scope;
        }

        let report = self.per_node.entry(node_id).or_default();
        if scope > RelayoutScope::None {
            report.change_set.insert(NodeChangeSet::INLINE_STYLE_LAYOUT);
        } else {
            report.change_set.insert(NodeChangeSet::INLINE_STYLE_PAINT);
        }
        if scope > report.relayout_scope {
            report.relayout_scope = scope;
        }
        report.changed_css_properties.push(prop_type);
    }

    /// Add an image change (from runtime edit or DOM reconciliation).
    pub fn add_image_change(&mut self, node_id: NodeId, scope: RelayoutScope) {
        if scope > self.max_scope {
            self.max_scope = scope;
        }

        let report = self.per_node.entry(node_id).or_default();
        report.change_set.insert(NodeChangeSet::IMAGE_CHANGED);
        if scope > report.relayout_scope {
            report.relayout_scope = scope;
        }
    }

    /// Add a mounted (new) node.
    pub fn add_mount(&mut self, node_id: NodeId) {
        self.mounted_nodes.push(node_id);
    }

    /// Add an unmounted (removed) node.
    pub fn add_unmount(&mut self, node_id: NodeId) {
        self.unmounted_nodes.push(node_id);
    }

    /// Merge a `RestyleResult` (from `restyle_on_state_change()`) into this accumulator.
    ///
    /// This is the bridge between Path B (restyle) and the unified change pipeline.
    /// Each `ChangedCssProperty` is classified via `relayout_scope()` to determine
    /// whether it affects layout or only paint.
    pub fn merge_restyle_result(&mut self, restyle: &crate::styled_dom::RestyleResult) {
        for (node_id, changed_props) in &restyle.changed_nodes {
            for changed in changed_props {
                let prop_type = changed.current_prop.get_type();
                // Non-painting properties (e.g. `cursor`) require neither repaint nor display-list rebuild.
                if paints_nothing(prop_type) {
                    continue;
                }
                let scope = prop_type.relayout_scope(true); // conservative
                self.add_css_change(*node_id, prop_type, scope);
            }
        }
    }

    /// Populate this accumulator from an `ExtendedDiffResult` + the old/new DOM data.
    ///
    /// This converts per-node `NodeChangeSet` flags into full `NodeChangeReport`s
    /// with `RelayoutScope` classification.
    pub fn merge_extended_diff(
        &mut self,
        extended: &ExtendedDiffResult,
        old_node_data: &[NodeData],
        new_node_data: &[NodeData],
    ) {
        for &(old_id, new_id, ref change_set) in &extended.node_changes {
            if change_set.is_empty() {
                continue;
            }

            // Determine RelayoutScope from the change flags
            let scope = Self::classify_change_scope(*change_set, new_node_data, new_id);

            // Extract text change info if TEXT_CONTENT flag is set
            let text_change = if change_set.contains(NodeChangeSet::TEXT_CONTENT) {
                let old_text = get_node_text_content(&old_node_data[old_id.index()])
                    .unwrap_or("")
                    .to_string();
                let new_text = get_node_text_content(&new_node_data[new_id.index()])
                    .unwrap_or("")
                    .to_string();
                Some(TextChange { old_text, new_text })
            } else {
                None
            };

            self.add_dom_change(new_id, *change_set, scope, text_change, Vec::new());
        }

        // Track mounts: new nodes that didn't match anything in old
        let matched_new: alloc::collections::BTreeSet<usize> = extended
            .diff
            .node_moves
            .iter()
            .map(|m| m.new_node_id.index())
            .collect();

        for idx in 0..new_node_data.len() {
            if !matched_new.contains(&idx) {
                self.add_mount(NodeId::new(idx));
            }
        }

        // Track unmounts: old nodes that didn't match anything in new
        let matched_old: alloc::collections::BTreeSet<usize> = extended
            .diff
            .node_moves
            .iter()
            .map(|m| m.old_node_id.index())
            .collect();

        for idx in 0..old_node_data.len() {
            if !matched_old.contains(&idx) {
                self.add_unmount(NodeId::new(idx));
            }
        }
    }

    /// Classify a `NodeChangeSet` into the appropriate `RelayoutScope`.
    fn classify_change_scope(
        change_set: NodeChangeSet,
        new_node_data: &[NodeData],
        new_node_id: NodeId,
    ) -> RelayoutScope {
        // NODE_TYPE_CHANGED or CHILDREN_CHANGED → Full
        if change_set.contains(NodeChangeSet::NODE_TYPE_CHANGED)
            || change_set.contains(NodeChangeSet::CHILDREN_CHANGED)
        {
            return RelayoutScope::Full;
        }

        // IDS_AND_CLASSES → Full (conservative: class change may add layout-affecting CSS)
        if change_set.contains(NodeChangeSet::IDS_AND_CLASSES) {
            return RelayoutScope::Full;
        }

        // CUSTOM_PROPERTIES → Full: any descendant may read the variable,
        // layout properties included.
        if change_set.contains(NodeChangeSet::CUSTOM_PROPERTIES) {
            return RelayoutScope::Full;
        }

        // CONTENT_LANGUAGE → Full: every inline formatting context below may
        // hyphenate its lines anew, and the boxes holding them resize.
        if change_set.contains(NodeChangeSet::CONTENT_LANGUAGE) {
            return RelayoutScope::Full;
        }

        // DESCENDANT_INPUTS → Full: every box below the node reads it.
        // OWN_BOX_INPUTS → Full as well: a cell's span re-grids its whole
        // table, which no scope narrower than the subtree describes.
        if change_set.intersects(NodeChangeSet::DESCENDANT_INPUTS | NodeChangeSet::OWN_BOX_INPUTS) {
            return RelayoutScope::Full;
        }

        // INLINE_STYLE_LAYOUT -> could be IfcOnly, SizingOnly, or Full
        // We need to check individual properties for the exact scope.
        // For now, we use SizingOnly as a conservative default since
        // the individual property scopes were already checked in compute_node_changes.
        if change_set.contains(NodeChangeSet::INLINE_STYLE_LAYOUT) {
            // Walk the inline CSS properties to find the max scope
            let new_node = &new_node_data[new_node_id.index()];
            let mut max_scope = RelayoutScope::None;
            for (prop, _conds) in new_node.style.iter_inline_properties() {
                let scope = prop.get_type().relayout_scope(true);
                if scope > max_scope {
                    max_scope = scope;
                }
            }
            // The node's `var()` / `env()` references count as their
            // property (a changed `display: var(..)` is as Full as a static
            // one); the static view above skips them.
            for (reference, _conds) in non_static_declarations(new_node).0 {
                let scope = reference.default_value.get_type().relayout_scope(true);
                if scope > max_scope {
                    max_scope = scope;
                }
            }
            return if max_scope == RelayoutScope::None {
                RelayoutScope::SizingOnly // conservative fallback
            } else {
                max_scope
            };
        }

        // TEXT_CONTENT → IfcOnly (reshape text, may cascade)
        if change_set.contains(NodeChangeSet::TEXT_CONTENT) {
            return RelayoutScope::IfcOnly;
        }

        // IMAGE_CHANGED → SizingOnly (intrinsic size may change)
        if change_set.contains(NodeChangeSet::IMAGE_CHANGED) {
            return RelayoutScope::SizingOnly;
        }

        // `CONTENTEDITABLE` -> SizingOnly
        if change_set.contains(NodeChangeSet::CONTENTEDITABLE) {
            return RelayoutScope::SizingOnly;
        }

        // Paint-only or no-visual changes
        if change_set.intersects(NodeChangeSet::AFFECTS_PAINT) {
            return RelayoutScope::None;
        }

        RelayoutScope::None
    }
}

/// Perform a full reconciliation with change detection.
///
/// This combines `reconcile_dom()` + `compute_node_changes()` into a single
/// pass that produces an `ExtendedDiffResult` with per-node change flags.
///
/// The `ChangeAccumulator` can then be populated from the result via
/// `accumulator.merge_extended_diff()`.
#[must_use]
pub fn reconcile_dom_with_changes(
    old_node_data: &[NodeData],
    new_node_data: &[NodeData],
    old_hierarchy: &[NodeHierarchyItem],
    new_hierarchy: &[NodeHierarchyItem],
    old_styled_nodes: Option<&[StyledNodeState]>,
    new_styled_nodes: Option<&[StyledNodeState]>,
    old_layout: &OrderedMap<NodeId, LogicalRect>,
    new_layout: &OrderedMap<NodeId, LogicalRect>,
    dom_id: DomId,
    timestamp: Instant,
    identity: NodeIdentityConfig,
) -> ExtendedDiffResult {
    // Step 1: Run standard reconciliation
    let diff = reconcile_dom(
        old_node_data,
        new_node_data,
        old_hierarchy,
        new_hierarchy,
        old_layout,
        new_layout,
        dom_id,
        timestamp,
        identity,
    );

    // Step 2: For each matched pair, compute what changed
    let mut node_changes = Vec::new();
    for node_move in &diff.node_moves {
        let old_nd = &old_node_data[node_move.old_node_id.index()];
        let new_nd = &new_node_data[node_move.new_node_id.index()];

        let old_state = old_styled_nodes.and_then(|s| s.get(node_move.old_node_id.index()));
        let new_state = new_styled_nodes.and_then(|s| s.get(node_move.new_node_id.index()));

        let changes = compute_node_changes(old_nd, new_nd, old_state, new_state);
        node_changes.push((node_move.old_node_id, node_move.new_node_id, changes));
    }

    ExtendedDiffResult { diff, node_changes }
}

// NodeDataFingerprint: multi-field hash for fast change detection

/// Per-node hash broken into independent fields for fast change detection.
///
/// Instead of a single u64 hash (which loses all granularity), this stores
/// separate hashes per field category. Comparing two fingerprints is O(1)
/// (6 integer comparisons) and immediately identifies which category changed,
/// avoiding the more expensive `compute_node_changes()` for unchanged nodes.
///
/// Two-tier strategy:
/// - **Tier 1** (this struct): O(1) per node, identifies which categories changed.
/// - **Tier 2** (`compute_node_changes`): O(n) per changed field, does field-by-field comparison
///   only for nodes that Tier 1 identified as changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct NodeDataFingerprint {
    /// Hash of `node_type` (Text content, Image ref, Div, etc.)
    pub content_hash: u64,
    /// Hash of `styled_node_state` (hover, focus, active bits)
    pub state_hash: u64,
    /// Hash of inline CSS properties: every declaration, except that an inset and an exact
    /// `transform` / `opacity` count with their property type only (their values are the
    /// two hashes below; `hash_inline_style_by_reach`)
    pub inline_css_hash: u64,
    /// Hash of the values of the inline insets (`top`, `right`, `bottom`, `left`)
    pub inline_inset_hash: u64,
    /// Hash of the values of an inline `transform` (of at least one function) and `opacity`:
    /// what the display list binds by key
    pub inline_gpu_hash: u64,
    /// Hash of `ids_and_classes`, the attributes that select style rules
    /// ([`crate::layout_inputs::LayoutReach::Selectors`])
    pub ids_classes_hash: u64,
    /// Hash of callbacks (event types + function pointers)
    pub callbacks_hash: u64,
    /// Hash of the layout-relevant attributes (contenteditable and the
    /// anonymous-box flag - never the tab index, see [`Self::compute`])
    pub attrs_hash: u64,
    /// Hash of the dataset's presence and type (never its pointer/allocation).
    ///
    /// Dataset updates emit [`NodeChangeSet::DATASET`] and affect neither layout nor paint,
    /// avoiding spurious relayouts when widgets allocate a fresh `RefAny` per build.
    pub dataset_hash: u64,
    /// Hash of the `lang` attribute (inherited content language for hyphenation); changes emit
    /// [`NodeChangeSet::CONTENT_LANGUAGE`] and trigger descendant line-style checks
    /// ([`Self::may_restyle_descendants`]).
    pub lang_hash: u64,
    /// Hash of node-local layout/paint inputs such as cell span, SVG text position, or shape
    /// geometry ([`crate::layout_inputs::LayoutReach::OwnBox`]); changes emit
    /// [`NodeChangeSet::OWN_BOX_INPUTS`].
    pub own_box_hash: u64,
    /// Hash of descendant-read inputs such as `align`, SVG `<g>` `transform`/stroke, or `<svg>`
    /// `viewBox` ([`crate::layout_inputs::LayoutReach::Descendants`]); changes emit
    /// [`NodeChangeSet::DESCENDANT_INPUTS`] and relayout descendants ([`Self::rebuilds_descendants`]).
    pub descendants_hash: u64,
    /// Whether this node is a hit-test target (non-window event handler, tab stop, or context
    /// menu; [`crate::layout_inputs::HitTestInputs`]); changes emit [`NodeChangeSet::HIT_TEST_TARGET`].
    pub hit_test_target: bool,
}

impl NodeDataFingerprint {
    /// [`Self::state_hash`] of a node in `state`, for a caller that knows the rest of the node did not change.
    #[must_use]
    pub fn hash_of_state(state: Option<&StyledNodeState>) -> u64 {
        use core::hash::{Hash, Hasher};
        let mut h = crate::hash::FastHasher::new();
        if let Some(state) = state {
            state.hash(&mut h);
        }
        h.finish()
    }

    /// Compute a fingerprint from a node's data and styled state.
    #[must_use]
    pub fn compute(node: &NodeData, styled_state: Option<&StyledNodeState>) -> Self {
        use core::hash::{Hash, Hasher};

        // Content hash
        let content_hash = {
            let mut h = crate::hash::FastHasher::new();
            node.get_node_type().hash(&mut h);
            h.finish()
        };

        // State hash
        let state_hash = Self::hash_of_state(styled_state);

        // Inline CSS hashes (hashing both property values and rule condition counts).
        let (inline_css_hash, inline_inset_hash, inline_gpu_hash) =
            hash_inline_style_by_reach(&node.style);

        // What the layout reads of the attributes and the SVG data, one hash
        // per reach, from one walk over them (the layout's attribute table).
        let inputs = crate::layout_inputs::LayoutInputHashes::of(node);

        // Callbacks hash
        let callbacks_hash = {
            let mut h = crate::hash::FastHasher::new();
            for cb in node.callbacks.as_ref() {
                cb.event.hash(&mut h);
                cb.callback.hash(&mut h);
            }
            h.finish()
        };

        // Attributes hash covers layout-relevant flags (`contenteditable`, anonymous-box bit),
        // excluding `tab_index` so focus-stop updates do not trigger relayouts.
        let attrs_hash = {
            let mut h = crate::hash::FastHasher::new();
            node.is_contenteditable().hash(&mut h);
            node.flags.is_anonymous().hash(&mut h);
            h.finish()
        };

        // Dataset hash: presence + type, NOT the allocation (see the field doc).
        let dataset_hash = {
            let mut h = crate::hash::FastHasher::new();
            match node.get_dataset() {
                Some(ds) => {
                    true.hash(&mut h);
                    ds.get_type_id().hash(&mut h);
                }
                None => false.hash(&mut h),
            }
            h.finish()
        };

        Self {
            content_hash,
            state_hash,
            inline_css_hash,
            inline_inset_hash,
            inline_gpu_hash,
            ids_classes_hash: inputs.selectors,
            callbacks_hash,
            attrs_hash,
            dataset_hash,
            lang_hash: inputs.lines,
            own_box_hash: inputs.own_box,
            descendants_hash: inputs.descendants,
            hit_test_target: crate::layout_inputs::HitTestInputs::of(node).make_a_target(),
        }
    }

    /// Returns a quick `NodeChangeSet` by comparing two fingerprints in O(1) (`u64` comparisons).
    ///
    /// The result is *conservative*: if a field hash differs, we set the
    /// broadest applicable flag. For precise classification (e.g., which
    /// CSS properties changed and their `relayout_scope()`), the caller
    /// should fall back to `compute_node_changes()` for changed nodes.
    #[must_use]
    pub const fn diff(&self, other: &Self) -> NodeChangeSet {
        let mut changes = NodeChangeSet::empty();

        if self.content_hash != other.content_hash {
            // Could be TEXT_CONTENT, IMAGE_CHANGED, or NODE_TYPE_CHANGED
            // We set both TEXT_CONTENT and IMAGE_CHANGED conservatively;
            // compute_node_changes() will refine this.
            changes.insert(NodeChangeSet::TEXT_CONTENT);
            changes.insert(NodeChangeSet::IMAGE_CHANGED);
        }

        if self.state_hash != other.state_hash {
            changes.insert(NodeChangeSet::STYLED_STATE);
        }

        if self.inline_css_hash != other.inline_css_hash {
            // Conservative: inline CSS could affect layout or paint.
            // compute_node_changes() checks relayout_scope() per property.
            changes.insert(NodeChangeSet::INLINE_STYLE_LAYOUT);
        } else if self.inline_inset_hash != other.inline_inset_hash {
            // The same declarations, other inset values: the box is placed again (still a
            // layout change, see the flag).
            changes.insert(NodeChangeSet::INLINE_STYLE_INSETS);
        } else if self.inline_gpu_hash != other.inline_gpu_hash {
            // The same declarations and insets, another transform matrix or opacity: no
            // box moves, the display list takes the value.
            changes.insert(NodeChangeSet::INLINE_STYLE_PAINT);
        }

        if self.ids_classes_hash != other.ids_classes_hash {
            changes.insert(NodeChangeSet::IDS_AND_CLASSES);
        }

        if self.callbacks_hash != other.callbacks_hash {
            changes.insert(NodeChangeSet::CALLBACKS);
        }

        if self.attrs_hash != other.attrs_hash {
            changes.insert(NodeChangeSet::TAB_INDEX);
            changes.insert(NodeChangeSet::CONTENTEDITABLE);
        }

        if self.dataset_hash != other.dataset_hash {
            changes.insert(NodeChangeSet::DATASET);
        }

        if self.lang_hash != other.lang_hash {
            changes.insert(NodeChangeSet::CONTENT_LANGUAGE);
        }

        if self.own_box_hash != other.own_box_hash {
            changes.insert(NodeChangeSet::OWN_BOX_INPUTS);
        }

        if self.descendants_hash != other.descendants_hash {
            changes.insert(NodeChangeSet::DESCENDANT_INPUTS);
        }

        if self.hit_test_target != other.hit_test_target {
            changes.insert(NodeChangeSet::HIT_TEST_TARGET);
        }

        changes
    }

    /// Returns true if the fingerprint is identical (no changes at all).
    #[must_use]
    pub fn is_identical(&self, other: &Self) -> bool {
        self == other
    }

    /// Quick check: could this change affect layout?
    #[must_use]
    pub const fn might_affect_layout(&self, other: &Self) -> bool {
        self.content_hash != other.content_hash
            || self.inline_css_hash != other.inline_css_hash
            || self.inline_inset_hash != other.inline_inset_hash
            || self.ids_classes_hash != other.ids_classes_hash
            || self.attrs_hash != other.attrs_hash
            || self.lang_hash != other.lang_hash
            || self.own_box_hash != other.own_box_hash
            || self.descendants_hash != other.descendants_hash
    }

    /// Quick check: could this change affect visuals at all?
    #[must_use]
    pub const fn might_affect_visuals(&self, other: &Self) -> bool {
        self.content_hash != other.content_hash
            || self.state_hash != other.state_hash
            || self.inline_css_hash != other.inline_css_hash
            || self.inline_inset_hash != other.inline_inset_hash
            || self.inline_gpu_hash != other.inline_gpu_hash
            || self.ids_classes_hash != other.ids_classes_hash
            || self.lang_hash != other.lang_hash
            || self.own_box_hash != other.own_box_hash
            || self.descendants_hash != other.descendants_hash
    }

    /// Returns `true` if changes from `self` to `other` can affect styles inherited by
    /// descendants (inline CSS, IDs/classes, state flags, or `lang`), prompting layout
    /// reconciliation to recheck descendant text and inline formatting context styles.
    #[must_use]
    pub const fn may_restyle_descendants(&self, other: &Self) -> bool {
        self.inline_css_hash != other.inline_css_hash
            || self.inline_inset_hash != other.inline_inset_hash
            || self.inline_gpu_hash != other.inline_gpu_hash
            || self.ids_classes_hash != other.ids_classes_hash
            || self.state_hash != other.state_hash
            || self.lang_hash != other.lang_hash
    }

    /// Whether a change from `self` to `other` moves what the boxes below
    /// the node read from it ([`Self::descendants_hash`]): the layout's
    /// reconcile builds every node below such a node fresh.
    #[must_use]
    pub const fn rebuilds_descendants(&self, other: &Self) -> bool {
        self.descendants_hash != other.descendants_hash
    }

    /// Whether the node states anything the boxes below it read from it: a
    /// node new to the tree that does is laid out with every box below it.
    #[must_use]
    pub const fn reaches_descendants(&self) -> bool {
        self.descendants_hash != 0
    }
}

// Pre-cascade DOM fingerprints (structure vs. style)

/// Two-tier pre-cascade fingerprints of a [`crate::dom::Dom`], indexed in flattener pre-order
/// (`convert_dom_into_compact_dom`, index `i` = `NodeId(i)`).
///
/// Separating structure from CSS keeps stylesheets scoped to their attached subtrees:
/// - `structure`: hierarchy shape, node types/content, IDs/classes, attributes, and callback
///   event types (no CSS). Equal `structure` allows reusing the tree, shaped text, and caches.
/// - `style`: per-node inline CSS and attached `.with_css()` sheets. Equal `structure` and
///   `style` allows skipping the cascade (`create_from_dom`) entirely; differing `style` names changed subtrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomFingerprints {
    /// Per-node structural hash in pre-order: folds `node_type` content (image callbacks hash
    /// `(fn ptr, RefAny type_id)` since `RefAny` instances are rebuilt each frame), IDs/classes,
    /// callback event types, flags/attributes/dataset presence, and child count (to disambiguate tree shape).
    pub structure: Vec<u64>,
    /// Per-node style hash, pre-order: inline css properties + conditions,
    /// plus the node's attached `.with_css()` sheets (path, declarations,
    /// @-conditions, priority per rule).
    pub style: Vec<u64>,
    /// Order-sensitive fold of `structure`.
    pub structure_root: u64,
    /// Order-sensitive fold of `style`.
    pub style_root: u64,
    /// Pre-order `(index, hash)` for each text node, hashing structure without the text string
    /// (retaining emptiness, localizability, fields, and child count) so [`texts_alone_changed`]
    /// can detect pure text-content edits.
    pub text_shapes: Vec<(usize, u64)>,
    /// Pre-order subtree node counts (including self), uniquely determining tree shape for
    /// [`same_tree_changes`].
    pub subtree_len: Vec<u32>,
    /// Pre-order `(index, hash)` of nodes with attached `.with_css()` or component stylesheets;
    /// equal lists mean style differences are isolated to inline styles.
    pub sheets: Vec<(usize, u64)>,
}

/// Per-node payloads transferred from a fresh build onto a retained DOM during pre-cascade skip
/// ([`crate::layout_inputs::NodeField::values_to_carry`]: callbacks, image/view data, menus, markers).
#[derive(Debug, Default, Clone)]
pub struct PreCascadeTransfers {
    /// Pre-order `(flattened NodeId index, NodeData)` entries holding only the fresh fields to carry.
    pub nodes: Vec<(usize, NodeData)>,
}

impl PreCascadeTransfers {
    /// Whether the fresh build holds a virtual view: a DOM of its own, which
    /// a retained arena would not bring back.
    #[must_use]
    pub fn holds_views(&self) -> bool {
        self.nodes
            .iter()
            .any(|(_, values)| values.get_virtual_view_node_ref().is_some())
    }
}

/// Walk a recursive [`crate::dom::Dom`] once, pre-order.
///
/// Produces both fingerprint tiers and the `RefAny` transfer list in one hash pass over
/// node data (no cascade, linear in node
/// count.
#[allow(clippy::too_many_lines)] // cohesive single-pass walker; splitting adds state-threading
#[must_use]
pub fn fingerprint_dom(dom: &crate::dom::Dom) -> (DomFingerprints, PreCascadeTransfers) {
    use core::hash::{Hash, Hasher};

    fn node_structure_hash(node: &NodeData, child_count: usize) -> u64 {
        use core::hash::{Hash, Hasher};

        let mut h = crate::hash::DefaultHasher::new();

        // Every field of the node the table says is compared, by its shape
        // (`NodeField::hash_shape`): its type, its handlers' events, its
        // flags, attributes, SVG data, menus, key... The style is the style
        // tier's, and what is carried travels with the transfers.
        for field in crate::layout_inputs::NodeField::ALL {
            field.hash_shape(node, &mut h);
        }

        // hierarchy shape
        child_count.hash(&mut h);

        h.finish()
    }

    fn node_style_hash(dom: &crate::dom::Dom) -> u64 {
        use core::hash::{Hash, Hasher};
        let mut h = crate::hash::DefaultHasher::new();

        hash_inline_style(&dom.root.style, &mut h);

        // Attached .with_css() sheets are subtree-scoped to this node's style identity.
        dom.css.as_ref().len().hash(&mut h);
        for css in dom.css.as_ref() {
            for rule in css.rules.as_ref() {
                rule.path.hash(&mut h);
                for decl in rule.declarations.as_ref() {
                    decl.hash(&mut h);
                }
                // `DynamicSelector` hashes its f32 thresholds by their bits;
                // formatting each condition as text cost an allocation per
                // condition, per rule, per node, per pass.
                rule.conditions.as_slice().hash(&mut h);
                rule.priority.hash(&mut h);
            }
        }

        h.finish()
    }

    /// [`node_structure_hash`] of a text node without the characters of its text.
    fn text_shape_hash(node: &NodeData, text: &str, localizable: bool, child_count: usize) -> u64 {
        use core::hash::{Hash, Hasher};

        let mut h = crate::hash::DefaultHasher::new();
        for field in crate::layout_inputs::NodeField::ALL {
            if field == crate::layout_inputs::NodeField::NodeType {
                // A text: a rule can ask whether a node is empty (`:empty`) and the
                // translation pass replaces a localizable text, so both stay in the shape.
                0x7E87_5A9E_u32.hash(&mut h);
                text.is_empty().hash(&mut h);
                localizable.hash(&mut h);
            } else {
                field.hash_shape(node, &mut h);
            }
        }
        child_count.hash(&mut h);
        h.finish()
    }

    /// The sheets attached to `dom`'s own node, as [`node_style_hash`] folds them.
    fn node_sheets_hash(dom: &crate::dom::Dom) -> u64 {
        use core::hash::{Hash, Hasher};
        let mut h = crate::hash::DefaultHasher::new();
        dom.css.as_ref().len().hash(&mut h);
        for css in dom.css.as_ref() {
            for rule in css.rules.as_ref() {
                rule.path.hash(&mut h);
                for decl in rule.declarations.as_ref() {
                    decl.hash(&mut h);
                }
                rule.conditions.as_slice().hash(&mut h);
                rule.priority.hash(&mut h);
            }
        }
        h.finish()
    }

    fn walk(dom: &crate::dom::Dom, fp: &mut DomFingerprints, transfers: &mut PreCascadeTransfers) {
        let idx = fp.structure.len();
        fp.structure
            .push(node_structure_hash(&dom.root, dom.children.as_ref().len()));
        fp.style.push(node_style_hash(dom));
        // Filled in once the children are walked: the subtree ends where the walk stands then.
        fp.subtree_len.push(0);
        if !dom.css.as_ref().is_empty() {
            fp.sheets.push((idx, node_sheets_hash(dom)));
        }
        if let NodeType::Text(text) = dom.root.get_node_type() {
            fp.text_shapes.push((
                idx,
                text_shape_hash(
                    &dom.root,
                    text.as_ref().as_str(),
                    text.as_ref().is_localizable(),
                    dom.children.as_ref().len(),
                ),
            ));
        }

        // What the table says is carried: the values every build makes anew.
        if let Some(values) = crate::layout_inputs::NodeField::values_to_carry(&dom.root) {
            transfers.nodes.push((idx, values));
        }

        for child in dom.children.as_ref() {
            walk(child, fp, transfers);
        }
        let len = u32::try_from(fp.structure.len() - idx).unwrap_or(u32::MAX);
        if let Some(slot) = fp.subtree_len.get_mut(idx) {
            *slot = len;
        }
    }

    let mut fp = DomFingerprints {
        structure: Vec::new(),
        style: Vec::new(),
        structure_root: 0,
        style_root: 0,
        text_shapes: Vec::new(),
        subtree_len: Vec::new(),
        sheets: Vec::new(),
    };
    let mut transfers = PreCascadeTransfers::default();
    walk(dom, &mut fp, &mut transfers);

    let mut hs = crate::hash::DefaultHasher::new();
    for v in &fp.structure {
        v.hash(&mut hs);
    }
    fp.structure_root = hs.finish();

    let mut hy = crate::hash::DefaultHasher::new();
    for v in &fp.style {
        v.hash(&mut hy);
    }
    fp.style_root = hy.finish();

    (fp, transfers)
}

/// Returns the ascending pre-order indices of text nodes whose text changed between `prev` and
/// `next`, or `None` if styles, tree shape, text count/emptiness, or any non-text node differs.
#[must_use]
pub fn texts_alone_changed(prev: &DomFingerprints, next: &DomFingerprints) -> Option<Vec<usize>> {
    if prev.structure.len() != next.structure.len()
        || prev.style != next.style
        || prev.text_shapes != next.text_shapes
    {
        return None;
    }
    let mut changed = Vec::new();
    // `text_shapes` is in pre-order, as the walk that fills it: one cursor follows it.
    let mut texts = next.text_shapes.iter().map(|(index, _)| *index).peekable();
    for (index, (old, new)) in prev.structure.iter().zip(next.structure.iter()).enumerate() {
        while texts.next_if(|text| *text < index).is_some() {}
        if old == new {
            continue;
        }
        if texts.peek() != Some(&index) {
            return None;
        }
        changed.push(index);
    }
    (!changed.is_empty()).then_some(changed)
}

/// Iterates the nodes of `dom` at ascending pre-order `indices` (ignoring out-of-bounds indices).
#[must_use]
pub fn nodes_at<'a>(dom: &'a crate::dom::Dom, indices: &[usize]) -> Vec<&'a NodeData> {
    fn walk<'a>(
        dom: &'a crate::dom::Dom,
        next_index: &mut usize,
        wanted: &mut core::iter::Peekable<core::slice::Iter<'_, usize>>,
        found: &mut Vec<&'a NodeData>,
    ) {
        if wanted.peek().is_none() {
            return;
        }
        let index = *next_index;
        *next_index += 1;
        if wanted.next_if(|wanted_index| **wanted_index == index).is_some() {
            found.push(&dom.root);
        }
        for child in dom.children.as_ref() {
            walk(child, next_index, wanted, found);
        }
    }

    let mut found = Vec::with_capacity(indices.len());
    let mut next_index = 0;
    let mut wanted = indices.iter().peekable();
    walk(dom, &mut next_index, &mut wanted, &mut found);
    found
}

/// Returns `true` if [`adopt_fresh_texts`] can patch `changed` text nodes from `fresh` onto
/// `retained` (every changed node must be a non-localizable text node in both builds with no handlers).
#[must_use]
pub fn fresh_texts_are_adoptable(
    retained: &[NodeData],
    fresh: &crate::dom::Dom,
    changed: &[usize],
) -> bool {
    let nodes = nodes_at(fresh, changed);
    nodes.len() == changed.len()
        && changed.iter().zip(nodes.iter()).all(|(index, new)| {
            let Some(old) = retained.get(*index) else {
                return false;
            };
            let (NodeType::Text(new_text), NodeType::Text(old_text)) =
                (new.get_node_type(), old.get_node_type())
            else {
                return false;
            };
            !new_text.as_ref().is_localizable()
                && !old_text.as_ref().is_localizable()
                && old.get_localization_key().is_none()
                && new.get_callbacks().as_ref().is_empty()
                && old.get_callbacks().as_ref().is_empty()
        })
}

/// Copies text content at each pre-order index in `changed` from `fresh` onto `retained`
/// (callers must check [`fresh_texts_are_adoptable`] first).
pub fn adopt_fresh_texts(retained: &mut [NodeData], fresh: &crate::dom::Dom, changed: &[usize]) {
    for (index, new) in changed.iter().zip(nodes_at(fresh, changed)) {
        let Some(old) = retained.get_mut(*index) else {
            continue;
        };
        if matches!(
            (new.get_node_type(), old.get_node_type()),
            (NodeType::Text(_), NodeType::Text(_))
        ) {
            old.set_node_type(new.get_node_type().clone());
        }
    }
}

/// Returns the ascending pre-order indices of nodes whose `structure` or inline `style` changed
/// when tree shape (`subtree_len`) and attached stylesheets (`sheets`) match, or `None` otherwise.
///
/// Pass the returned indices to [`changed_nodes_are_adoptable`] to check if in-place adoption is valid.
#[must_use]
pub fn same_tree_changes(prev: &DomFingerprints, next: &DomFingerprints) -> Option<Vec<usize>> {
    let n = next.structure.len();
    if prev.structure.len() != n
        || prev.style.len() != n
        || next.style.len() != n
        || prev.subtree_len.len() != n
        || next.subtree_len.len() != n
        || prev.subtree_len != next.subtree_len
        || prev.sheets != next.sheets
    {
        return None;
    }
    let changed: Vec<usize> = (0..n)
        .filter(|i| prev.structure[*i] != next.structure[*i] || prev.style[*i] != next.style[*i])
        .collect();
    (!changed.is_empty()).then_some(changed)
}

/// The stretch of the pre-order that holds every difference between two builds: the nodes before
/// it and the nodes after it read alike, node for node ([`changed_window`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangedWindow {
    /// How many leading nodes are what they were (equal `structure` and `style` hashes).
    pub prefix: usize,
    /// How many trailing nodes are what they were: the same, counted from the end of each
    /// build, so a build that grew or shrank in the middle still has them.
    pub suffix: usize,
    /// How many nodes of the build before lie between the two (0: only nodes came).
    pub old_len: usize,
    /// How many nodes of this build lie between the two (0: only nodes went).
    pub new_len: usize,
}

/// The smallest pre-order window that holds every difference between the build before and this
/// one, from the two fingerprints alone: `None` for builds that read alike.
///
/// A node is "what it was" when its `structure` hash (its type, text, ids and classes, flags,
/// handlers' events, child count) and its `style` hash (its inline style and attached sheets)
/// are equal at the index it holds in each build; the common prefix and the common suffix
/// of that comparison bound the window, and a node inserted, removed or replaced somewhere
/// shows as a window of that place alone (the nodes after it are the suffix, whatever their
/// index became). The ancestors of the window read alike in both builds, and so does a node
/// whose subtree changed but whose own fields did not.
///
/// What it does not say: the reach of a sheet. A sheet that changed (`DomFingerprints::sheets`)
/// styles the whole subtree of the node it hangs on, which can lie outside the window, so a
/// caller that scopes work to the window asks that the lists of sheets are equal.
#[must_use]
pub fn changed_window(prev: &DomFingerprints, next: &DomFingerprints) -> Option<ChangedWindow> {
    let (old_n, new_n) = (prev.structure.len(), next.structure.len());
    if prev.style.len() != old_n || next.style.len() != new_n {
        // Not the fingerprints of a walk: no window to name.
        return Some(ChangedWindow {
            prefix: 0,
            suffix: 0,
            old_len: old_n,
            new_len: new_n,
        });
    }
    let same = |old: usize, new: usize| {
        prev.structure[old] == next.structure[new] && prev.style[old] == next.style[new]
    };
    let shared = old_n.min(new_n);
    let mut prefix = 0;
    while prefix < shared && same(prefix, prefix) {
        prefix += 1;
    }
    if prefix == old_n && prefix == new_n {
        return None;
    }
    let mut suffix = 0;
    while suffix < shared - prefix && same(old_n - 1 - suffix, new_n - 1 - suffix) {
        suffix += 1;
    }
    Some(ChangedWindow {
        prefix,
        suffix,
        old_len: old_n - prefix - suffix,
        new_len: new_n - prefix - suffix,
    })
}

/// How two builds differ, in a line of words, from their fingerprints.
///
/// What the startup timeline prints when a rebuild takes no exit that keeps the retained DOM, so
/// that a pass of 900 ms says WHAT it was asked to do (a text, three nodes, 500 rows at the end):
/// the node counts, the window of nodes that holds the difference ([`changed_window`]), whether
/// the tree kept its shape (`subtree_len`) and whether the attached sheets are what they were.
/// A walk over the arrays, asked for only where the timeline is on.
#[must_use]
pub fn describe_difference(prev: &DomFingerprints, next: &DomFingerprints) -> String {
    let (old_n, new_n) = (prev.structure.len(), next.structure.len());
    let window = changed_window(prev, next).map_or_else(
        || String::from("the builds read alike"),
        |window| {
            alloc::format!(
                "they differ in a window of {} nodes at #{} (the build before had {} there; {} nodes before it and {} after it are what they were)",
                window.new_len,
                window.prefix,
                window.old_len,
                window.prefix,
                window.suffix,
            )
        },
    );
    let mut parts = alloc::vec![
        if old_n == new_n {
            alloc::format!("{new_n} nodes")
        } else {
            alloc::format!("{old_n} nodes before, {new_n} now")
        },
        window,
        String::from(if old_n == new_n && prev.subtree_len == next.subtree_len {
            "the tree keeps its shape"
        } else {
            "the tree changed its shape"
        }),
    ];
    if prev.sheets != next.sheets {
        parts.push(String::from("an attached sheet changed"));
    }
    parts.join(", ")
}

/// Returns `true` if [`adopt_changed_nodes`] can patch `changed` nodes from `fresh` onto
/// `retained` while preserving node identity (focus, scroll, hover, text-edit state, and datasets).
///
/// Rejects nodes where type, terminal key, or remounting classes differ, or where a full rebuild
/// runs extra passes:
/// - `Updated` handlers, images, icons, virtual views, or localizable/translated texts;
/// - nodes whose Fluent arguments changed (reformatted during translation);
/// - custom presentational attributes, generated-content styles, callback event changes,
///   dataset additions/removals, or geolocation probes.
#[must_use]
pub fn changed_nodes_are_adoptable(
    retained: &[NodeData],
    fresh: &crate::dom::Dom,
    changed: &[usize],
    identity: NodeIdentityConfig,
) -> bool {
    first_node_not_adoptable(retained, fresh, changed, identity).is_none()
}

/// A node the passes around the cascade treat specially (see [`changed_nodes_are_adoptable`]).
fn is_special_to_the_passes_around_the_cascade(node: &NodeData) -> bool {
    match node.get_node_type() {
        NodeType::Image(_)
        | NodeType::Icon(_)
        | NodeType::VirtualView
        | NodeType::GeolocationProbe(_) => true,
        NodeType::Text(text) => text.as_ref().is_localizable(),
        _ => false,
    }
}

/// A presentational hint among the node's own rules: any rule below the inline priority.
fn has_a_presentational_hint(node: &NodeData) -> bool {
    node.style
        .rules
        .as_ref()
        .iter()
        .any(|rule| rule.priority < azul_css::css::rule_priority::INLINE)
}

/// Why `new` cannot be written onto the node `old` of the arena where it stands, `None` when it can.
///
/// The nodes the passes around the cascade treat specially are named first: the arena holds what
/// such a node RESOLVED to (an icon is replaced by the artwork it names), so asking whether the
/// kind is the same would blame the resolution and not the node.
fn why_a_node_cannot_be_written_where_it_stands(
    old: &NodeData,
    new: &NodeData,
    identity: NodeIdentityConfig,
) -> Option<&'static str> {
    if is_special_to_the_passes_around_the_cascade(old) || is_special_to_the_passes_around_the_cascade(new) {
        return Some("an image, icon, view, probe or localizable text");
    }
    if core::mem::discriminant(old.get_node_type()) != core::mem::discriminant(new.get_node_type()) {
        return Some("the node is another kind of node");
    }
    if identity.terminal_key(old) != identity.terminal_key(new) {
        return Some("its key or id changed");
    }
    if identity.classes_differ(old, new) {
        return Some("its classes changed and the app's identity remounts on that");
    }
    if has_update_callback(new) {
        return Some("it has an Updated handler");
    }
    if old.get_localization_key().is_some() {
        return Some("it has a localization key");
    }
    if has_a_presentational_hint(old) || has_a_presentational_hint(new) {
        return Some("it has a presentational hint");
    }
    if crate::generated_content::node_generates_nodes(new) {
        return Some("its style generates nodes");
    }
    if !crate::layout_inputs::NodeField::Callbacks.reads_alike(old, new) {
        return Some("its handlers' events changed");
    }
    if !crate::layout_inputs::NodeField::FluentArgs.reads_alike(old, new) {
        return Some("its Fluent arguments changed");
    }
    if old.get_dataset().is_some() != new.get_dataset().is_some() {
        return Some("a dataset came or went");
    }
    if new
        .attributes()
        .as_ref()
        .iter()
        .any(|attr| matches!(attr, AttributeType::Custom(_)))
    {
        return Some("it has a custom attribute");
    }
    None
}

/// [`changed_nodes_are_adoptable`] with its reason: the first node of `changed` that cannot be written where it stands.
///
/// The answer is `(its pre-order index, why)`, `None` when they all can. What the startup timeline
/// prints for a rebuild that took a slower exit than the nodes it changed call for.
#[must_use]
pub fn first_node_not_adoptable(
    retained: &[NodeData],
    fresh: &crate::dom::Dom,
    changed: &[usize],
    identity: NodeIdentityConfig,
) -> Option<(usize, &'static str)> {
    let nodes = nodes_at(fresh, changed);
    if nodes.len() != changed.len() {
        return changed.get(nodes.len()).map(|index| (*index, "no such node in the new build"));
    }
    changed.iter().zip(nodes.iter()).find_map(|(index, new)| {
        let Some(old) = retained.get(*index) else {
            return Some((*index, "no such node in the kept arena"));
        };
        why_a_node_cannot_be_written_where_it_stands(old, new, identity).map(|reason| (*index, reason))
    })
}

/// Overwrites `changed` nodes in `retained` with `fresh` (preserving carried fields already merged
/// via [`adopt_fresh_payloads`]) and returns `(index, previous_node)` pairs in ascending order.
///
/// Callers must verify [`changed_nodes_are_adoptable`] and run [`adopt_fresh_payloads`] first.
pub fn adopt_changed_nodes(
    retained: &mut [NodeData],
    fresh: &crate::dom::Dom,
    changed: &[usize],
) -> Vec<(usize, NodeData)> {
    use crate::layout_inputs::NodeField;

    let mut replaced = Vec::with_capacity(changed.len());
    for (index, new) in changed.iter().zip(nodes_at(fresh, changed)) {
        let Some(held) = retained.get_mut(*index) else {
            continue;
        };
        let mut node = new.clone();
        for field in NodeField::ALL {
            if field.retained().carries() && field.holds_value(new) {
                field.carry(held, &mut node);
            }
        }
        replaced.push((*index, core::mem::replace(held, node)));
    }
    replaced
}

#[cfg(test)]
#[path = "diff_test.rs"]
mod diff_test;
