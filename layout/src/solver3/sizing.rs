//! Intrinsic and used size calculations for layout nodes

use std::{collections::BTreeSet, sync::Arc};

use azul_core::{
    dom::{FormattingContext, NodeId, NodeType},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::{StyledDom, StyledNodeState},
};
use azul_css::{
    css::CssPropertyValue,
    props::{
        basic::{pixel::capped_length_px, PixelValue},
        layout::{
            LayoutDisplay, LayoutFlexDirection, LayoutFlexWrap, LayoutFloat, LayoutHeight,
            LayoutPosition, LayoutWidth, LayoutWritingMode,
        },
        property::{CssProperty, CssPropertyType},
    },
    LayoutDebugMessage,
};
use rust_fontconfig::FcFontCache;

#[cfg(feature = "text_layout")]
use crate::text3;
use crate::{
    debug_log,
    font::parsed::ParsedFont,
    font_traits::{
        AvailableSpace, FontLoaderTrait, FontManager, ImageSource, InlineContent, InlineImage,
        InlineShape, LayoutCache, LayoutFragment, ObjectFit, ParsedFontTrait, ShapeDefinition,
        StyleProperties, UnifiedConstraints,
    },
    solver3::{
        fc::split_text_for_whitespace,
        geometry::{BoxProps, IntrinsicSizes, WritingModeContext},
        getters::{
            get_css_box_sizing, get_css_height, get_css_width, get_direction_property,
            get_display_property, get_element_font_size, get_flex_direction, get_float,
            get_style_properties, get_style_properties_with, get_text_orientation_property,
            get_writing_mode, MultiValue,
        },
        layout_tree::{get_display_type, LayoutNodeHot, LayoutNodeId, LayoutTree},
        positioning::get_position_type,
        LayoutContext, LayoutError, Result,
    },
    text3::cache::AvailableSpace as Text3AvailableSpace,
};

const FALLBACK_MIN_CONTENT_WIDTH: f32 = 100.0;
const FALLBACK_MAX_CONTENT_WIDTH: f32 = 300.0;
const FALLBACK_MIN_CONTENT_HEIGHT: f32 = 20.0;
const FALLBACK_MAX_CONTENT_HEIGHT: f32 = 20.0;

/// Resolves a min/max sizing `PixelValue`, falling back to percentage-against-
/// containing-block resolution (with box-model adjustment) when the value is a
/// percentage rather than an absolute length.
///
/// `is_horizontal` selects which axis of `box_props` (left/right vs top/bottom)
/// is subtracted during percentage resolution.
fn resolve_px_with_box_model(
    px: &PixelValue,
    containing: f32,
    box_props: &BoxProps,
    is_horizontal: bool,
    em: f32,
    rem: f32,
) -> Option<f32> {
    if let Some(v) = super::calc::resolve_pixel_value_no_percent(px, em, rem) {
        return Some(v);
    }

    let percent = px.to_percent()?;
    // css-sizing-3 §5.2.1 (febf0c): a percentage that would resolve against an
    // INDEFINITE size cannot resolve at all. Returning None routes every caller
    // to its own "no constraint" answer — min-* becomes 0, max-* becomes
    // unbounded — instead of manufacturing an infinite length that a later
    // clamp would then FORCE onto the box (a percent min-width was enough to
    // re-infect a width the main resolution had already fixed up).
    if !containing.is_finite() {
        return None;
    }
    let (margin, border, padding) = if is_horizontal {
        (
            (box_props.margin.left, box_props.margin.right),
            (box_props.border.left, box_props.border.right),
            (box_props.padding.left, box_props.padding.right),
        )
    } else {
        (
            (box_props.margin.top, box_props.margin.bottom),
            (box_props.border.top, box_props.border.bottom),
            (box_props.padding.top, box_props.padding.bottom),
        )
    };
    Some(resolve_percentage_with_box_model(
        containing,
        percent.get(),
        margin,
        border,
        padding,
    ))
}

/// Resolves a percentage value against the containing block dimension.
///
/// Per CSS 2.1 Section 10.2, percentages resolve directly against the containing
/// block's width or height. The margin/border/padding parameters are accepted for
/// call-site convenience but are intentionally unused — percentage resolution does
/// not subtract box-model extras in content-box sizing.
///
/// Returns `(containing_block_dimension * percentage).max(0.0)`.
// +spec:containing-block:43c719 - percentages resolved against containing block width/height
// +spec:containing-block:723eee - Percentages specify sizing with respect to the containing block
// +spec:containing-block:8ad6f4 - Percentage resolution against containing block (editorial note:
// transferred percentages) +spec:containing-block:257f3b - Block-axis percentages resolve against
// containing block size +spec:containing-block:f1344e - percentage min/max-width resolved against
// containing block width; negative CB width yields zero
#[must_use]
pub fn resolve_percentage_with_box_model(
    containing_block_dimension: f32,
    percentage: f32,
    _margins: (f32, f32),
    _borders: (f32, f32),
    _paddings: (f32, f32),
) -> f32 {
    // +spec:containing-block:b3388b - percentage resolved against containing block size without
    // re-resolution (css-sizing-3 §5.2.1) CSS 2.1 Section 10.2: percentages resolve against
    // containing block, not available space after margins/borders/padding
    capped_length_px(containing_block_dimension * percentage, containing_block_dimension).max(0.0)
}

/// Returns true if the DOM subtree rooted at `dom_id` contains any `NodeType::Text`.
///
/// Used when deciding whether a `FormattingContext::Inline` node should measure
/// its inline content (it acts as an IFC root when nested inlines eventually
/// hold text) versus returning zero (pure inline wrapper with no text reaches).
fn subtree_contains_text(styled_dom: &StyledDom, dom_id: NodeId) -> bool {
    let node_hierarchy = styled_dom.node_hierarchy.as_container();
    let node_data = styled_dom.node_data.as_container();
    if matches!(node_data[dom_id].get_node_type(), NodeType::Text(_)) {
        return true;
    }
    dom_id
        .az_children(&node_hierarchy)
        .any(|child| subtree_contains_text(styled_dom, child))
}

/// Phase 2a: Calculate intrinsic sizes (bottom-up pass)
/// // +spec:display-contents:f12d4e - intrinsic sizing: size determined by contents, not context
// [g71 TEST] #[inline(never)] — RELIABLE bisection (g70, markers in free band) showed new_tree
// drops 2→0 RIGHT BEFORE this call. It's currently INLINED into layout_document (absent from the
// lift log), so its frame/entry isn't a separate SP-wrapped @sub_ call. Forcing it OUT makes the
// call a wrapped @sub_ → enforce_sp_preservation save/restores SP around it. If new_tree survives
// (sizingEntry=2), the inlined entry/frame-setup was mis-lifting SP. (g60's inline(always) was a
// no-op — already inlined.)
#[inline(never)]
#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker cast
/// # Errors
///
/// Returns a `LayoutError` if intrinsic sizing fails.
pub fn calculate_intrinsic_sizes<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    text_cache: &mut LayoutCache,
    dirty_nodes: &BTreeSet<usize>,
) -> Result<()> {
    // [az-diag g59 REVERT] RELIABLE field-access bracket (pointer CASTS mis-lift to 0 — g58 proved
    // it; use tree.nodes.len() which is reliable). 0x407B0 = nodes.len at ENTRY. If 2 here but
    // 0x40734 (line ~142, after compute_dirty_ancestor_closure + calculator) reads 0, the
    // corruption is in 121-142. compute_dirty_ancestor_closure RETURNS a HashSet by sret —
    // prime suspect: sret-slot overlapping new_tree, or the hashbrown empty-map bug. 0x407B4
    // (post-compute_dirty) isolates compute_dirty vs calculator-creation.
    unsafe {
        crate::az_mark(0x607B0_u32, (tree.nodes.len() as u32));
    }
    #[cfg(test)]
    INTRINSIC_PASS_CALLS.with(|n| n.set(n.get() + 1));
    // The borders tables and their boxes are laid out with (no border on
    // rows, row groups and columns; in the collapsing model half of each
    // collapsed grid edge and no table padding, CSS 2.2 17.6) - before
    // anything below or in the layout measures them. Idempotent; a pass over
    // a reused tree finds them already in place.
    super::fc::apply_table_border_model(&*ctx, tree);
    if dirty_nodes.is_empty() {
        return Ok(());
    }
    #[cfg(test)]
    IFC_MEASURES_PER_PASS.with(|passes| passes.borrow_mut().push(0));

    debug_log!(ctx, "Starting intrinsic size calculation");
    // Pre-compute the "ancestor closure" of dirty_nodes: every dirty
    // node AND each of its ancestors up to root. A node not in this
    // set (and whose `intrinsic_sizes` is already populated) can
    // reuse its cached intrinsic — we skip its entire subtree walk.
    // Before this, `calculate_intrinsic_recursive` walked the full
    // tree from root regardless, costing ~2 ms per warm render on
    // excel.html even when only 3 nodes were actually dirty.
    // As one flag per node (`DirtyAncestors`), not the hash set of
    // `compute_dirty_ancestor_closure`: the walk asks for every node it
    // visits.
    let dirty_closure = DirtyAncestors::of(tree, dirty_nodes);
    // [az-diag g59 REVERT] 0x407B4 = nodes.len AFTER compute_dirty_ancestor_closure (its HashSet
    // sret).
    unsafe {
        crate::az_mark(0x607B4_u32, (tree.nodes.len() as u32));
    }

    let mut calculator = IntrinsicSizeCalculator::new(ctx, text_cache);
    calculator.dirty_closure = Some(dirty_closure);
    // Fix C (re-enabled §58 Win #3): skip intrinsic computation for subtrees
    // whose values will never be consumed. `tree.subtree_needs_intrinsic` is a
    // static-DOM bitmap precomputed at tree-build time — true if this node or
    // any descendant establishes a shrink-to-fit context. When both the
    // caller and the subtree are non-STF, no one reads the intrinsic, so the
    // whole descent is pure waste.
    //
    // The previous attempt (7667d13e, reverted in bd9ad36d) wrote default
    // (zero) intrinsics and broke auto-height rendering because
    // calculate_used_size_for_node read intrinsic.max_content_height as the
    // height:auto fallback. 97c3d3db refactored that dependency away: for
    // block-level auto-height, used_size.height is 0 pre-layout and
    // apply_content_based_height fills it from the laid-out content size.
    // With that gone, skipping intrinsic is safe.
    // [az-diag g53 REVERT] DECISIVE: is the lifted LayoutTree itself empty/broken? If
    // tree.get(root)=None (0x40738=0) or nodes.len()=0 (0x40734), the InvalidTree@229 is
    // because RECONCILE produced a broken tree — root cause is reconcile, not sizing.
    unsafe {
        crate::az_mark(0x60730_u32, (tree.root as u32));
        crate::az_mark(0x60734_u32, (tree.nodes.len() as u32));
        crate::az_mark(
            0x60738_u32,
            u32::from(tree.get(LayoutNodeId::new(tree.root)).is_some()),
        );
        // [az-diag g55] 0x4075C = the `tree` ptr the CALLEE sees. Compare with 0x40748
        // (caller's &new_tree). Same → nodes-field-offset mis-lift; differ → &mut arg mis-passed.
        crate::az_mark(
            0x6075C_u32,
            ((std::ptr::from_ref::<LayoutTree>(tree) as usize) as u32),
        );
    }
    calculator.calculate_intrinsic_recursive(tree, tree.root, false)?;
    debug_log!(ctx, "Finished intrinsic size calculation");
    Ok(())
}

/// How many entries [`intrinsic_of_child`] compared on this thread
/// (`audit_tests::a3_solver`: one per child of a box, not one per child per
/// child).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static INTRINSIC_CHILD_PROBES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The intrinsic sizes of the child `child_index` among `child_intrinsics`,
/// the `(child, sizes)` pairs the recursion collected for a box's children in
/// child order (a child the tree does not hold has none).
///
/// A box that asks for its children in that order - every caller's loop over
/// `tree.children(..)` - finds each entry where the one before it ended:
/// `next_entry` is that place. It was found by a scan of the pairs from the
/// first one for every child (`child_intrinsics.iter().find(..)`), n * n / 2
/// comparisons for a box of n children: 72 million for a block of 12,000
/// absolutely positioned labels, on every pass that sizes one of them anew.
/// An entry that is not at its place (a child without one came before) is
/// still found by that scan, so the answer is the scan's: the first pair of
/// the child (a child is listed once among its parent's children).
fn intrinsic_of_child<'a>(
    child_intrinsics: &'a [(usize, IntrinsicSizes)],
    next_entry: &mut usize,
    child_index: usize,
) -> Option<&'a IntrinsicSizes> {
    #[cfg(test)]
    INTRINSIC_CHILD_PROBES.with(|n| n.set(n.get() + 1));
    if let Some((child, sizes)) = child_intrinsics.get(*next_entry) {
        if *child == child_index {
            *next_entry += 1;
            return Some(sizes);
        }
    }
    let found = child_intrinsics.iter().position(|(child, _)| {
        #[cfg(test)]
        INTRINSIC_CHILD_PROBES.with(|n| n.set(n.get() + 1));
        *child == child_index
    })?;
    *next_entry = found + 1;
    Some(&child_intrinsics[found].1)
}

/// How many inline formatting contexts each intrinsic pass on this thread
/// collected and measured, one entry per [`calculate_intrinsic_sizes`] that
/// had something dirty (`audit_tests::a3_solver`: one per label of a layer
/// of labels, not one for the label's text and one more for the label).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static IFC_MEASURES_PER_PASS: core::cell::RefCell<Vec<usize>> = const { core::cell::RefCell::new(Vec::new()) };
}

/// What the ROOT of an inline formatting context puts into the measure of
/// its intrinsic sizes beside the content: the fields
/// [`ifc_measure_constraints`] sets from the root's style, compared bit for
/// bit (`UnifiedConstraints`' own `==` rounds its lengths). Two roots with
/// the same content and the same key are measured alike.
#[derive(Clone, Copy, PartialEq, Eq)]
struct IfcMeasureKey {
    white_space_mode: crate::text3::cache::WhiteSpaceMode,
    text_indent_bits: u32,
    text_indent_each_line: bool,
    text_indent_hanging: bool,
}

impl IfcMeasureKey {
    const fn of(constraints: &UnifiedConstraints) -> Self {
        Self {
            white_space_mode: constraints.white_space_mode,
            text_indent_bits: constraints.text_indent.to_bits(),
            text_indent_each_line: constraints.text_indent_each_line,
            text_indent_hanging: constraints.text_indent_hanging,
        }
    }
}

/// How many times [`compute_dirty_ancestor_closure`] built its hash set for
/// a dirty set that was not empty, on this thread (`audit_tests::a3_solver`:
/// the intrinsic pass builds none, it asks [`DirtyAncestors`]).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static DIRTY_CLOSURE_HASH_BUILDS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

pub(crate) fn compute_dirty_ancestor_closure(
    tree: &LayoutTree,
    dirty_nodes: &BTreeSet<usize>,
) -> std::collections::HashSet<usize> {
    #[cfg(test)]
    DIRTY_CLOSURE_HASH_BUILDS.with(|n| n.set(n.get() + usize::from(!dirty_nodes.is_empty())));
    let mut closure: std::collections::HashSet<usize> = std::collections::HashSet::new();
    for &dirty in dirty_nodes {
        let mut cur = Some(dirty);
        while let Some(idx) = cur {
            if !closure.insert(idx) {
                break;
            }
            cur = tree.get(LayoutNodeId::new(idx)).and_then(|n| n.parent);
        }
    }
    closure
}

/// The set [`compute_dirty_ancestor_closure`] returns - every dirty node and
/// each of its ancestors - as one flag per layout node.
///
/// The intrinsic pass asks for every node it visits whether it is in the
/// set, and the set was a `HashSet<usize>`: a `SipHash` per member to build it
/// and one per visited node to ask it, on every pass. A flag is an index.
/// The members are the same: [`Self::walk`] is that function's walk, and
/// [`Self::insert`] answers as `HashSet::insert` does.
#[derive(Default)]
struct DirtyAncestors {
    /// `in_tree[i]`: the layout node `i` is dirty or has a dirty descendant.
    in_tree: Vec<bool>,
    /// The members that are no node of the tree (a stale dirty index, a
    /// parent link out of range): the hash set holds those too.
    beyond: BTreeSet<usize>,
}

impl DirtyAncestors {
    fn of(tree: &LayoutTree, dirty_nodes: &BTreeSet<usize>) -> Self {
        Self::walk(tree.nodes.len(), dirty_nodes, |idx| {
            tree.get(LayoutNodeId::new(idx)).and_then(|n| n.parent)
        })
    }

    /// From every dirty node up its parents (`parent_of`) until a member is
    /// met, in a tree of `node_count` nodes.
    fn walk(
        node_count: usize,
        dirty_nodes: &BTreeSet<usize>,
        parent_of: impl Fn(usize) -> Option<usize>,
    ) -> Self {
        let mut closure = Self {
            in_tree: vec![false; node_count],
            beyond: BTreeSet::new(),
        };
        for &dirty in dirty_nodes {
            let mut cur = Some(dirty);
            while let Some(idx) = cur {
                if !closure.insert(idx) {
                    break;
                }
                cur = parent_of(idx);
            }
        }
        closure
    }

    /// Adds `idx`; `false` when it was a member already.
    fn insert(&mut self, idx: usize) -> bool {
        match self.in_tree.get_mut(idx) {
            Some(member) => !core::mem::replace(member, true),
            None => self.beyond.insert(idx),
        }
    }

    fn contains(&self, idx: usize) -> bool {
        match self.in_tree.get(idx) {
            Some(member) => *member,
            None => self.beyond.contains(&idx),
        }
    }
}

/// How often [`calculate_intrinsic_sizes`] was called on this thread, the
/// calls with nothing dirty included (`audit_tests::a3_solver`: the turns of
/// `layout_document`'s loop).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static INTRINSIC_PASS_CALLS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The dirty set for the intrinsic pass of a LATER turn of
/// `layout_document`'s loop: of the nodes the first turn measured
/// (`dirty_nodes` and their ancestors), the ones whose sizes can differ now.
///
/// A node's intrinsic sizes are a function of the cascade and the DOM, the
/// tree's structure, the pass's fonts, images and viewport - none of which a
/// turn changes - and of the BOX PROPS of the node and of boxes below it:
/// its children's in the folds, its atomic inline descendants' in an inline
/// formatting context, its cells' in a table. The layout of a turn changes
/// those (`fc::layout_bfc` resolves its children's percentages against the
/// containing block it found) and notes each box it changed: `changed`.
///
/// So a node with no changed box in its subtree would be measured to the
/// sizes it holds, and so would everything below it: the walk can take it
/// from the node (`calculate_intrinsic_recursive`'s fast path). What is
/// left: for every changed box the nearest node at or above it that the
/// first turn measured, and that node's ancestors (which the pass adds). The
/// loop measured the whole of `dirty_nodes` again in every turn.
///
/// The tables' border model, applied at the start of every pass
/// (`fc::apply_table_border_model`), sets a box's border from the cascade
/// alone: it changes a box only where the layout changed it first, and that
/// box is in `changed`.
pub(crate) fn dirty_nodes_to_measure_again(
    tree: &LayoutTree,
    dirty_nodes: &BTreeSet<usize>,
    changed: &[usize],
) -> BTreeSet<usize> {
    measure_again_by(tree.nodes.len(), dirty_nodes, changed, |idx| {
        tree.get(LayoutNodeId::new(idx)).and_then(|n| n.parent)
    })
}

/// [`dirty_nodes_to_measure_again`] over a tree of `node_count` nodes given
/// by its parent links.
fn measure_again_by(
    node_count: usize,
    dirty_nodes: &BTreeSet<usize>,
    changed: &[usize],
    parent_of: impl Fn(usize) -> Option<usize>,
) -> BTreeSet<usize> {
    let mut again = BTreeSet::new();
    if changed.is_empty() || dirty_nodes.is_empty() {
        return again;
    }
    let measured = DirtyAncestors::walk(node_count, dirty_nodes, &parent_of);
    for &node in changed {
        // Up from the changed box to the nearest measured node. A chain of
        // parents is at most as long as the tree: the bound keeps a cyclic
        // one from hanging the pass.
        let mut cur = Some(node);
        for _ in 0..=node_count {
            let Some(idx) = cur else {
                break;
            };
            if measured.contains(idx) {
                again.insert(idx);
                break;
            }
            cur = parent_of(idx);
        }
    }
    again
}

/// Whether the box `node_index` (of the DOM node `dom_node_id`, if it has
/// one) adds NOTHING to the intrinsic sizes of the box it is a child of: it
/// is out of the flow (`position: absolute` / `fixed`: CSS 2.2 10.3.5 and
/// 10.3.7 measure a shrink-to-fit width from the content in flow,
/// css-sizing-3 5.1), or it is a list item's `::marker` riding the item's
/// first line, laid out with that line and not as a block of the item
/// (`fc::is_marker_on_a_line`).
///
/// The one test of the walk (`calculate_intrinsic_recursive`: such a box
/// keeps its own sizes and its parent is handed zeros for it) and of the
/// parent's folds (`calculate_block_intrinsic_sizes`,
/// `calculate_flex_intrinsic_sizes`), which pass the box by. The zeros alone
/// did not: the folds added the box's own margin, border and padding to
/// them, and in a block the box took a place in the chain of collapsing
/// margins (the "first child", the margin between its neighbours).
fn adds_nothing_to_its_parent(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    node_index: usize,
    dom_node_id: Option<NodeId>,
) -> bool {
    matches!(
        get_position_type(styled_dom, dom_node_id),
        LayoutPosition::Absolute | LayoutPosition::Fixed
    ) || crate::solver3::fc::is_marker_on_a_line(tree, styled_dom, node_index)
}

struct IntrinsicSizeCalculator<'a, 'b, 'c, T: ParsedFontTrait> {
    ctx: &'a mut LayoutContext<'b, T>,
    /// Shared text shaping cache, threaded through from the caller so
    /// stages 1–3 of the inline layout pipeline (logical / `BiDi` / shaping)
    /// are cache-hits across the sizing pass's min/max-content measurements
    /// AND the subsequent real layout pass. Previously each pass held its
    /// own `LayoutCache`, so identical text was shaped three times per
    /// `root_layout_pass` — once per min-content measurement, once per
    /// max-content measurement, once at final layout.
    text_cache: &'c mut LayoutCache,
    /// If `Some`, only nodes in this set (the ancestor-closure of
    /// dirty nodes) need recomputation. A clean node whose
    /// `warm.intrinsic_sizes` is already populated reuses the
    /// cached value and skips its entire subtree descent.
    dirty_closure: Option<DirtyAncestors>,
    /// The inline formatting context measured last
    /// (`calculate_ifc_root_intrinsic_sizes`): its root, what the root's
    /// style put into the measure, the loaded faces it was shaped with, and
    /// the sizes the measure gave, before the root's own `width` /
    /// `min-width` / `max-width` were applied. Forgotten when the walk
    /// enters another node, so it is there only for the box right around
    /// that root (`reuse_last_ifc_measure`).
    last_ifc_measure: Option<(
        usize,
        IfcMeasureKey,
        Arc<crate::text3::cache::LoadedFonts<T>>,
        IntrinsicSizes,
    )>,
}

impl<'a, 'b, 'c, T: ParsedFontTrait> IntrinsicSizeCalculator<'a, 'b, 'c, T> {
    const fn new(ctx: &'a mut LayoutContext<'b, T>, text_cache: &'c mut LayoutCache) -> Self {
        Self {
            ctx,
            text_cache,
            dirty_closure: None,
            last_ifc_measure: None,
        }
    }

    #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/
                                               // debug-marker cast
    fn calculate_intrinsic_recursive(
        &mut self,
        tree: &mut LayoutTree,
        node_index: usize,
        ancestor_is_stf: bool,
    ) -> Result<IntrinsicSizes> {
        // [az-diag g52 REVERT] 0x40720 = node_index entering calculate_intrinsic_recursive
        // (last value after the run = the node that InvalidTree'd or the stray child).
        unsafe {
            crate::az_mark(0x60720_u32, (node_index as u32));
        }
        // A measure kept for the box around its root is of use to the box
        // this walk comes back to right after it, and to no other.
        self.last_ifc_measure = None;
        // Fast path: if this subtree has no dirty nodes AND we
        // already have a cached intrinsic, return the cached value
        // and skip the whole descent. Caller is the ancestor-closure
        // computation in `calculate_intrinsic_sizes` — anything not
        // in that set is guaranteed clean through every descendant.
        if let Some(closure) = self.dirty_closure.as_ref() {
            if !closure.contains(node_index) {
                if let Some(cached) = tree
                    .warm(LayoutNodeId::new(node_index))
                    .and_then(|w| w.intrinsic_sizes)
                {
                    drop(crate::probe::Probe::span("intrinsic_cache_hit"));
                    return Ok(cached);
                }
                // A node the reconcile pass called CLEAN whose intrinsic
                // was not carried over: it recomputes (text measurement,
                // ~3 ms for an IFC root) even though nothing about it
                // changed. Counted so the warm profile shows how much of
                // the sizing pass is this hole rather than real work.
                drop(crate::probe::Probe::span("intrinsic_clean_but_uncached"));
            }
        }

        // Fix C static-DOM short-circuit: if no ancestor needs this intrinsic
        // (none are STF) AND no descendant in this subtree is STF, nobody
        // will ever read the value. Write a default and skip the recursion.
        // `subtree_needs_intrinsic` is precomputed at tree-build time from
        // the DOM's display/position/float properties, so this is a constant
        // lookup with no per-pass work.
        if !ancestor_is_stf
            && tree
                .subtree_needs_intrinsic
                .get(node_index)
                .copied()
                .is_some_and(|v| !v)
        {
            let default = IntrinsicSizes::default();
            if let Some(n) = tree.warm_mut(LayoutNodeId::new(node_index)) {
                n.intrinsic_sizes = Some(default);
            }
            return Ok(default);
        }

        // Previously cloned the full LayoutNode to sidestep borrow conflicts
        // with the `&mut tree` recursive calls below, but we only need the
        // DOM id here — a `Copy` scalar. The clone was allocating a
        // Vec<usize> for children and a TaffyCache on every recursion
        // (~300x on excel.html).
        let dom_node_id = tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?
            .dom_node_id;

        // Out-of-flow (absolute/fixed) elements must NOT contribute to their
        // parent's intrinsic size — but they still need their OWN intrinsic size
        // computed, because an abs-pos box with `width:auto` is sized shrink-to-fit
        // (§10.3.7), which reads this node's max-content width. So we compute and
        // store the real intrinsic size below, then return zero to the caller so
        // the parent ignores it. (Previously this early-returned zero AND stored
        // zero on the node, collapsing every auto-width abs-pos box to width 0.)
        // A list item's `::marker` that rides the item's first line is laid
        // out with that line, not as a block of the item: it adds nothing
        // either (`fc::is_marker_on_a_line`).
        let is_out_of_flow =
            adds_nothing_to_its_parent(self.ctx.styled_dom, tree, node_index, dom_node_id);

        // Copy child indices before recursive calls (which need &mut tree).
        // Stack buffer for the common case (≤32 children); heap only for huge nodes.
        let children_slice = tree.children(node_index);
        let n = children_slice.len();
        let mut stack_buf = [0usize; 32];
        let heap_buf: Vec<usize>;
        let children: &[usize] = if n <= 32 {
            stack_buf[..n].copy_from_slice(children_slice);
            &stack_buf[..n]
        } else {
            heap_buf = children_slice.to_vec();
            &heap_buf
        };
        // Propagate STF flag: children inherit `ancestor_is_stf=true` if any
        // ancestor up to and including self is STF.
        let self_is_stf = tree.get(LayoutNodeId::new(node_index)).is_some_and(|n| {
            crate::solver3::layout_tree::is_shrink_to_fit_context(
                self.ctx.styled_dom,
                n.dom_node_id,
                n.formatting_context,
            )
        });
        let child_ancestor_is_stf = ancestor_is_stf || self_is_stf;

        let mut child_intrinsics = Vec::with_capacity(n);
        for &child_index in children {
            // [az-diag g52 REVERT] 0x40728 = child_index about to recurse (last = the stray).
            unsafe {
                crate::az_mark(0x60728_u32, (child_index as u32));
            }
            // [g52 FIX] Defensive: reconcile can mis-list a stray/out-of-range child_index
            // (a Text node mis-listed as a layout child, or a lift artifact in the children
            // array). The unguarded recursion would hit `tree.get(child_index).ok_or(InvalidTree)`
            // at line ~226 and abort the WHOLE intrinsic-sizing pass. Skip gracefully so
            // measurement continues — mirrors process_layout_children's guard (line ~1079).
            // REAL fix = reconcile not listing the stray child.
            if tree.get(LayoutNodeId::new(child_index)).is_none() {
                continue;
            }
            let child_intrinsic =
                self.calculate_intrinsic_recursive(tree, child_index, child_ancestor_is_stf)?;
            child_intrinsics.push((child_index, child_intrinsic));
        }

        // Then calculate this node's intrinsic size based on its children
        let _p_self = crate::probe::Probe::span("intrinsic_node_compute");
        let mut intrinsic =
            self.calculate_node_intrinsic_sizes(tree, node_index, &child_intrinsics)?;

        // +spec:min-max-sizing:970fef - if min-width/min-height is a <length>, use as floor for
        // intrinsic sizes
        if let Some(dom_id) = tree
            .get(LayoutNodeId::new(node_index))
            .and_then(|n| n.dom_node_id)
        {
            use crate::solver3::getters::{get_css_min_height, get_css_min_width, MultiValue};

            let node_state =
                &self.ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;

            // Resolve em against the element's OWN font-size and rem against the root.
            let em = get_element_font_size(self.ctx.styled_dom, dom_id, node_state);
            let rem = super::getters::get_root_font_size(self.ctx.styled_dom, node_state);

            // css-sizing-3 §5.2.1: a box with a DEFINITE preferred size
            // contributes exactly that size — its min- and max-content are
            // the used width/height, not the (possibly empty) content's.
            // Without this, an empty `width: 794px` block contributed 0, so
            // every shrink-to-fit ancestor (auto-width abspos §10.3.7,
            // floats §10.3.5) collapsed to 0x0 and its children vanished
            // (miniword ENGINE-ISSUE 5c). Intrinsics here are CONTENT sizes,
            // so border-box declarations shed their border+padding first.
            // Applied BEFORE the min floors so an explicit min still wins.
            {
                use azul_css::props::layout::{
                    dimensions::{LayoutHeight, LayoutWidth},
                    LayoutBoxSizing,
                };
                let box_sizing = match get_css_box_sizing(self.ctx.styled_dom, dom_id, node_state) {
                    MultiValue::Exact(v) => v,
                    _ => LayoutBoxSizing::ContentBox,
                };
                let bp = tree
                    .get(LayoutNodeId::new(node_index))
                    .map_or_default(|n| n.box_props.unpack());
                // Two exceptions (CSS 2.1 17.5.2.2 / CSS Tables 3 3.8): a
                // TABLE CELL's width is read by its table's column algorithm
                // (`table_width::specified_width`), which needs the content's
                // own min- and max-content beside it - a `width` does not lower
                // a column's minimum below its content. And a TABLE is never
                // narrower than its columns' minimum: its contribution is
                // `max(width, MIN)`.
                let formatting_context = tree
                    .get(LayoutNodeId::new(node_index))
                    .map(|n| n.formatting_context);
                let is_table_cell =
                    matches!(formatting_context, Some(FormattingContext::TableCell));
                let is_table = matches!(formatting_context, Some(FormattingContext::Table));
                if let MultiValue::Exact(LayoutWidth::Px(px)) =
                    get_css_width(self.ctx.styled_dom, dom_id, node_state)
                {
                    if let Some(mut w) = super::calc::resolve_pixel_value_no_percent(&px, em, rem)
                        .map(|v| {
                            super::getters::zoomed_length(self.ctx.styled_dom, dom_id, px.metric, v)
                        })
                        .filter(|_| !is_table_cell)
                    {
                        if box_sizing == LayoutBoxSizing::BorderBox {
                            w = (w
                                - bp.border.left
                                - bp.border.right
                                - bp.padding.left
                                - bp.padding.right)
                                .max(0.0);
                        }
                        if is_table {
                            w = w.max(intrinsic.min_content_width);
                        }
                        intrinsic.min_content_width = w;
                        intrinsic.max_content_width = w;
                    }
                }
                if let MultiValue::Exact(LayoutHeight::Px(px)) =
                    get_css_height(self.ctx.styled_dom, dom_id, node_state)
                {
                    if let Some(mut h) = super::calc::resolve_pixel_value_no_percent(&px, em, rem)
                        .map(|v| {
                            super::getters::zoomed_length(self.ctx.styled_dom, dom_id, px.metric, v)
                        })
                    {
                        if box_sizing == LayoutBoxSizing::BorderBox {
                            h = (h
                                - bp.border.top
                                - bp.border.bottom
                                - bp.padding.top
                                - bp.padding.bottom)
                                .max(0.0);
                        }
                        intrinsic.min_content_height = h;
                        intrinsic.max_content_height = h;
                    }
                }
                // `max-width` caps the box's min- and max-content contribution
                // (css-sizing-3 5.2; the `min-width` floor below wins), as the
                // `width` above sets it: the stored sizes are what the box
                // offers its parent - a block's, an inline formatting
                // context's (`atomic_inline_width_contributions`), a table
                // cell's. A `max-width: 330px` column of long text offered its
                // whole line, and the cerberus newsletter's table grew to it.
                // Not a table's or a cell's: their widths are the column
                // algorithm's (a table is never narrower than its columns).
                if !is_table_cell && !is_table {
                    if let MultiValue::Exact(mw) = crate::solver3::getters::get_css_max_width(
                        self.ctx.styled_dom,
                        dom_id,
                        node_state,
                    ) {
                        if let Some(mut cap) =
                            super::calc::resolve_pixel_value_no_percent(&mw.inner, em, rem)
                                .map(|v| {
                                    super::getters::zoomed_length(
                                        self.ctx.styled_dom,
                                        dom_id,
                                        mw.inner.metric,
                                        v,
                                    )
                                })
                                .filter(|v| v.is_finite() && *v < f32::MAX / 2.0)
                        {
                            if box_sizing == LayoutBoxSizing::BorderBox {
                                cap = (cap
                                    - bp.border.left
                                    - bp.border.right
                                    - bp.padding.left
                                    - bp.padding.right)
                                    .max(0.0);
                            }
                            intrinsic.min_content_width = intrinsic.min_content_width.min(cap);
                            intrinsic.max_content_width = intrinsic.max_content_width.min(cap);
                        }
                    }
                }
            }

            if let MultiValue::Exact(mw) =
                get_css_min_width(self.ctx.styled_dom, dom_id, node_state)
            {
                if let Some(mut min_w) =
                    super::calc::resolve_pixel_value_no_percent(&mw.inner, em, rem).map(|v| {
                        super::getters::zoomed_length(
                            self.ctx.styled_dom,
                            dom_id,
                            mw.inner.metric,
                            v,
                        )
                    })
                {
                    // Intrinsics are CONTENT sizes: a border-box min-width
                    // sheds its border and padding, as `width` and
                    // `max-width` do above (a `min-width: 300px` border box
                    // with 12px padding offered 300px of content: 324).
                    if matches!(
                        get_css_box_sizing(self.ctx.styled_dom, dom_id, node_state),
                        MultiValue::Exact(azul_css::props::layout::LayoutBoxSizing::BorderBox)
                    ) {
                        let bp = tree
                            .get(LayoutNodeId::new(node_index))
                            .map_or_default(|n| n.box_props.unpack());
                        min_w = (min_w
                            - bp.border.left
                            - bp.border.right
                            - bp.padding.left
                            - bp.padding.right)
                            .max(0.0);
                    }
                    intrinsic.min_content_width = intrinsic.min_content_width.max(min_w);
                    intrinsic.max_content_width = intrinsic.max_content_width.max(min_w);
                }
            }

            if let MultiValue::Exact(mh) =
                get_css_min_height(self.ctx.styled_dom, dom_id, node_state)
            {
                if let Some(min_h) = super::calc::resolve_pixel_value_no_percent(&mh.inner, em, rem)
                    .map(|v| {
                        super::getters::zoomed_length(
                            self.ctx.styled_dom,
                            dom_id,
                            mh.inner.metric,
                            v,
                        )
                    })
                {
                    intrinsic.min_content_height = intrinsic.min_content_height.max(min_h);
                    intrinsic.max_content_height = intrinsic.max_content_height.max(min_h);
                }
            }
        }

        if let Some(n) = tree.warm_mut(LayoutNodeId::new(node_index)) {
            n.intrinsic_sizes = Some(intrinsic);
        }

        // An out-of-flow box's own intrinsic size is stored above (for its
        // shrink-to-fit auto width), but it does not contribute to its parent's
        // intrinsic size — return zero to the caller.
        if is_out_of_flow {
            Ok(IntrinsicSizes::default())
        } else {
            Ok(intrinsic)
        }
    }

    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse
                                     // routine (one branch per case)
    fn calculate_node_intrinsic_sizes(
        &mut self,
        tree: &LayoutTree,
        node_index: usize,
        child_intrinsics: &[(usize, IntrinsicSizes)],
    ) -> Result<IntrinsicSizes> {
        let node = tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;

        // +spec:block-formatting-context:30def2 - replaced elements use physical 300x150 default,
        // not re-oriented by writing-mode +spec:display-property:015c41 - replaced elements
        // default to 300x150 intrinsic size per css-sizing-3 §5.1 +spec:display-property:
        // 2c6af3 - replaced elements with auto width/height use max-content size
        // +spec:replaced-elements:6d6030 - Intrinsic sizes for replaced elements (images, virtual
        // views) VirtualViews are replaced elements with a default intrinsic size of
        // 300x150px (same as virtualized view elements)
        if let Some(dom_id) = node.dom_node_id {
            let node_data = &self.ctx.styled_dom.node_data.as_container()[dom_id];
            if node_data.is_virtual_view_node() {
                // SIZED BY WHAT IT RETURNED, once it has returned something.
                //
                // A VirtualView reports exactly how big its content is
                // (`VirtualViewReturn::materialized`), and that report used to
                // reach placement and scrollbar geometry only - so the view
                // itself was stuck at the 300x150 of a replaced element with
                // no natural size, and every caller had to state a size up
                // front. `width: auto` on a view now means what it means on an
                // `<img>`: as big as the content.
                //
                // The FIRST pass has nothing materialized yet and still falls
                // back to 300x150: a view is sized from the outside first and
                // by its content afterwards, which is the only order that
                // terminates (the callback is handed the node's bounds).
                let materialized = self
                    .ctx
                    .virtual_view_sizes
                    .and_then(|sizes| sizes.get(&(self.ctx.styled_dom.dom_id, dom_id)).copied());
                let (w, h) = materialized.map_or((300.0, 150.0), |s| (s.width, s.height));
                return Ok(IntrinsicSizes {
                    min_content_width: w,
                    max_content_width: w,
                    preferred_width: None, // Will be determined by CSS or flex-grow
                    min_content_height: h,
                    max_content_height: h,
                    preferred_height: None, // Will be determined by CSS or flex-grow
                    preferred_aspect_ratio: None,
                });
            }

            // A `<webview>` has no natural size at all - its page lays itself
            // out in whatever box it gets - so it is the 300x150 of every
            // replaced element without one, sized from the outside. Its
            // children (the "no web view here" fallback) never size it.
            if matches!(node_data.get_node_type(), NodeType::WebView(_)) {
                return Ok(IntrinsicSizes {
                    min_content_width: 300.0,
                    max_content_width: 300.0,
                    preferred_width: None,
                    min_content_height: 150.0,
                    max_content_height: 150.0,
                    preferred_height: None,
                    preferred_aspect_ratio: None,
                });
            }

            // +spec:containing-block:bb5a12 - replaced element intrinsic sizes using initial
            // containing block +spec:display-property:7127f9 - intrinsic sizes of
            // replaced elements without natural sizes (300x150 fallback, aspect ratio)
            // +spec:display-property:f9cede - replaced elements derive intrinsic size from natural
            // dimensions +spec:writing-modes:b18121 - stretch fit inline size from
            // available space, calculate block size via aspect ratio
            if let NodeType::Image(image_ref) = node_data.get_node_type() {
                // Overlay→DOM: a runtime-swapped image's intrinsic size must
                // drive layout (the DOM is immutable; live content is in the
                // overlay). Produced callback frames are deliberately NOT
                // consulted — `image_for_layout` keeps the DOM's declared
                // (sizeless) callback so a per-frame producer cannot resize
                // the box it draws into.
                let layout_image = self.ctx.resolved_content().image_for_layout(dom_id);
                let size = layout_image
                    .as_ref()
                    .map_or_else(|| image_ref.get_size(), azul_core::resources::ImageRef::get_size);
                // An `<img src>` from markup whose picture nobody supplied
                // (yet): the loaders' placeholder carrying its src, which
                // `image_for_layout` hands back when the image cache has no
                // picture under that src. A browser lays a not-yet-available
                // image out with no size unless its `width` / `height`
                // attributes give it one (HTML rendering 15.4.3; those land
                // in the placeholder's size): no 300x150 hole for a pending
                // or failed download (DEDUP_EDITORS A3.8).
                let pending_markup_picture = layout_image
                    .as_ref()
                    .map_or_else(|| image_ref.source_tag(), |img| img.source_tag())
                    .is_some();
                // +spec:containing-block:1da6dc - use initial CB inline size for replaced elements
                // with aspect ratio but no intrinsic size Per css-sizing-3 §5.1:
                // "use an inline size matching the corresponding dimension
                // of the initial containing block and calculate the other dimension using the
                // aspect ratio"
                let has_intrinsic = size.width > 0.0 || size.height > 0.0;
                let (width, height) = if size.width > 0.0 && size.height > 0.0 {
                    (size.width, size.height)
                } else if size.width > 0.0 {
                    (size.width, size.width / 2.0)
                } else if size.height > 0.0 {
                    // Has intrinsic height but no width — use initial CB inline dimension
                    (self.ctx.viewport_size.width, size.height)
                } else if pending_markup_picture {
                    (0.0, 0.0)
                } else {
                    // +spec:replaced-elements:43376b - 300px fallback with 2:1 ratio for replaced
                    // elements No intrinsic dimensions — cap at 300x150 per CSS
                    // 2.2 §10.3.2 +spec:width-calculation:3b0efe - auto width
                    // fallback: 300px capped to device width
                    // +spec:width-calculation:16c305 - auto height fallback: 2:1 ratio, max 150px
                    let w = self.ctx.viewport_size.width.min(300.0);
                    (w, w / 2.0)
                };
                // CSS `zoom` scales a picture's natural size like any
                // absolute length (LAYOUT7).
                let zoom = super::getters::get_effective_zoom(self.ctx.styled_dom, dom_id);
                let (width, height) = (width * zoom, height * zoom);
                // A replaced element with NO intrinsic size (e.g. a RenderImageCallback
                // <img> like the AzulPaint canvas) must behave like a VirtualView: keep
                // the 300×150 fallback as the min/max-content (so it has a sensible
                // default) but leave `preferred` as None so `flex-grow` / explicit CSS
                // can size it. A `Some(preferred)` here pins the box and defeats
                // flex-grow (the canvas was laid out 300×0 — see the VirtualView arm
                // above, which already uses None for exactly this reason). Images WITH
                // a real intrinsic size keep `preferred = Some` so they display at their
                // natural size when unconstrained.
                let (pref_w, pref_h) = if has_intrinsic {
                    (Some(width), Some(height))
                } else {
                    (None, None)
                };
                return Ok(IntrinsicSizes {
                    min_content_width: width,
                    max_content_width: width,
                    preferred_width: pref_w,
                    min_content_height: height,
                    max_content_height: height,
                    preferred_height: pref_h,
                    preferred_aspect_ratio: None,
                });
            }
        }

        match node.formatting_context {
            // A table cell is a block container (CSS 2.2 17.5.3): its content
            // is measured like a block's - as an IFC root when it holds text,
            // by its block children otherwise. Sent down the catch-all it
            // measured its LAYOUT children only, and text is not one: a
            // text-only `<td>` was (0, 0), the table's min-content pass laid
            // the cell out 0 px wide and reported its max-content width as
            // its minimum, and no column of prose ever shrank below its
            // longest line - a 220px table ran its cells 360px wide.
            FormattingContext::Block { .. } | FormattingContext::TableCell => {
                // Check if this block establishes an Inline Formatting Context (IFC).
                // Per CSS 2.2 §9.2.1.1: A block container with mixed block-level and
                // inline-level children creates anonymous block boxes to wrap the inline
                // content. So we only treat as IFC root if there are NO block-level children.
                //
                // We check the actual CSS display property, NOT formatting_context,
                // because a display:block element with only inline children gets
                // FormattingContext::Inline (meaning "establishes IFC for its children"),
                // which is different from being an inline element itself.
                let (has_block_child, has_inline_child) = self.child_levels(tree, node_index);

                // IFC root only if there are inline children and NO block children.
                // If there are block children, text nodes get anonymous block wrappers.
                let is_ifc_root = has_inline_child && !has_block_child;

                // Also check if this block has direct text content (text nodes in DOM)
                // but ONLY if there are no block-level layout children
                let has_direct_text = if has_block_child {
                    false
                } else if let Some(dom_id) = node.dom_node_id {
                    let node_hierarchy = &self.ctx.styled_dom.node_hierarchy.as_container();
                    dom_id.az_children(node_hierarchy).any(|child_id| {
                        let child_node_data =
                            &self.ctx.styled_dom.node_data.as_container()[child_id];
                        matches!(child_node_data.get_node_type(), NodeType::Text(_))
                    })
                } else {
                    false
                };

                if is_ifc_root || has_direct_text {
                    // This block is an IFC root - measure all inline content ONCE
                    self.calculate_ifc_root_intrinsic_sizes(tree, node_index)
                } else {
                    // This is a BFC root (only block children) - aggregate child sizes
                    self.calculate_block_intrinsic_sizes(tree, node_index, child_intrinsics)
                }
            }
            FormattingContext::Inline => {
                // There are THREE cases for FormattingContext::Inline:
                // 1. A Text node (NodeType::Text) - this IS the text content itself -> Needs to
                //    measure itself as an atomic inline unit
                // 2. An IFC root - a block with only inline children (has text child nodes) ->
                //    Should measure its inline content
                // 3. A true inline element (display: inline, e.g., <span>) with no text -> Returns
                //    default(0,0), measured by parent IFC root
                //
                // We distinguish by:
                // - Checking if THIS node is a Text node (case 1)
                // - Checking if this subtree contains any text (case 2)
                //
                // Why descendants, not just direct children: for `<span><a>text</a></span>`,
                // the `<span>` is a layout-tree IFC root (layout_ifc is called on it), but
                // its direct DOM children are inline elements, not text. Restricting the
                // check to direct text children would zero out the span's intrinsic width
                // even though the cell content width depends on it.
                let is_text_node = if let Some(dom_id) = node.dom_node_id {
                    let node_data = &self.ctx.styled_dom.node_data.as_container()[dom_id];
                    matches!(node_data.get_node_type(), NodeType::Text(_))
                } else {
                    false
                };

                let has_text_in_subtree = if let Some(dom_id) = node.dom_node_id {
                    subtree_contains_text(self.ctx.styled_dom, dom_id)
                } else {
                    false
                };

                // Case 4: an ANONYMOUS inline wrapper (no DOM node): the
                // run of inline content a block container with block
                // children puts in an anonymous box (`<td><i>..</i><table>`,
                // `<td>Label<div>..</div></td>`). It is the IFC root of that
                // run, so it measures it - it has no DOM node for the two
                // checks above to look at, and it came out (0, 0): the cell's
                // intrinsic width lost its inline content, and so did the
                // anonymous box's own used width in the cell's min/max-content
                // layout (`calculate_used_size_for_node` sizes a DOM-less box
                // by these intrinsics under a measurement constraint).
                let is_anonymous_wrapper = node.dom_node_id.is_none();
                // Case 3 is an inline BOX (`display: inline` after
                // blockification, e.g. a `<span>`), never a block container
                // that establishes this IFC: a `<div style="width:
                // max-content">` holding nothing but an inline-block has no
                // text anywhere and was measured 0 wide (Chrome: the
                // inline-block's width).
                let is_inline_box = !is_text_node
                    && !is_anonymous_wrapper
                    && tree
                        .warm(LayoutNodeId::new(node_index))
                        .is_some_and(|w| {
                            super::getters::is_inline_box_display(w.computed_style.display)
                        });
                if is_text_node || has_text_in_subtree || is_anonymous_wrapper || !is_inline_box {
                    // Case 1, 2 or 4: measure the inline content
                    self.calculate_ifc_root_intrinsic_sizes(tree, node_index)
                } else {
                    // Case 3: True inline element - measured by parent IFC root
                    Ok(IntrinsicSizes::default())
                }
            }
            FormattingContext::InlineBlock => {
                // Inline-block IS an atomic inline - it needs its own intrinsic size.
                // Check layout tree children AND direct DOM text children (text nodes
                // are not in the layout tree, only in the DOM). A child's LEVEL is
                // its `display` (`child_levels`): a block holding only text
                // establishes an inline formatting context of its own, yet it
                // stacks in the inline-block's flow - read by its formatting
                // context, `<div>a</div><div>b</div>` measured as the line "ab".
                let (has_block_child, has_inline_child) = self.child_levels(tree, node_index);
                let has_inline_children = has_inline_child && !has_block_child;

                let has_direct_text = if has_block_child {
                    false
                } else if let Some(dom_id) = node.dom_node_id {
                    let node_hierarchy = &self.ctx.styled_dom.node_hierarchy.as_container();
                    dom_id.az_children(node_hierarchy).any(|child_id| {
                        let child_node_data =
                            &self.ctx.styled_dom.node_data.as_container()[child_id];
                        matches!(child_node_data.get_node_type(), NodeType::Text(_))
                    })
                } else {
                    false
                };

                if has_inline_children || has_direct_text {
                    // InlineBlock with inline children - measure as IFC root.
                    // Returns content-level intrinsic sizes (no margin/padding/border).
                    // The parent adds box-model extras via calculate_block_intrinsic_sizes,
                    // and calculate_used_size_for_node adds padding+border for border-box.
                    let intrinsic = self.calculate_ifc_root_intrinsic_sizes(tree, node_index)?;

                    Ok(intrinsic)
                } else {
                    // InlineBlock with block children - aggregate like block
                    self.calculate_block_intrinsic_sizes(tree, node_index, child_intrinsics)
                }
            }
            FormattingContext::Table => {
                Ok(self.calculate_table_intrinsic_sizes(tree, node_index, child_intrinsics))
            }
            FormattingContext::Flex => {
                self.calculate_flex_intrinsic_sizes(tree, node_index, child_intrinsics)
            }
            _ => self.calculate_block_intrinsic_sizes(tree, node_index, child_intrinsics),
        }
    }

    /// Whether the layout children of `node_index` include a block-level box
    /// and an inline-level one (`(block, inline)`), read by their `display`,
    /// not their formatting context: a block holding only text establishes
    /// an inline formatting context, yet it is a block in its parent's flow.
    /// A text node is inline-level; an anonymous box (no DOM node) counts as
    /// neither.
    fn child_levels(&self, tree: &LayoutTree, node_index: usize) -> (bool, bool) {
        let mut block = false;
        let mut inline = false;
        for &child_idx in tree.children(node_index) {
            let Some(dom_id) = tree
                .get(LayoutNodeId::new(child_idx))
                .and_then(|c| c.dom_node_id)
            else {
                continue;
            };
            let node_data = &self.ctx.styled_dom.node_data.as_container()[dom_id];
            if matches!(node_data.get_node_type(), NodeType::Text(_)) {
                inline = true;
                continue;
            }
            let display = get_display_type(self.ctx.styled_dom, dom_id);
            if display.creates_block_context() {
                block = true;
            }
            if matches!(
                display,
                LayoutDisplay::Inline
                    | LayoutDisplay::InlineBlock
                    | LayoutDisplay::InlineBlockListItem
                    | LayoutDisplay::InlineFlex
                    | LayoutDisplay::InlineGrid
                    | LayoutDisplay::InlineTable
            ) {
                inline = true;
            }
        }
        (block, inline)
    }

    // +spec:intrinsic-sizing:ea2c2c - §5.1 min-content size = size as float with auto; max-content
    // = no wrapping
    /// Calculate intrinsic sizes for an IFC root (a block containing inline content).
    /// This collects ALL inline descendants' text and measures it ONCE.
    // +spec:intrinsic-sizing:8f3c0c - hanging glyphs must be excluded from intrinsic size
    // measurement
    #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/
                                               // debug-marker cast
    fn calculate_ifc_root_intrinsic_sizes(
        &mut self,
        tree: &LayoutTree,
        node_index: usize,
    ) -> Result<IntrinsicSizes> {
        // [g75] 0x60758 = how many times this IFC sizer is entered; 0x6075C = node_index of THIS
        // call.
        unsafe {
            let c = crate::az_mark_read(0x60758).wrapping_add(1);
            crate::az_mark(0x60758_u32, (c));
            crate::az_mark(0x6075C_u32, (node_index as u32));
        }
        let _p_ifc = crate::probe::Probe::span("intrinsic_ifc_root");
        // The content of a box around ONE inline box (a label around its
        // text, a block around one span) is that box's content, which was
        // measured a moment ago: under the same constraints the measure is
        // the same, so it is not made again.
        if let Some(sizes) = self.reuse_last_ifc_measure(tree, node_index) {
            return Ok(sizes);
        }
        #[cfg(test)]
        IFC_MEASURES_PER_PASS.with(|passes| {
            if let Some(measured) = passes.borrow_mut().last_mut() {
                *measured += 1;
            }
        });
        // Collect all inline content from this IFC root and its inline descendants
        // [g76] EXPLICIT match (was `?`): the g75 markers showed collect_inline_content reaching
        // its completion marker B8 (Ok at the source level) yet the IFC sizer never
        // advancing to 0xA1 — i.e. the lifted `Result<Vec<InlineContent>, LayoutError>`
        // return arrives as Err at this call site (a complex by-value Result-return
        // mis-lift). 0x60760 = 1 (Ok) / 0xEE (Err-but-B8-ran). RESILIENCE: on Err, degrade
        // to empty content (→ default intrinsic) instead of aborting the WHOLE layout with
        // InvalidTree, so the page renders and the next real blocker surfaces. g76 PROVED:
        // degrading to Vec::new() here (resilience) lets layout proceed past this
        // InvalidTree but then HANGS in the downstream actual-layout shaping (the documented g47
        // hashbrown empty-map infinite loop). So for a CLEAN (non-hanging) state we PROPAGATE the
        // Err (same as the original `?`), keeping the 0x60760 diagnostic. To chase the g47
        // hang, flip the Err arm back to `Vec::new()`. 0x60760 = 1 (Ok) / 0xEE
        // (Err-despite-B8 = the Result mis-lift). [g78] OUT-PARAM refactor: the by-value
        // `Result<Vec<InlineContent>, LayoutError>` return mis-lifted Ok→Err (g76/g77
        // PROVED it: 0x60760=0xEE despite the source reaching B8). Filling a `&mut Vec`
        // out-param and returning `Result<()>` (register-returned, NO sret-of-Vec) lifts
        // cleanly — the established M12.7 "a pointer arg lifts cleanly" pattern. 0x60760 should now
        // =1.
        // Every atomic inline goes in at its max-content contribution; the
        // ones whose min-content contribution differs are listed in
        // `shape_min_widths` for the min-content measurement below.
        let mut inline_content: Vec<InlineContent> = Vec::new();
        let mut shape_min_widths: Vec<(usize, f32)> = Vec::new();
        // The `::marker` of every list item whose first line this context
        // holds opens its content, as in the layout's own collection
        // (`fc::collect_and_measure_inline_content`): an INSIDE marker is an
        // inline box at the start of the line and takes its width, an
        // outside one hangs in the gutter (the measure gives it no width,
        // `is_hanging_marker`). The measure never held a marker, so a
        // shrink-to-fit list item with `list-style-position: inside` was as
        // wide as its text alone and the line broke, or ran out of the box.
        // Not for a marker box measured as a context of its own: it keeps
        // the sizes it had (none).
        if !crate::solver3::fc::is_marker_box(tree, node_index) {
            for marker in
                crate::solver3::fc::markers_on_first_line(tree, self.ctx.styled_dom, node_index)
            {
                crate::solver3::fc::push_marker_content(
                    self.ctx,
                    tree,
                    marker,
                    &mut inline_content,
                );
            }
        }
        let collect_result = {
            let _p = crate::probe::Probe::span("intrinsic_collect_inline");
            collect_inline_content_for_sizing(
                self.ctx,
                tree,
                node_index,
                &mut inline_content,
                &mut shape_min_widths,
            )
        };
        #[cfg(feature = "web_lift")]
        unsafe {
            crate::az_mark(
                (0x60760) as u32,
                (if collect_result.is_ok() {
                    0x00000001u32
                } else {
                    0x000000EEu32
                }) as u32,
            );
        }
        collect_result?;

        if inline_content.is_empty() {
            return Ok(IntrinsicSizes::default());
        }

        // Get pre-loaded fonts from font manager
        let loaded_fonts = self.ctx.loaded_fonts();

        // +spec:intrinsic-sizing:ae8beb - min-content = zero-width CB, max-content = infinite-width
        // CB +spec:intrinsic-sizing:8c94e2 - min-content/max-content intrinsic size
        // determination via constrained layout Use `measure_intrinsic_widths` instead of
        // two `layout_flow` passes (fix B): it runs stages 1–4 of the pipeline once
        // (logical → BiDi → shape → orient) and derives min/max-content by scanning the
        // shaped items directly. This avoids the BreakCursor line-breaking loop entirely —
        // that loop clones every ShapedCluster it inspects via `peek_next_unit` and
        // accounted for 24% of total CPU on the text_2000 stress fixture. Shaping is cached
        // at the per-item level (keyed on text+style), so the subsequent real
        // layout_flow call for this content gets pure cache hits for stages 1–3.
        // Populate the measurement constraints from the IFC root's real white-space
        // mode instead of always using defaults. With the default (Normal) the scan
        // treats every space as a break opportunity, so a white-space:nowrap / pre
        // element reports a min-content SMALLER than its true unbreakable width and
        // the flex/shrink-to-fit algorithm clips it.
        let constraints = ifc_measure_constraints(
            self.ctx.styled_dom,
            tree,
            node_index,
            self.ctx.viewport_size,
        );
        // [g79 DIAG] Probe the font state at shaping time, then convert the downstream shape_text
        // HANG (g47 hashbrown empty-map loop) → trap so the harness RETURNS and these markers are
        // readable (can't read markers from a hung wasm call). Tests the #4→#3 coupling: if
        // 0x60768(font_chain_cache.len) / 0x6076C(loaded_fonts.len) are 0, the EMPTY FONT CHAIN is
        // the ROOT of the hang (no font → allsorts builds empty hashbrown maps → RawIter loops).
        // [g82] CONDITIONAL trap: if the font_chain_cache is still EMPTY, shaping would HANG
        // (allsorts builds empty hashbrown maps → g47 RawIter loop) → trap instead so the
        // markers are readable (non-hang). If the chain is NON-empty (unique_font_keys
        // BTreeMap fix worked + populated it), PROCEED into measure → shape → text should
        // MEASURE. g81 hung (no conditional) → need to know whether the chain populated.
        // 0x60768=chain.len, 0x6076C=loaded_fonts.len, 0x60704=0xA15.
        #[cfg(feature = "web_lift")]
        {
            let cl = self.ctx.font_manager.font_chain_cache.len();
            unsafe {
                crate::az_mark((0x60768) as u32, (cl as u32) as u32);
                crate::az_mark((0x6076C) as u32, (loaded_fonts.len() as u32) as u32);
                crate::az_mark((0x60704) as u32, (0xA15u32) as u32);
            }
            // [g88] g85+g87 PROVED whack-a-mole does NOT converge: BTreeMap'd unique_font_keys
            // (chain ✓), supported_features+lookups_index (g85), ReadCache (g87) —
            // STILL HANGS. Too many hashbrown empty-map sites across
            // allsorts/std/rust-fontconfig. The ONLY convergent fix is the SYSTEMIC
            // transpiler empty-static mirror (force the lifted hashbrown ctrl-scan to read
            // 0xFF not 0x00). TEMP non-hang trap until that lands. ★ REMOVE to test the systemic
            // fix. [g93] PROCEED into shaping to test the AZ_FORCE_MIRROR_VMADDRS
            // hashbrown-EMPTY_GROUP fix. If text MEASURES → the forced const pages
            // contained EMPTY_GROUP → systemic fix found.
            let _ = (cl, loaded_fonts.len());
        }
        let (sizes, shaped) = measure_ifc_intrinsic_sizes_keeping(
            self.text_cache,
            &inline_content,
            &shape_min_widths,
            &constraints,
            &self.ctx.font_manager.font_chain_cache,
            &self.ctx.font_manager.fc_cache,
            &loaded_fonts,
            self.ctx.debug_messages,
        );
        // For the layout of this root, later in the pass
        // ([`MeasuredParagraphs`]). Not with debug messages on: shaping
        // writes them, and the layout's would be missing.
        match shaped {
            Some(shaped) if self.ctx.debug_messages.is_none() => {
                self.ctx.pass_memo.measured.keep(
                    node_index,
                    inline_content,
                    &constraints,
                    shaped,
                    self.ctx.font_manager.registered_fonts.generation(),
                );
            }
            _ => {
                self.ctx.pass_memo.measured.forget(node_index);
            }
        }
        self.last_ifc_measure = Some((
            node_index,
            IfcMeasureKey::of(&constraints),
            loaded_fonts,
            sizes,
        ));
        Ok(sizes)
    }

    /// The intrinsic sizes of the inline formatting context rooted at
    /// `node_index`, when they are the ones measured last: the root's inline
    /// content is that of its one layout child and nothing else
    /// ([`sole_inline_content_child`]), that child's context was the last one
    /// measured (`last_ifc_measure`, so nothing the collection reads has
    /// changed since), this root's style puts the same constraints into the
    /// measure ([`IfcMeasureKey`]) and the loaded faces are the ones it was
    /// shaped with. `measure_ifc_intrinsic_sizes` takes the content, the
    /// constraints and the fonts and nothing of the root, so it would return
    /// these sizes again.
    ///
    /// A text has a layout node of its own and so has the box around it; in
    /// a shrink-to-fit subtree both were collected, split into runs and
    /// measured - every label of a layer of absolutely positioned labels
    /// twice per pass, a `<div><span>text</span></div>` three times.
    ///
    /// Not with debug messages on: collecting writes one per node.
    fn reuse_last_ifc_measure(
        &mut self,
        tree: &LayoutTree,
        node_index: usize,
    ) -> Option<IntrinsicSizes> {
        // Taken: a measure that does not serve this root serves no later one
        // (the root measures itself, and the box around it asks for ITS).
        let (measured_root, key, fonts, sizes) = self.last_ifc_measure.take()?;
        if self.ctx.debug_messages.is_some() {
            return None;
        }
        if sole_inline_content_child(&*self.ctx, tree, node_index) != Some(measured_root) {
            return None;
        }
        let constraints = ifc_measure_constraints(
            self.ctx.styled_dom,
            tree,
            node_index,
            self.ctx.viewport_size,
        );
        if IfcMeasureKey::of(&constraints) != key {
            return None;
        }
        if !Arc::ptr_eq(&fonts, &self.ctx.loaded_fonts()) {
            return None;
        }
        // The box around this one may hold nothing else either.
        self.last_ifc_measure = Some((node_index, key, fonts, sizes));
        // What the measure shaped is this root's now: its layout shapes it.
        self.ctx.pass_memo.measured.hand_up(measured_root, node_index);
        Some(sizes)
    }

    // +spec:containing-block:bb0658 - percentage block-sizes behave as auto during intrinsic
    // computation (no CSS height resolution here) +spec:display-contents:84fe7f - cyclic
    // percentage contributions: percentage-sized children use auto during intrinsic sizing
    // +spec:min-max-sizing:411904 - percentage block-sizes treated as auto during intrinsic sizing
    // (content-sized CB) +spec:min-max-sizing:737e62 - percentage heights don't resolve inside
    // content-sized containing blocks
    fn calculate_block_intrinsic_sizes(
        &self,
        tree: &LayoutTree,
        node_index: usize,
        child_intrinsics: &[(usize, IntrinsicSizes)],
    ) -> Result<IntrinsicSizes> {
        let node = tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;
        let writing_mode = node
            .dom_node_id
            .map_or_else(LayoutWritingMode::default, |dom_id| {
                let node_state =
                    &self.ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
                get_writing_mode(self.ctx.styled_dom, dom_id, node_state).unwrap_or_default()
            });

        // NOTE: Text content detection is now handled in calculate_node_intrinsic_sizes
        // which calls calculate_ifc_root_intrinsic_sizes for blocks with inline content.
        // This function now only handles pure block containers (BFC roots).
        // +spec:height-calculation:d9ca8d - cyclic percentage contributions: percentage
        // min-height/max-height on children should behave as auto when computing intrinsic
        // contributions (not yet implemented)

        let mut max_child_min_cross = 0.0f32;
        let mut max_child_max_cross = 0.0f32;
        let mut total_main_size = 0.0;
        // Track margins for CSS 2.2 §8.3.1 collapsing in the block direction.
        // Block margins collapse between siblings (max instead of sum) and
        // parent-child margins can escape (first/last child).
        let mut last_margin_main_end = 0.0f32;
        let mut is_first_child = true;
        let mut marker_main_size = 0.0f32;

        // Where the next child's entry is expected in `child_intrinsics`
        // (`intrinsic_of_child`).
        let mut next_entry = 0usize;
        for &child_index in tree.children(node_index) {
            if let Some(child_intrinsic) =
                intrinsic_of_child(child_intrinsics, &mut next_entry, child_index)
            {
                // +spec:intrinsic-sizing:ed72bb - intrinsic contributions based on outer size, auto
                // margins as zero
                let child_node = tree.get(LayoutNodeId::new(child_index));
                // A child out of the flow adds nothing: not its margin,
                // border and padding around the zero sizes the walk handed
                // over for it, and no place among the collapsing margins of
                // the children in flow (`adds_nothing_to_its_parent`).
                if adds_nothing_to_its_parent(
                    self.ctx.styled_dom,
                    tree,
                    child_index,
                    child_node.and_then(|n| n.dom_node_id),
                ) {
                    continue;
                }
                let (cross_extras, main_border_padding, main_margin_start, main_margin_end) =
                    child_node.map_or((0.0, 0.0, 0.0, 0.0), |cn| {
                        let bp = cn.box_props.unpack();
                        let h = bp.margin.left
                            + bp.margin.right
                            + bp.border.left
                            + bp.border.right
                            + bp.padding.left
                            + bp.padding.right;
                        let v_bp =
                            bp.border.top + bp.border.bottom + bp.padding.top + bp.padding.bottom;
                        match writing_mode {
                            LayoutWritingMode::HorizontalTb => {
                                (h, v_bp, bp.margin.top, bp.margin.bottom)
                            }
                            _ => (v_bp, h, bp.margin.left, bp.margin.right),
                        }
                    });

                let (child_min_cross, child_max_cross, child_border_box_main) = match writing_mode {
                    LayoutWritingMode::HorizontalTb => (
                        child_intrinsic.min_content_width + cross_extras,
                        child_intrinsic.max_content_width + cross_extras,
                        child_intrinsic.max_content_height + main_border_padding,
                    ),
                    _ => (
                        child_intrinsic.min_content_height + cross_extras,
                        child_intrinsic.max_content_height + cross_extras,
                        child_intrinsic.max_content_width + main_border_padding,
                    ),
                };

                max_child_min_cross = max_child_min_cross.max(child_min_cross);
                max_child_max_cross = max_child_max_cross.max(child_max_cross);

                // A `::marker` with no line box to ride is laid out at the
                // item's content start, out of the flow (`fc::layout_bfc`):
                // the item is as tall as the taller of it and the blocks,
                // never their sum. (One on a line contributes nothing at
                // all: `calculate_intrinsic_recursive` zeroes it.) An
                // OUTSIDE marker only: an inside one is a line of the flow
                // and adds up like a block.
                if crate::solver3::fc::is_outside_marker(tree, self.ctx.styled_dom, child_index) {
                    marker_main_size = marker_main_size.max(child_border_box_main);
                    continue;
                }

                // CSS 2.2 §8.3.1 margin collapsing for intrinsic sizing:
                // - First child's margin-start can escape (don't add to total)
                // - Between siblings: collapsed gap = max(prev_end, curr_start)
                // - Last child's margin-end can escape (don't add to total)
                if is_first_child {
                    is_first_child = false;
                    // First child: top margin may escape, don't add it
                } else {
                    // Sibling gap: collapsed margin between prev bottom and current top
                    let collapsed_gap = crate::solver3::fc::collapse_margins(
                        last_margin_main_end,
                        main_margin_start,
                    );
                    total_main_size += collapsed_gap;
                }

                total_main_size += child_border_box_main;
                last_margin_main_end = main_margin_end;
            }
        }
        // Last child's margin-end may escape — don't add it to total_main_size
        let total_main_size = f32::max(total_main_size, marker_main_size);

        let (min_width, max_width, min_height, max_height) = match writing_mode {
            LayoutWritingMode::HorizontalTb => (
                max_child_min_cross,
                max_child_max_cross,
                total_main_size,
                total_main_size,
            ),
            _ => (
                total_main_size,
                total_main_size,
                max_child_min_cross,
                max_child_max_cross,
            ),
        };

        Ok(IntrinsicSizes {
            min_content_width: min_width,
            max_content_width: max_width,
            preferred_width: None,
            min_content_height: min_height,
            max_content_height: max_height,
            preferred_height: None,
            preferred_aspect_ratio: None,
        })
    }

    // The max-content main size is the sum of items' max-content contributions.
    // The min-content main size of a single-line flex container is the sum of items'
    // min-content contributions. For multi-line, it is the largest min-content contribution.
    // Auto margins on flex items are treated as 0 for this computation.
    fn calculate_flex_intrinsic_sizes(
        &self,
        tree: &LayoutTree,
        node_index: usize,
        child_intrinsics: &[(usize, IntrinsicSizes)],
    ) -> Result<IntrinsicSizes> {
        let node = tree
            .get(LayoutNodeId::new(node_index))
            .ok_or(LayoutError::InvalidTree)?;

        // Determine flex-direction to know if main axis is horizontal or vertical
        let is_row = node.dom_node_id.is_none_or(|dom_id| {
            let node_state =
                &self.ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
            match get_flex_direction(self.ctx.styled_dom, dom_id, node_state) {
                MultiValue::Exact(dir) => matches!(
                    dir,
                    LayoutFlexDirection::Row | LayoutFlexDirection::RowReverse
                ),
                _ => true, // default is row
            }
        });

        let mut sum_main_min: f32 = 0.0;
        let mut sum_main_max: f32 = 0.0;
        let mut max_main_min: f32 = 0.0;
        let mut max_cross_min: f32 = 0.0;
        let mut max_cross_max: f32 = 0.0;

        // Where the next child's entry is expected in `child_intrinsics`
        // (`intrinsic_of_child`).
        let mut next_entry = 0usize;
        for &child_index in tree.children(node_index) {
            if let Some(child_intrinsic) =
                intrinsic_of_child(child_intrinsics, &mut next_entry, child_index)
            {
                // An absolutely positioned child of a flex container is no
                // flex item (CSS Flexbox 4.1): it adds nothing, its margin,
                // border and padding included (`adds_nothing_to_its_parent`).
                if adds_nothing_to_its_parent(
                    self.ctx.styled_dom,
                    tree,
                    child_index,
                    tree.get(LayoutNodeId::new(child_index))
                        .and_then(|n| n.dom_node_id),
                ) {
                    continue;
                }
                // A flex item contributes its OUTER size (CSS Flexbox 9.9.1,
                // the min / max-content contributions): its content plus its
                // padding, border and margins - as the block aggregation
                // adds them. Summing bare content sizes made a flex
                // container too small for children with a box: a text field
                // (1px border, 1px padding) in a body column came out 4px
                // short, the body's height was fixed from it and the flex
                // algorithm squeezed the field back to its min-height - an
                // app's 24px font never reached the field's height.
                let (extra_w, extra_h) = tree
                    .get(LayoutNodeId::new(child_index))
                    .map_or((0.0, 0.0), |cn| {
                        let bp = cn.box_props.unpack();
                        (
                            bp.margin.left
                                + bp.margin.right
                                + bp.border.left
                                + bp.border.right
                                + bp.padding.left
                                + bp.padding.right,
                            bp.margin.top
                                + bp.margin.bottom
                                + bp.border.top
                                + bp.border.bottom
                                + bp.padding.top
                                + bp.padding.bottom,
                        )
                    });
                let (child_main_min, child_main_max, child_cross_min, child_cross_max) = if is_row {
                    (
                        child_intrinsic.min_content_width + extra_w,
                        child_intrinsic.max_content_width + extra_w,
                        child_intrinsic.min_content_height + extra_h,
                        child_intrinsic.max_content_height + extra_h,
                    )
                } else {
                    (
                        child_intrinsic.min_content_height + extra_h,
                        child_intrinsic.max_content_height + extra_h,
                        child_intrinsic.min_content_width + extra_w,
                        child_intrinsic.max_content_width + extra_w,
                    )
                };

                sum_main_max += child_main_max;
                sum_main_min += child_main_min;
                // For multi-line min-content, track the largest single item
                max_main_min = max_main_min.max(child_main_min);

                // Cross axis: largest child determines the container's cross size
                max_cross_min = max_cross_min.max(child_cross_min);
                max_cross_max = max_cross_max.max(child_cross_max);
            }
        }

        // For single-line (nowrap), min-content = sum; for multi-line (wrap), min-content = max
        // Default flex-wrap is nowrap (single-line)
        let is_single_line = node.dom_node_id.is_none_or(|dom_id| {
            let node_state =
                &self.ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
            // The compact slot at rest - what the layout itself reads for
            // the container (`taffy_bridge`) - and the cascade in any other
            // state; it was a cascade lookup per flex container.
            !matches!(
                crate::solver3::getters::get_wrap(self.ctx.styled_dom, dom_id, node_state),
                MultiValue::Exact(
                    LayoutFlexWrap::Wrap | LayoutFlexWrap::WrapReverse
                )
            )
        });

        let min_main = if is_single_line {
            sum_main_min
        } else {
            max_main_min
        };
        let max_main = sum_main_max;

        if is_row {
            Ok(IntrinsicSizes {
                min_content_width: min_main,
                max_content_width: max_main,
                preferred_width: None,
                min_content_height: max_cross_min,
                max_content_height: max_cross_max,
                preferred_height: None,
                preferred_aspect_ratio: None,
            })
        } else {
            Ok(IntrinsicSizes {
                min_content_width: max_cross_min,
                max_content_width: max_cross_max,
                preferred_width: None,
                min_content_height: min_main,
                max_content_height: max_main,
                preferred_height: None,
                preferred_aspect_ratio: None,
            })
        }
    }

    /// Calculate intrinsic sizes for a table element: its columns' min- and
    /// max-content (the cells', a constrained column's fixed width, the
    /// percentage-aware max of CSS Tables 3 3.9.1 - `table_width`), the cell
    /// spacing, and at least its caption's min-content (CAPMIN, CSS 2.1
    /// 17.5.2.2). Content-box sizes, like every intrinsic size here.
    /// +spec:table-layout:93b13c - shrink-to-fit for tables uses intrinsic sizing
    #[allow(clippy::cast_precision_loss)] // column / span counts
    fn calculate_table_intrinsic_sizes(
        &mut self,
        tree: &LayoutTree,
        node_index: usize,
        child_intrinsics: &[(usize, IntrinsicSizes)],
    ) -> IntrinsicSizes {
        use super::table_width::{
            clamp_percentages, column_element_widths, specified_width, table_min_max,
            ColumnAccumulator, SpecifiedWidth,
        };

        // A child's intrinsic sizes: the ones the caller passed, else the
        // ones the bottom-up pass stored on it. A cell's stored sizes are its
        // content's whatever kind it is - a nested table, a paragraph, an
        // image - where measuring every cell as an inline formatting context
        // (as this did) saw nothing of a table in a cell, so an outer table
        // came out narrower than the table it holds.
        let stored = |idx: usize| -> Option<IntrinsicSizes> {
            child_intrinsics
                .iter()
                .find(|(k, _)| *k == idx)
                .map(|(_, v)| *v)
                .or_else(|| tree.warm(LayoutNodeId::new(idx)).and_then(|w| w.intrinsic_sizes))
        };

        // The captions beside the grid: the table is never narrower than
        // the widest caption's min-content (CAPMIN).
        let mut caption_min = 0.0f32;
        for &child_idx in tree.children(node_index) {
            let Some(child) = tree.get(LayoutNodeId::new(child_idx)) else {
                continue;
            };
            if matches!(child.formatting_context, FormattingContext::TableCaption) {
                let bp = child.box_props.unpack();
                let extras = bp.margin.left
                    + bp.margin.right
                    + bp.border.left
                    + bp.border.right
                    + bp.padding.left
                    + bp.padding.right;
                let cap = stored(child_idx).unwrap_or_default();
                caption_min = caption_min.max(cap.min_content_width + extras);
            }
        }

        // The grid exactly as the table's layout places it
        // (`fc::analyze_table_structure`: visual row order, a cell under a
        // rowspan in the next free column - counting `col += span` per row put
        // it on top of the rowspan cell).
        let Ok(mut grid) = super::fc::analyze_table_structure(tree, node_index, &*self.ctx) else {
            return IntrinsicSizes::default();
        };
        let (h_spacing, v_spacing) =
            super::fc::resolve_table_border_spacing(&*self.ctx, tree, node_index);
        grid.h_spacing = h_spacing;
        grid.v_spacing = v_spacing;

        // A one-column cell goes to its column with its `width`; a spanning
        // cell is spread over its columns once every one-column cell is in,
        // by increasing span (the layout's rule,
        // `table_width::distribute_spanning_cell`).
        let mut columns = vec![ColumnAccumulator::default(); grid.columns.len()];
        let mut spanning: Vec<(super::fc::TableCellInfo, f32, f32)> = Vec::new();
        let mut row_heights = vec![0.0f32; grid.num_rows];
        let mut tall: Vec<(usize, usize, f32)> = Vec::new();
        for cell in &grid.cells {
            let cell_intrinsic = stored(cell.node_index).unwrap_or_default();
            // A cell nothing measured yet: measure its inline content.
            let cell_is = if cell_intrinsic.max_content_width > 0.0 {
                cell_intrinsic
            } else {
                self.calculate_ifc_root_intrinsic_sizes(tree, cell.node_index)
                    .unwrap_or_default()
            };

            // Add cell box-model extras (in the collapsing model the cell's
            // border is already its half of each collapsed edge)
            let cell_node = tree.get(LayoutNodeId::new(cell.node_index));
            let (h_extras, v_extras) = cell_node.map_or((0.0, 0.0), |cn| {
                let bp = cn.box_props.unpack();
                (
                    bp.padding.left + bp.padding.right + bp.border.left + bp.border.right,
                    bp.padding.top + bp.padding.bottom + bp.border.top + bp.border.bottom,
                )
            });

            let cell_min = cell_is.min_content_width + h_extras;
            let cell_max = cell_is.max_content_width + h_extras;
            let cell_h = cell_is.max_content_height + v_extras;

            if cell.colspan == 1 {
                if let Some(column) = columns.get_mut(cell.column) {
                    let width = cell_node.and_then(|cn| cn.dom_node_id).map_or(
                        SpecifiedWidth::Auto,
                        |dom| specified_width(self.ctx.styled_dom, dom, h_extras),
                    );
                    column.add_cell(cell_min, cell_max, width);
                }
            } else {
                spanning.push((*cell, cell_min, cell_max));
            }
            if cell.rowspan == 1 {
                if let Some(h) = row_heights.get_mut(cell.row) {
                    *h = h.max(cell_h);
                }
            } else {
                tall.push((cell.row, cell.rowspan, cell_h));
            }
        }

        // The `<col>` / `<colgroup>` widths of the columns the cells made.
        for (accumulator, width) in columns
            .iter_mut()
            .zip(column_element_widths(
                self.ctx.styled_dom,
                tree,
                &grid.column_boxes,
                grid.columns.len(),
            ))
        {
            accumulator.add_width(width);
        }

        let mut cons: Vec<_> = columns.into_iter().map(ColumnAccumulator::finish).collect();
        // Each spanning cell widens the columns it spans by what they lack
        // together, inside the spacing between them, its own `width`
        // included, the auto columns first - the layout's own rule.
        spanning.sort_by_key(|(cell, _, _)| cell.colspan);
        for (cell, cell_min, cell_max) in spanning {
            let width = tree
                .get(LayoutNodeId::new(cell.node_index))
                .and_then(|cn| {
                    let dom_id = cn.dom_node_id?;
                    let bp = cn.box_props.unpack();
                    let h_extras =
                        bp.padding.left + bp.padding.right + bp.border.left + bp.border.right;
                    Some(specified_width(self.ctx.styled_dom, dom_id, h_extras))
                })
                .unwrap_or(SpecifiedWidth::Auto);
            super::table_width::distribute_spanning_cell(
                &mut cons,
                cell.column,
                cell.colspan,
                cell_min,
                cell_max,
                width,
                h_spacing,
                &grid.collapsed_columns,
            );
        }
        clamp_percentages(&mut cons);

        let (columns_min, columns_max) = table_min_max(&cons);
        // The cell spacing: one per gutter, the outer two included (0 in
        // the collapsing model).
        let spacing = if cons.is_empty() {
            0.0
        } else {
            h_spacing * (cons.len() + 1) as f32
        };
        // A FIXED table's minimum is its own width or its columns' (CSS 2.2
        // 17.5.2.1), never its content's: the fixed layout does not read the
        // cells, so their padding or a long word does not widen it.
        let min_width = super::fc::fixed_table_content_width(&*self.ctx, tree, node_index, &grid)
            .unwrap_or(columns_min + spacing)
            .max(caption_min);
        let max_width = (columns_max + spacing).max(caption_min).max(min_width);

        // A cell spanning rows that are shorter than it grows the last one;
        // the rows are `rows + 1` vertical spacings apart.
        for (row, span, cell_h) in tall {
            let end = (row + span).min(row_heights.len());
            if end <= row {
                continue;
            }
            let have: f32 = row_heights[row..end].iter().sum::<f32>()
                + v_spacing * (end - row - 1) as f32;
            if cell_h > have {
                row_heights[end - 1] += cell_h - have;
            }
        }
        let total_height = row_heights.iter().sum::<f32>()
            + if row_heights.is_empty() {
                0.0
            } else {
                v_spacing * (row_heights.len() + 1) as f32
            };

        IntrinsicSizes {
            min_content_width: min_width,
            max_content_width: max_width,
            min_content_height: total_height,
            max_content_height: total_height,
            preferred_width: None,
            preferred_height: None,
            preferred_aspect_ratio: None,
        }
    }
}

/// Gathers all inline content for the intrinsic sizing pass.
///
/// This function recursively collects text and inline-level content according to
/// CSS Sizing Level 3, Section 4.1: "Intrinsic Sizes"
/// <https://www.w3.org/TR/css-sizing-3/#intrinsic-sizes>
///
/// For inline formatting contexts, we need to gather:
/// 1. Text nodes (inline content)
/// 2. Inline-level boxes (display: inline, inline-block, etc.)
/// 3. Atomic inline-level elements (replaced elements like images)
///
/// The key difference from `collect_and_measure_inline_content` in fc.rs is that
/// this version is used for intrinsic sizing (calculating min/max-content widths)
/// before the actual layout pass, so it must recursively gather content from
/// inline descendants without laying them out first.
fn collect_inline_content_for_sizing<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    ifc_root_index: usize,
    out: &mut Vec<InlineContent>,
    min_widths: &mut Vec<(usize, f32)>,
) -> Result<()> {
    debug_log!(
        ctx,
        "Collecting inline content from node {} for intrinsic sizing",
        ifc_root_index
    );

    // [g78] fill the caller's out-param (was a local Vec returned by value → Ok→Err mis-lift).
    // Recursively collect inline content from this node and its inline descendants
    collect_inline_content_recursive(ctx, tree, ifc_root_index, out, min_widths)?;
    // [g73] B8 = top-level recursion returned Ok (collect_inline_content complete).
    unsafe {
        crate::az_mark(0x6071C_u32, (0xB8u32));
    }
    debug_log!(
        ctx,
        "Collected {} inline content items from node {}",
        out.len(),
        ifc_root_index
    );

    Ok(())
}

/// Recursive helper for collecting inline content.
///
/// According to CSS Sizing Level 3, the intrinsic size of an inline formatting context
/// is based on all inline-level content, including text in nested inline elements.
///
/// This function:
/// - Collects text from the current node if it's a text node
/// - Collects text from DOM children (text nodes may not be in layout tree)
/// - Recursively collects from inline children (display: inline)
/// - Treats non-inline children as atomic inline-level boxes
#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker
                                           // cast
fn collect_inline_content_recursive<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    node_index: usize,
    content: &mut Vec<InlineContent>,
    min_widths: &mut Vec<(usize, f32)>,
) -> Result<()> {
    // [g75] capture node_index of EVERY recursion entry (0x60754) and mark the entry-tree.get
    // FAILURE distinctly (inline-phase=0xBAD) so a node_index that fails HERE (before B1) is
    // visible even though a PRIOR successful call already wrote B8. This is the suspected
    // InvalidTree site (phase stuck at 0xA0 + B8 reached ⇒ a 2nd IFC call fails at this get).
    unsafe {
        crate::az_mark(0x60754_u32, (node_index as u32));
    }
    let Some(node) = tree.get(LayoutNodeId::new(node_index)) else {
        unsafe {
            crate::az_mark(0x6071C_u32, (0xBADu32));
        }
        return Err(LayoutError::InvalidTree);
    };

    // CRITICAL FIX: Text nodes may exist in the DOM but not as separate layout nodes!
    // We need to check the DOM children for text content.
    let Some(dom_id) = node.dom_node_id else {
        // No DOM ID means this is a synthetic node, skip text extraction
        return process_layout_children(ctx, tree, node_index, content, min_widths);
    };

    // First check if THIS node is a text node
    if let Some(text) = extract_text_from_node(ctx.styled_dom, dom_id) {
        let style_props = text_run_style(ctx, tree, dom_id);
        debug_log!(ctx, "Found text in node {}: '{}'", node_index, text);
        // Use split_text_for_whitespace to correctly handle white-space: pre with \n
        let text_items = split_text_for_whitespace(ctx.styled_dom, dom_id, &text, &style_props);
        content.extend(text_items);
    }

    // CRITICAL: Also check DOM children for text nodes!
    // Text nodes are often not represented as separate layout nodes.
    // However, we must SKIP children that already have a layout tree entry,
    // because those will be handled by process_layout_children() below.
    // Without this guard, text nodes present in both DOM and layout tree
    // get collected twice, causing inline-block containers to be ~2x too wide.
    let node_hierarchy = &ctx.styled_dom.node_hierarchy.as_container();
    for child_id in dom_id.az_children(node_hierarchy) {
        // Skip DOM children that have layout tree nodes - they will be
        // processed via process_layout_children -> collect_inline_content_recursive
        if tree.dom_to_layout.contains_key(&child_id) {
            continue;
        }
        // Check if this DOM child is a text node
        let child_dom_node = &ctx.styled_dom.node_data.as_container()[child_id];
        if let NodeType::Text(text_data) = child_dom_node.get_node_type() {
            let text = text_data.as_str().to_string();
            let style_props = text_run_style(ctx, tree, child_id);
            debug_log!(
                ctx,
                "Found text in DOM child of node {}: '{}'",
                node_index,
                text
            );
            // Use split_text_for_whitespace to correctly handle white-space: pre with \n
            let text_items =
                split_text_for_whitespace(ctx.styled_dom, child_id, &text, &style_props);
            content.extend(text_items);
        }
    }
    // [g73] B6 = DOM-children loop done (about to process_layout_children).
    unsafe {
        crate::az_mark(0x6071C_u32, (0xB6u32));
    }

    process_layout_children(ctx, tree, node_index, content, min_widths)
}

/// The style the runs of the text node `text_id` carry in its line, the
/// same one the line layout gives them
/// (`fc::collect_inline_span_recursive`): the text of an inline box takes
/// the BOX's style - its border, padding and horizontal margins are not
/// inherited, yet they belong to its runs and widen the line - any other
/// text its own (memoised) style. The box's style carries the chain of
/// inline boxes around the text ([`inline_box_chain`]), by which the line
/// tells the boxes apart (`inline_offsets` in text3's `position_one_line`).
///
/// A parent the layout blockified (a `<span>` that is a flex item, a float,
/// an absolutely positioned box) is no inline box although its `display`
/// says `inline`: it is the block holding the text, its padding and border
/// are its box's and count once, there.
fn text_run_style<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    text_id: NodeId,
) -> Arc<StyleProperties> {
    let viewport = azul_css::props::basic::PhysicalSize::new(
        ctx.viewport_size.width,
        ctx.viewport_size.height,
    );
    let inline_box = ctx.styled_dom.node_hierarchy.as_container()[text_id]
        .parent_id()
        .filter(|&parent| {
            super::getters::is_inline_box_display(
                get_display_property(ctx.styled_dom, Some(parent)).unwrap_or_default(),
            ) && !laid_out_as_block(tree, parent)
        });
    match inline_box {
        Some(parent) => {
            let mut style = get_style_properties_with(
                Some(&mut ctx.style_cache.font_stacks),
                ctx.styled_dom,
                parent,
                ctx.system_style.as_ref(),
                viewport,
            );
            style.inline_boxes = inline_box_chain(ctx, tree, parent, text_id);
            Arc::new(style)
        }
        None => crate::solver3::getters::get_style_properties_cached(
            &mut ctx.style_cache,
            ctx.styled_dom,
            text_id,
            ctx.system_style.as_ref(),
            viewport,
        ),
    }
}

/// The inline boxes around `content` (a text node or a span), starting at
/// the inline box `innermost`, that move the pen, the outermost first: the
/// same chain the line layout gives its runs
/// (`fc::collect_inline_span_recursive`), walked up from the box to the
/// first ancestor that is no inline box. A box broken around a block it
/// holds has its start edge only on its first part and its end edge only on
/// its last (`layout_tree::inline_box_split_around`, relative to `content`).
pub(crate) fn inline_box_chain<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    innermost: NodeId,
    content: NodeId,
) -> Arc<[crate::text3::cache::InlineBoxEdge]> {
    let viewport = azul_css::props::basic::PhysicalSize::new(
        ctx.viewport_size.width,
        ctx.viewport_size.height,
    );
    let mut boxes = Vec::new();
    let mut node = Some(innermost);
    while let Some(id) = node {
        let is_inline_box = super::getters::is_inline_box_display(
            get_display_property(ctx.styled_dom, Some(id)).unwrap_or_default(),
        ) && !laid_out_as_block(tree, id);
        if !is_inline_box {
            break;
        }
        let style = crate::solver3::getters::get_style_properties_cached(
            &mut ctx.style_cache,
            ctx.styled_dom,
            id,
            ctx.system_style.as_ref(),
            viewport,
        );
        if let Some(mut edge) = crate::text3::cache::InlineBoxEdge::of(id, &style) {
            let (goes_on_before, goes_on_after) =
                crate::solver3::layout_tree::inline_box_split_around(ctx.styled_dom, id, content);
            if goes_on_before {
                edge.left = 0.0;
            }
            if goes_on_after {
                edge.right = 0.0;
            }
            boxes.push(edge);
        }
        node = ctx.styled_dom.node_hierarchy.as_container()[id].parent_id();
    }
    boxes.reverse();
    boxes.into()
}

/// Whether the layout made `dom_id` a block-level box although its
/// `display` is `inline` (CSS Display 3, 2.7: a flex or grid item, a float,
/// an absolutely positioned box): its layout node holds the display it got.
fn laid_out_as_block(tree: &LayoutTree, dom_id: NodeId) -> bool {
    tree.dom_to_layout
        .get(&dom_id)
        .and_then(|nodes| nodes.first())
        .and_then(|&node| tree.warm(node))
        .is_some_and(|w| !super::getters::is_inline_box_display(w.computed_style.display))
}

/// Helper to process layout tree children for inline content collection.
///
/// An atomic inline child goes in as a rectangle of its MAX-content
/// contribution; when its MIN-content contribution differs, that one is
/// recorded in `min_widths` as `(index into content, width)`, for the
/// min-content measurement of the IFC
/// ([`atomic_inline_width_contributions`]).
#[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker cast
#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
fn process_layout_children<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    node_index: usize,
    content: &mut Vec<InlineContent>,
    min_widths: &mut Vec<(usize, f32)>,
) -> Result<()> {
    // [g73] PLC entry: 0x60708 = 0xC0<<24 | node_index (which node's children we process).
    unsafe {
        crate::az_mark(
            0x60708_u32,
            (0xC000_0000_u32 | (node_index as u32 & 0x00FF_FFFF)),
        );
    }
    // Process layout tree children (these are elements with layout properties)
    for &child_index in tree.children(node_index) {
        // [g73] PLC loop: 0x6070C = current child_index being processed.
        unsafe {
            crate::az_mark(0x6070C_u32, (child_index as u32));
        }
        // 2026-06-02: was `.ok_or(LayoutError::InvalidTree)?` — a stray/invalid child_index in
        // tree.children (likely a Text node mis-listed during reconcile, since Text is INLINE
        // content not a layout-tree node) aborted the WHOLE intrinsic-sizing pass with
        // InvalidTree BEFORE the inline text got measured → label height 0. Skip gracefully so
        // measurement continues (the inline text is collected separately above, at the
        // collect_inline_content_recursive DOM-children loop). REAL fix = reconcile not listing it.
        let Some(child_node) = tree.get(LayoutNodeId::new(child_index)) else {
            continue;
        };
        let Some(child_dom_id) = child_node.dom_node_id else {
            continue;
        };

        // A `<br>` is a forced line break (CSS Sizing 3 5.1: it still ends
        // a line of the max-content), as the layout's own inline collection
        // emits it (`fc::collect_and_measure_inline_content`). Entered as an
        // empty inline it emitted nothing, and the lines on either side were
        // measured as one: a table column of "item<br/>note" took both.
        if matches!(
            ctx.styled_dom.node_data.as_container()[child_dom_id].get_node_type(),
            NodeType::Br
        ) {
            content.push(InlineContent::LineBreak(crate::text3::cache::InlineBreak {
                break_type: crate::text3::cache::BreakType::Hard,
                clear: crate::text3::cache::ClearType::None,
                content_index: content.len(),
            }));
            continue;
        }

        // An out-of-flow child (position: absolute / fixed) takes no room in
        // the lines and contributes nothing to the IFC's min- or max-content
        // width (CSS 2.2 10.3.7, CSS Sizing 3 section 5) - the same skip as
        // the line layout's own collection (`fc::collect_and_measure_inline_
        // content`). Its OWN intrinsic sizes are stored on its node (for its
        // shrink-to-fit width), and entered here as an atomic inline they
        // widened the line: a flora tab grew by its hung curves and run-outs
        // (18 + 18 + 34 + 34 px).
        if matches!(
            get_position_type(ctx.styled_dom, Some(child_dom_id)),
            LayoutPosition::Absolute | LayoutPosition::Fixed
        ) {
            continue;
        }

        let display = get_display_property(ctx.styled_dom, Some(child_dom_id));

        // CSS Sizing Level 3: Inline-level boxes participate in the IFC
        if super::getters::is_inline_box_display(display.unwrap_or_default()) {
            // Recursively collect content from inline children
            // This is CRITICAL for proper intrinsic width calculation!
            debug_log!(ctx, "Recursing into inline child at node {}", child_index);
            collect_inline_content_recursive(ctx, tree, child_index, content, min_widths)?;
        } else {
            // Non-inline children are treated as atomic inline-level boxes
            // (e.g., inline-block, images, floats)
            // Their intrinsic size must have been calculated in the bottom-up pass
            let intrinsic_sizes = tree
                .warm(LayoutNodeId::new(child_index))
                .and_then(|w| w.intrinsic_sizes)
                .unwrap_or_default();

            // CSS 2.2 § 10.3.9: For inline-block elements with explicit CSS width/height,
            // use the CSS-defined values instead of intrinsic sizes.
            let node_state =
                &ctx.styled_dom.styled_nodes.as_container()[child_dom_id].styled_node_state;
            let css_width = get_css_width(ctx.styled_dom, child_dom_id, node_state);
            let css_height = get_css_height(ctx.styled_dom, child_dom_id, node_state);

            // +spec:containing-block:495930 - percentages in intrinsic sizing fall back to
            // intrinsic contribution (css-sizing-3 §5.2.1)
            // +spec:containing-block:5246c0 - cyclic percentage: when containing block size
            // depends on this box's intrinsic contribution, percentages fall back to
            // intrinsic size +spec:containing-block:598124 - cyclic
            // percentage contributions use intrinsic size
            // +spec:height-calculation:ca9f19 - percentage-sized boxes use intrinsic size
            // as contribution during intrinsic sizing
            // +spec:width-calculation:7a384a - percentage-sized boxes behave as width:auto
            // for intrinsic contributions (cyclic percentage)
            // Its min- and max-content contributions: the margin box under
            // each constraint (the stored intrinsic sizes already carry a
            // definite `width` - em/rem resolved against the element's own
            // and the root font-size - and the `min-width` / `max-width`
            // clamp; a percentage width behaves as auto here).
            // The shape is the max-content one; the min-content one, when
            // it differs, is kept for the IFC's min-content measurement.
            let (min_contribution, used_width) = atomic_inline_width_contributions(
                &css_width,
                &intrinsic_sizes,
                &child_node.box_props.unpack(),
            );
            if (used_width - min_contribution).abs() > 0.01 {
                min_widths.push((content.len(), min_contribution));
            }

            // +spec:containing-block:5145c5 - percentage block-size ignored in content-sized
            // containing blocks during intrinsic sizing Resolve CSS height - use
            // explicit value if set, otherwise fall back to intrinsic
            let used_height = match css_height {
                MultiValue::Exact(LayoutHeight::Px(px)) => {
                    // +spec:containing-block:7d5e79 - percentages behave as auto when containing
                    // block height is auto (cyclic percentage contribution)
                    // +spec:height-calculation:7d807b - css-sizing-3 §5.2.1: percentage heights
                    // behave as auto during intrinsic sizing (cyclic percentage contribution)
                    // Resolve em/rem against the element's own + root font-size (see width above).
                    let em = get_element_font_size(ctx.styled_dom, child_dom_id, node_state);
                    let rem = super::getters::get_root_font_size(ctx.styled_dom, node_state);
                    super::calc::resolve_pixel_value_no_percent(&px, em, rem)
                        .map_or(intrinsic_sizes.max_content_height, |v| {
                            super::getters::zoomed_length(
                                ctx.styled_dom,
                                child_dom_id,
                                px.metric,
                                v,
                            )
                        })
                }
                // is equivalent to automatic size
                MultiValue::Exact(LayoutHeight::MinContent) => intrinsic_sizes.max_content_height,
                // is equivalent to automatic size
                MultiValue::Exact(LayoutHeight::MaxContent) => intrinsic_sizes.max_content_height,
                MultiValue::Exact(LayoutHeight::FitContent(_)) => {
                    intrinsic_sizes.max_content_height
                }
                _ => intrinsic_sizes.max_content_height,
            };

            debug_log!(
                ctx,
                "Found atomic inline child at node {}: display={:?}, intrinsic_width={}, \
                 used_width={}, css_width={:?}",
                child_index,
                display,
                intrinsic_sizes.max_content_width,
                used_width,
                css_width
            );

            // Represent as a rectangular shape with the resolved dimensions
            content.push(InlineContent::Shape(InlineShape {
                shape_def: ShapeDefinition::Rectangle {
                    size: crate::text3::cache::Size {
                        width: used_width,
                        height: used_height,
                    },
                    corner_radius: None,
                },
                fill: None,
                stroke: None,
                baseline_offset: used_height,
                alignment: crate::solver3::getters::get_vertical_align_for_node(
                    ctx.styled_dom,
                    child_dom_id,
                    azul_css::props::basic::PhysicalSize::new(
                        ctx.viewport_size.width,
                        ctx.viewport_size.height,
                    ),
                ),
                source_node_id: Some(child_dom_id),
            }));
        }
    }

    Ok(())
}

/// The layout child of `node_index` whose inline content is ALL the inline
/// content [`collect_inline_content_recursive`] collects for `node_index` -
/// the same items in the same order, the same `min_widths` - or `None` when
/// that cannot be told without collecting.
///
/// It can be told when the node adds nothing of its own (it is no text node,
/// and none of its DOM children without a layout node is one: the two things
/// that function adds before it walks the layout children) and
/// [`process_layout_children`] does one thing with the node's one layout
/// child: recurse into it (the box of a DOM node, no `<br>`, in flow, an
/// inline box by its `display`). Each test here is a test made there.
fn sole_inline_content_child<T: ParsedFontTrait>(
    ctx: &LayoutContext<'_, T>,
    tree: &LayoutTree,
    node_index: usize,
) -> Option<usize> {
    let node = tree.get(LayoutNodeId::new(node_index))?;
    let &[child_index] = tree.children(node_index) else {
        return None;
    };
    // A marker on this context's first line is content the child's does not
    // hold (`calculate_ifc_root_intrinsic_sizes`).
    if !crate::solver3::fc::is_marker_box(tree, node_index)
        && !crate::solver3::fc::markers_on_first_line(tree, ctx.styled_dom, node_index).is_empty()
    {
        return None;
    }
    let node_data = ctx.styled_dom.node_data.as_container();
    if let Some(dom_id) = node.dom_node_id {
        if matches!(node_data[dom_id].get_node_type(), NodeType::Text(_)) {
            return None;
        }
        let node_hierarchy = ctx.styled_dom.node_hierarchy.as_container();
        for child_id in dom_id.az_children(&node_hierarchy) {
            if !tree.dom_to_layout.contains_key(&child_id)
                && matches!(node_data[child_id].get_node_type(), NodeType::Text(_))
            {
                return None;
            }
        }
    }
    let child_dom_id = tree.get(LayoutNodeId::new(child_index))?.dom_node_id?;
    if matches!(node_data[child_dom_id].get_node_type(), NodeType::Br) {
        return None;
    }
    if matches!(
        get_position_type(ctx.styled_dom, Some(child_dom_id)),
        LayoutPosition::Absolute | LayoutPosition::Fixed
    ) {
        return None;
    }
    let display = get_display_property(ctx.styled_dom, Some(child_dom_id));
    super::getters::is_inline_box_display(display.unwrap_or_default()).then_some(child_index)
}

// Keep old name as an alias for backward compatibility
/// # Errors
///
/// Returns a `LayoutError` if collecting inline content fails.
pub fn collect_inline_content<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    ifc_root_index: usize,
) -> Result<Vec<InlineContent>> {
    let mut out = Vec::new();
    let mut min_widths = Vec::new();
    collect_inline_content_for_sizing(ctx, tree, ifc_root_index, &mut out, &mut min_widths)?;
    Ok(out)
}

/// An atomic inline-level box's (inline-block, inline-table, image, ...)
/// OUTER inline-size contributions `(min, max)` to the inline formatting
/// context it sits in (css-sizing-3 5.1 / 5.2, CSS 2.2 10.3.9): its
/// min-content contribution under the min-content constraint, its
/// max-content one under the max-content constraint, both as margin boxes.
///
/// `intrinsic` are the box's stored CONTENT-box intrinsic sizes, which
/// already carry a definite `width` (as `min = max = width`), the
/// `max-width` clamp and the `min-width` floor
/// (`IntrinsicSizeCalculator::calculate_intrinsic_recursive`); `width:
/// min-content` / `max-content` pick one of the two. Before, the box went
/// into the IFC's measurement at its content max-content alone - no
/// padding, border or margin, no `max-width`, and its max-content under
/// the min-content constraint too: a cell of an inline-block never shrank
/// below the inline-block's longest line.
fn atomic_inline_width_contributions(
    css_width: &MultiValue<LayoutWidth>,
    intrinsic: &IntrinsicSizes,
    bp: &BoxProps,
) -> (f32, f32) {
    let min = if intrinsic.min_content_width.is_finite() {
        intrinsic.min_content_width.max(0.0)
    } else {
        0.0
    };
    let max = if intrinsic.max_content_width.is_finite() {
        intrinsic.max_content_width.max(min)
    } else {
        min
    };
    let (min, max) = match css_width {
        MultiValue::Exact(LayoutWidth::MinContent) => (min, min),
        MultiValue::Exact(LayoutWidth::MaxContent) => (max, max),
        _ => (min, max),
    };
    let outer = bp.margin.left
        + bp.margin.right
        + bp.border.left
        + bp.border.right
        + bp.padding.left
        + bp.padding.right;
    ((min + outer).max(0.0), (max + outer).max(0.0))
}

// +spec:height-calculation:1c899b - width and height properties specify the preferred size of the
// box
/// Calculates the used size of a single node based on its CSS properties and
/// the available space provided by its containing block.
///
/// // +spec:display-contents:71ccde - extrinsic sizing: size determined by context (containing
/// block), not contents
///
/// This implementation correctly handles writing modes and percentage-based sizes
/// according to the CSS specification:
/// 1. `width` and `height` CSS properties are resolved to pixel values. Percentages are calculated
///    based on the containing block's PHYSICAL dimensions (`width` for `width`, `height` for
///    `height`), regardless of writing mode.
/// 2. The resolved physical `width` is then mapped to the node's logical CROSS size.
/// 3. The resolved physical `height` is then mapped to the node's logical MAIN size.
/// 4. A final `LogicalSize` is constructed from these logical dimensions.
// +spec:overflow:3c4f25 - auto box sizes: four auto-determined size types resolved here
// +spec:width-calculation:fb0629 - width/margin used values depend on box type, auto replaced by
// suitable value
///    M12.7: out-of-line auto-width-block inline size — `(cb.width - margins - borders -
/// padding).max(0.0)`. Extracted from `calc_used_size`'s auto-width Block arm so the
///    `.max(0.0)` runs in a small fn (proven to lift correctly), with a FRESH pointer
///    deref (the huge `calc_used_size` body hoists/spills cb.width and the remill lift then
///    reads it back 0). Returns by f32 (D0/V0 — the standard scalar return), NOT an out-ptr:
///    the out-ptr version computed 800 correctly but the caller's reload was opt-forwarded
///    to the init 0.0 across the opaque call (the helper's `*out` lowers to a direct
///    linear-mem store not modeled as aliasing the caller's slot). The f32 return is the
///    call's SSA result, which opt cannot replace. (The earlier "f32-return mis-lift" worry
///    was the 2×f32 *struct* HFA — a single scalar f32 return is fine.)
#[inline(never)]
#[allow(clippy::trivially_copy_pass_by_ref)]
// <=8B Copy param kept by-ref intentionally (hot pixel/coord path or to avoid churning call sites
// for a perf-neutral change)
/// The AVAILABLE term of a shrink-to-fit width, per constraint kind.
///
/// shrink-to-fit = `min(max(preferred_minimum, available), preferred)`, so a
/// min-content pass wants `available = 0` (clamps to the preferred minimum)
/// and a max-content pass wants it unbounded (clamps to the preferred width).
/// `f32::MAX` is safe as "unbounded" here — every caller immediately clamps
/// with `.min(preferred)`, so it can never escape into a used size.
///
/// Small and `#[inline(never)]`: M12.7 — the wasm lift mis-reads f32 loads
/// inside the ~6 KB sizing function these are called from.
fn shrink_to_fit_available_width(cb_w: Text3AvailableSpace, bp: &BoxProps) -> f32 {
    match cb_w {
        Text3AvailableSpace::Definite(w) => (w
            - bp.margin.left
            - bp.margin.right
            - bp.border.left
            - bp.border.right
            - bp.padding.left
            - bp.padding.right)
            .max(0.0),
        Text3AvailableSpace::MinContent => 0.0,
        Text3AvailableSpace::MaxContent => f32::MAX,
    }
}

// `cb` stays by REFERENCE deliberately: see the sibling
// `auto_block_inline_size_definite_or_max_content` - the M12.7 remill lift
// mis-reads f32 loads passed by value out of `calculate_used_size_for_node`.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn auto_block_inline_size(cb: &LogicalSize, bp: &BoxProps) -> f32 {
    let aw = cb.width
        - bp.margin.left
        - bp.margin.right
        - bp.border.left
        - bp.border.right
        - bp.padding.left
        - bp.padding.right;
    aw.max(0.0)
}

/// The used inline size of an `auto` block-level box, per constraint kind.
///
/// CSS Sizing 3 §5.1: stretch-fit is defined against a **definite** available
/// size. Under a measurement constraint there is none, and the box resolves
/// to its CONTRIBUTION of that constraint's kind — min-content under a
/// min-content pass, max-content under a max-content pass. The pre-typed
/// version of this helper only knew "not finite" and always answered
/// max-content, which was subtly wrong for min-content passes; the typed axis
/// makes the distinction expressible at all.
///
/// (History: before any of this, `auto` stretch-fit against the flattened
/// `f32::INFINITY` sentinel persisted an INFINITE used width — which became an
/// infinite clip rect, a `u32::MAX`-wide compositor layer, and a ~900 GB
/// pixmap request.)
///
/// Kept as a separate small `#[inline(never)]` fn taking `&` args and
/// returning `f32` for the same reason [`auto_block_inline_size`] is: the
/// M12.7 remill lift mis-reads f32 loads inside the ~6 KB
/// `calculate_used_size_for_node`.
#[inline(never)]
fn auto_inline_size_for(
    cb_w: Text3AvailableSpace,
    bp: &BoxProps,
    min_content_width: f32,
    max_content_width: f32,
) -> f32 {
    match cb_w {
        Text3AvailableSpace::Definite(w) => auto_block_inline_size(&LogicalSize::new(w, 0.0), bp),
        // `.max(0.0)` also normalises a NaN intrinsic to 0 — an unmeasured box
        // is zero-sized, never a size that poisons everything downstream.
        Text3AvailableSpace::MinContent => min_content_width.max(0.0),
        Text3AvailableSpace::MaxContent => max_content_width.max(0.0),
    }
}

/// Whether `height` is a percentage that computes to `auto` because the
/// containing block's height is not definite - it depends on the content
/// (CSS 2.2 10.5). THE one test for it: the used size
/// (`calculate_used_size_for_node`), the content-based height after layout
/// and the height a box's children resolve against (`cache`), the block
/// container's children (`fc::layout_bfc`) and the atomic-inline measurement
/// (`fc::measure_atomic_inline`) all ask it, so a box never is `auto` to one
/// of them and a definite length to another.
pub(crate) fn percentage_height_computes_to_auto(
    height: Option<&LayoutHeight>,
    containing_block_height_is_definite: bool,
) -> bool {
    !containing_block_height_is_definite
        && matches!(
            height,
            Some(LayoutHeight::Px(px)) if px.metric == azul_css::props::basic::SizeMetric::Percent
        )
}

/// The `aspect-ratio` that decides the height of `node`, whose `height` is auto: its width is given,
/// so its used height is the width over the ratio before its content is laid out
/// (`calculate_used_size_for_node`).
fn ratio_that_sizes_an_auto_height(
    styled_dom: &StyledDom,
    node: NodeId,
    node_state: &StyledNodeState,
) -> Option<f32> {
    let width = get_css_width(styled_dom, node, node_state);
    if width.is_auto() || matches!(width, MultiValue::Exact(LayoutWidth::Auto)) {
        return None;
    }
    preferred_ratio(styled_dom, node, node_state)
}

/// The `aspect-ratio` of `node`, width over height, where one is set.
#[allow(clippy::cast_precision_loss)] // small integer aspect-ratio components (e.g. 2000/1000)
fn preferred_ratio(
    styled_dom: &StyledDom,
    node: NodeId,
    node_state: &StyledNodeState,
) -> Option<f32> {
    match crate::solver3::getters::get_aspect_ratio_property(styled_dom, node, node_state) {
        MultiValue::Exact(azul_css::props::style::effects::StyleAspectRatio::Ratio(ratio))
            if ratio.width > 0 && ratio.height > 0 =>
        {
            Some(ratio.width as f32 / ratio.height as f32)
        }
        _ => None,
    }
}

/// Whether a box's `height` (`None` = auto) gives its children NO height to
/// resolve their percentages against - `auto`, or a percentage that computes
/// to auto ([`percentage_height_computes_to_auto`]) - so its used height
/// before layout is only a placeholder. A table box keeps its used height
/// for its children: the table algorithm decides the heights of a table, its
/// rows and its cells (CSS 2.2 17.5.3), and a cell's percentage child
/// resolves against the cell. So does a box whose auto height follows from its
/// width by `aspect-ratio`: it is known before the content, a definite height
/// as in Chrome (the picture that fills a 16 / 9 stage with `height: 100%`
/// was laid out as if it had none: 150 px, the height of a replaced element
/// without a size). Asked by `cache::prepare_layout_context` and
/// `fc::layout_bfc`, the two places that hand a box's height to its children.
pub(crate) fn height_is_auto_for_children(
    styled_dom: &StyledDom,
    node: Option<NodeId>,
    formatting_context: FormattingContext,
    height: Option<&LayoutHeight>,
    containing_block_height_is_definite: bool,
) -> bool {
    let table_box = matches!(
        formatting_context,
        FormattingContext::Table
            | FormattingContext::TableRowGroup
            | FormattingContext::TableRow
            | FormattingContext::TableCell
            | FormattingContext::TableColumnGroup
            | FormattingContext::TableCaption
    );
    let is_auto = height.is_none()
        || (!table_box
            && percentage_height_computes_to_auto(height, containing_block_height_is_definite));
    let sized_by_its_ratio = || {
        node.is_some_and(|id| {
            let state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
            ratio_that_sizes_an_auto_height(styled_dom, id, state).is_some()
        })
    };
    is_auto && (table_box || !sized_by_its_ratio())
}

/// The constraints an inline formatting context's content is measured in
/// for its intrinsic sizes: its root's `white-space` and `text-indent`. The
/// intrinsic pass and a relayout after an edit measure it in these.
pub(crate) fn ifc_measure_constraints(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    node_index: usize,
    viewport_size: LogicalSize,
) -> UnifiedConstraints {
    let mut constraints = UnifiedConstraints::default();
    // An anonymous block has no DOM node: it inherits white-space and
    // text-indent from its enclosing box, as `fc::layout_ifc` lays it
    // out. Reading only the root's own node measured it as
    // white-space: normal with no indent.
    let ifc_root_is_anonymous = tree
        .get(LayoutNodeId::new(node_index))
        .is_some_and(|n| n.dom_node_id.is_none());
    if let Some(dom_id) = crate::solver3::fc::ifc_root_style_dom_id(tree, node_index) {
        use azul_css::props::style::text::StyleWhiteSpace;

        use crate::solver3::getters::{get_white_space_property, MultiValue};
        let node_state =
            &styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
        let ws = match get_white_space_property(styled_dom, dom_id, node_state) {
            MultiValue::Exact(v) => v,
            _ => StyleWhiteSpace::Normal,
        };
        // `text-wrap: nowrap` takes the wrapping out of the `white-space` (a box that does not
        // wrap is as wide as its text in the intrinsic sizes as well).
        let cache = &styled_dom.css_property_cache.ptr;
        let text_wrap = if cache.compact_cache.as_ref().is_none_or(|cc| {
            cc.dom_declared(azul_css::compact_cache::DOM_HAS_TEXT_WRAP)
        }) {
            cache
                .get_text_wrap(&styled_dom.node_data.as_container()[dom_id], &dom_id, node_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default()
        } else {
            azul_css::props::basic::font_variation::StyleTextWrap::default()
        };
        let ws = crate::solver3::fc::white_space_under_text_wrap(ws, text_wrap);
        constraints.white_space_mode = match ws {
            StyleWhiteSpace::Normal => crate::text3::cache::WhiteSpaceMode::Normal,
            StyleWhiteSpace::Nowrap => crate::text3::cache::WhiteSpaceMode::Nowrap,
            StyleWhiteSpace::Pre => crate::text3::cache::WhiteSpaceMode::Pre,
            StyleWhiteSpace::PreWrap => crate::text3::cache::WhiteSpaceMode::PreWrap,
            StyleWhiteSpace::PreLine => crate::text3::cache::WhiteSpaceMode::PreLine,
            StyleWhiteSpace::BreakSpaces => crate::text3::cache::WhiteSpaceMode::BreakSpaces,
        };
        // `text-indent` narrows its line box, so it counts in the intrinsic
        // widths too (a percentage as 0, CSS Text 3 8.1) - or a box sized
        // from them wraps its first line's last word.
        let (indent, each_line, hanging) = crate::solver3::getters::resolve_text_indent(
            styled_dom,
            dom_id,
            node_state,
            0.0,
            viewport_size,
            true,
        );
        // An anonymous block indents only when it holds the container's
        // first formatted line - the gate `fc::layout_ifc` uses, or the
        // box is sized for an indent its layout never applies.
        constraints.text_indent = if ifc_root_is_anonymous
            && !each_line
            && !crate::solver3::fc::anonymous_block_holds_the_first_line(
                tree,
                styled_dom,
                node_index,
            ) {
            0.0
        } else {
            indent
        };
        constraints.text_indent_each_line = each_line;
        constraints.text_indent_hanging = hanging;
    }
    constraints
}

/// The intrinsic sizes of an inline formatting context's `inline_content`,
/// measured in `constraints` ([`ifc_measure_constraints`]): its min-content
/// and max-content widths and the height of its one max-content line. The
/// atomic inlines listed in `shape_min_widths` (content index, width) count
/// with that width toward the min-content width.
///
/// The intrinsic pass measures every IFC here, and a relayout after an edit
/// measures the edited content here to size a shrink-to-fit box
/// ([`shrink_to_fit_containing_block`]).
#[allow(clippy::too_many_arguments)] // the shaping inputs `measure_intrinsic_widths` takes
pub(crate) fn measure_ifc_intrinsic_sizes<T: ParsedFontTrait>(
    text_cache: &mut LayoutCache,
    inline_content: &[InlineContent],
    shape_min_widths: &[(usize, f32)],
    constraints: &UnifiedConstraints,
    font_chain_cache: &std::collections::HashMap<
        crate::text3::cache::FontChainKey,
        rust_fontconfig::FontFallbackChain,
    >,
    fc_cache: &FcFontCache,
    loaded_fonts: &crate::text3::cache::LoadedFonts<T>,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
) -> IntrinsicSizes {
    measure_ifc_intrinsic_sizes_keeping(
        text_cache,
        inline_content,
        shape_min_widths,
        constraints,
        font_chain_cache,
        fc_cache,
        loaded_fonts,
        debug_messages,
    )
    .0
}

/// The logical and the shaped items of a paragraph, as
/// `TextShapingCache::shape_content` hands them out.
pub(crate) type ShapedParagraph = (
    Arc<Vec<crate::text3::cache::LogicalItem>>,
    Arc<Vec<crate::text3::cache::ShapedItem>>,
);

/// [`measure_ifc_intrinsic_sizes`], and what it shaped `inline_content`
/// into (none when the shaping failed): the measure is the shaping
/// (`shape_content`) and a scan of the shaped items
/// (`intrinsic_widths_of_shaped`), which is all
/// `TextShapingCache::measure_intrinsic_widths` is.
#[allow(clippy::too_many_arguments)]
pub(crate) fn measure_ifc_intrinsic_sizes_keeping<T: ParsedFontTrait>(
    text_cache: &mut LayoutCache,
    inline_content: &[InlineContent],
    shape_min_widths: &[(usize, f32)],
    constraints: &UnifiedConstraints,
    font_chain_cache: &std::collections::HashMap<
        crate::text3::cache::FontChainKey,
        rust_fontconfig::FontFallbackChain,
    >,
    fc_cache: &FcFontCache,
    loaded_fonts: &crate::text3::cache::LoadedFonts<T>,
    debug_messages: &mut Option<Vec<LayoutDebugMessage>>,
) -> (IntrinsicSizes, Option<ShapedParagraph>) {
    let _p_measure = crate::probe::Probe::span("intrinsic_measure_widths");
    let Ok(shaped) = text_cache.shape_content(
        inline_content,
        &[],
        constraints,
        font_chain_cache,
        fc_cache,
        loaded_fonts,
        debug_messages,
    ) else {
        return (
            IntrinsicSizes {
                min_content_width: FALLBACK_MIN_CONTENT_WIDTH,
                max_content_width: FALLBACK_MAX_CONTENT_WIDTH,
                preferred_width: None,
                min_content_height: FALLBACK_MIN_CONTENT_HEIGHT,
                max_content_height: FALLBACK_MAX_CONTENT_HEIGHT,
                preferred_height: None,
                preferred_aspect_ratio: None,
            },
            None,
        );
    };
    let intrinsic_text =
        LayoutCache::intrinsic_widths_of_shaped(shaped.1.clone(), constraints, loaded_fonts);

    let mut min_width = intrinsic_text.min_content_width;
    let max_width = intrinsic_text.max_content_width;

    // The min-content constraint asks every atomic inline for its
    // min-content contribution (css-sizing-3 5.1): measure the same
    // content again with those widths. The max-content scan above saw
    // each inline-block at its max-content, so a cell holding one never
    // came out narrower than the inline-block's longest line. Text
    // items are shared and their shaping is cached: the second scan
    // costs the scan.
    if !shape_min_widths.is_empty() {
        let mut min_content = inline_content.to_vec();
        for &(index, width) in shape_min_widths {
            if let Some(InlineContent::Shape(shape)) = min_content.get_mut(index) {
                if let ShapeDefinition::Rectangle { size, .. } = &mut shape.shape_def {
                    size.width = width;
                }
            }
        }
        if let Ok(min_text) = text_cache.measure_intrinsic_widths(
            &min_content,
            &[],
            constraints,
            font_chain_cache,
            fc_cache,
            loaded_fonts,
            debug_messages,
        ) {
            min_width = min_text.min_content_width.min(max_width);
        }
    }

    // +spec:display-property:c587fd - min-content block size equals max-content block size for
    // block containers, tables, inline boxes +spec:intrinsic-sizing:02eedc -
    // min-content block size equals max-content block size for block containers
    // For a single-line max-content layout the height is one line box;
    // `measure_intrinsic_widths` returns exactly that.
    let max_content_height = intrinsic_text.max_content_height;

    // NOTE(writing-modes): min_content_width / max_content_width are named for
    // the physical axis. In vertical writing modes the "inline" axis is vertical,
    // so these are swapped by calculate_block_intrinsic_sizes when computing
    // the parent's intrinsic sizes. The physical naming is intentional here.
    (
        IntrinsicSizes {
            min_content_width: min_width,
            max_content_width: max_width,
            preferred_width: None,
            min_content_height: max_content_height,
            max_content_height,
            preferred_height: None,
            preferred_aspect_ratio: None,
        },
        Some(shaped),
    )
}

/// How many shaped paragraphs the layout took from the intrinsic measure of
/// the same pass ([`MeasuredParagraphs::take`]) on this thread, and how many
/// the measure kept for it: what the tests count (`audit_tests::a3_solver`).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static MEASURED_PARAGRAPHS_KEPT: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    pub(crate) static MEASURED_PARAGRAPHS_TAKEN: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// Why [`MeasuredParagraphs::take`] refused what was kept for a root, counted by the
    /// first input that differed: the base direction, `unicode-bidi`, the registered
    /// faces, the content. What a failing count test prints.
    pub(crate) static MEASURED_PARAGRAPHS_REFUSED: core::cell::Cell<[usize; 4]> =
        const { core::cell::Cell::new([0; 4]) };
}

/// The most shaped items [`MeasuredParagraphs`] holds at a time. A kept
/// paragraph is one more reference to items the layout builds anyway, but it
/// is held from the intrinsic pass to the paragraph's layout - on a first
/// pass every paragraph of the document at once. Past this bound a measure
/// keeps nothing and the layout shapes again (cache hits), as before.
pub(crate) const MEASURED_ITEMS_KEPT_AT_MOST: usize = 65_536;

/// One paragraph the intrinsic pass shaped: its content, what of the
/// constraints the shaping read, and the result.
struct MeasuredParagraph {
    /// The inline content that was shaped.
    content: Vec<InlineContent>,
    /// The base direction and `unicode_bidi` of the measure: all
    /// `shape_content` reads of its constraints (`paragraph_bidi`). The
    /// direction is the one `paragraph_bidi` reads ([`base_direction_of`]):
    /// the intrinsic measure leaves `UnifiedConstraints::direction` unset
    /// (`ifc_measure_constraints`), the layout sets the box's `ltr`, and both
    /// shape left to right. Compared as declared, `None` against
    /// `Some(Ltr)`, no layout ever took what its measure had shaped.
    direction: crate::text3::cache::BidiDirection,
    unicode_bidi: crate::text3::cache::UnicodeBidi,
    /// The font manager's `RegisteredFonts::generation()` at the shaping: a
    /// face registered since changes what a family resolves to.
    fonts_generation: u64,
    shaped: ShapedParagraph,
}

/// The base direction `shape_content` shapes a paragraph in under
/// `constraints`, as `text3::cache::paragraph_bidi` reads it: the declared
/// one, left to right when none is set.
fn base_direction_of(constraints: &UnifiedConstraints) -> crate::text3::cache::BidiDirection {
    constraints
        .direction
        .unwrap_or(crate::text3::cache::BidiDirection::Ltr)
}

/// The intrinsic pass's slot of the pass (`PassMemo::measured`): the
/// paragraphs it shaped, by the layout node of their inline formatting
/// context, for the layout of the same paragraphs later in the pass.
///
/// The intrinsic measure of an inline formatting context and its layout
/// each shaped its content (`TextShapingCache::shape_content`): the second
/// time a hit in every cache, which still hashes the content, looks its
/// stages up, expands every cached cluster into a new vector and stamps it.
/// The layout of a root takes what the measure of that root made when it
/// would be handed the same: the same content (compared, not hashed), the
/// same paragraph direction, the same registered faces - within one pass,
/// so the same loaded fonts and font chains (`LayoutContext::loaded_fonts`).
#[derive(Default)]
pub struct MeasuredParagraphs {
    by_root: std::collections::HashMap<usize, MeasuredParagraph>,
    items_kept: usize,
}

impl core::fmt::Debug for MeasuredParagraphs {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MeasuredParagraphs")
            .field("paragraphs", &self.by_root.len())
            .field("items_kept", &self.items_kept)
            .finish()
    }
}

impl MeasuredParagraphs {
    /// Keeps what the measure of the inline formatting context `root` shaped
    /// `content` into under `constraints`, while there is room
    /// ([`MEASURED_ITEMS_KEPT_AT_MOST`]). `fonts_generation` is the generation of the
    /// registered fonts it was shaped under.
    fn keep(
        &mut self,
        root: usize,
        content: Vec<InlineContent>,
        constraints: &UnifiedConstraints,
        shaped: ShapedParagraph,
        fonts_generation: u64,
    ) {
        self.forget(root);
        let items = shaped.1.len();
        if self.items_kept + items > MEASURED_ITEMS_KEPT_AT_MOST {
            return;
        }
        self.items_kept += items;
        #[cfg(test)]
        MEASURED_PARAGRAPHS_KEPT.with(|n| n.set(n.get() + 1));
        self.by_root.insert(
            root,
            MeasuredParagraph {
                content,
                direction: base_direction_of(constraints),
                unicode_bidi: constraints.unicode_bidi,
                fonts_generation,
                shaped,
            },
        );
    }

    /// Drops what is kept for `root`.
    fn forget(&mut self, root: usize) -> Option<MeasuredParagraph> {
        let kept = self.by_root.remove(&root)?;
        self.items_kept = self.items_kept.saturating_sub(kept.shaped.1.len());
        Some(kept)
    }

    /// The measure of `child` served for `root` too (the box around one
    /// inline box, `reuse_last_ifc_measure`): what is kept for the child is
    /// the root's, whose layout is the one that shapes this content.
    fn hand_up(&mut self, child: usize, root: usize) {
        if let Some(kept) = self.by_root.remove(&child) {
            if let Some(replaced) = self.by_root.insert(root, kept) {
                self.items_kept = self.items_kept.saturating_sub(replaced.shaped.1.len());
            }
        }
    }

    /// What the measure of `root` shaped, if `shape_content` would hand the
    /// layout the same for `content` under `constraints` and the registered fonts of
    /// generation `fonts_generation`. Whatever is kept for the root is dropped: its layout is
    /// the one use.
    pub(crate) fn take(
        &mut self,
        root: usize,
        content: &[InlineContent],
        constraints: &UnifiedConstraints,
        fonts_generation: u64,
    ) -> Option<ShapedParagraph> {
        let kept = self.forget(root)?;
        let differs = [
            kept.direction != base_direction_of(constraints),
            kept.unicode_bidi != constraints.unicode_bidi,
            kept.fonts_generation != fonts_generation,
        ];
        // The content last: the one comparison that walks the paragraph.
        let refused_by = differs
            .iter()
            .position(|d| *d)
            .or_else(|| (kept.content.as_slice() != content).then_some(3));
        if let Some(_cause) = refused_by {
            #[cfg(test)]
            MEASURED_PARAGRAPHS_REFUSED.with(|n| {
                let mut by_cause = n.get();
                by_cause[_cause] += 1;
                n.set(by_cause);
            });
            return None;
        }
        #[cfg(test)]
        MEASURED_PARAGRAPHS_TAKEN.with(|n| n.set(n.get() + 1));
        Some(kept.shaped)
    }
}

/// The containing block a fresh layout sizes the box at `node_index` from
/// its content in, when its formatting context does (shrink-to-fit): an
/// atomic inline (an inline-block) in the one its inline formatting context
/// measured its atomic inlines against
/// (`CachedInlineContent::atomics_measured_against`), an absolutely or a
/// fixed positioned box (an SVG text among them) in its own
/// (`find_absolute_containing_block_rect`, the viewport). Its border-box
/// size is then [`calculate_used_size_for_node`] of its intrinsic sizes.
///
/// `None` for every other box: its width is its formatting context's (a
/// block's is its containing block's, a flex item's the flex layout's).
pub(crate) fn shrink_to_fit_containing_block(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    node_index: usize,
    calculated_positions: &super::PositionVec,
    viewport: azul_core::geom::LogicalRect,
) -> Option<super::geometry::ContainingBlock> {
    use super::geometry::ContainingBlock;

    let node = tree.get(LayoutNodeId::new(node_index))?;
    let dom_id = node.dom_node_id?;
    match get_position_type(styled_dom, Some(dom_id)) {
        LayoutPosition::Fixed => return Some(ContainingBlock::definite(viewport.size)),
        LayoutPosition::Absolute => {
            let rect = super::positioning::find_absolute_containing_block_rect(
                tree,
                node_index,
                styled_dom,
                calculated_positions,
                viewport,
            )
            .ok()?;
            return Some(ContainingBlock::definite(rect.size));
        }
        _ => {}
    }
    if !matches!(node.formatting_context, FormattingContext::InlineBlock) {
        return None;
    }
    let mut ancestor = node.parent;
    while let Some(index) = ancestor {
        if let Some(collected) = tree
            .warm(LayoutNodeId::new(index))
            .and_then(|warm| warm.inline_content_cache.as_deref())
        {
            let (size, width_type) = collected.atomics_measured_against?;
            return Some(ContainingBlock::from_flattened_with_width_type(
                size, width_type,
            ));
        }
        ancestor = tree.get(LayoutNodeId::new(index))?.parent;
    }
    None
}

#[allow(clippy::match_same_arms)]
// enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that can't
// merge)
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
/// # Errors
///
/// Returns a `LayoutError` if computing the used size fails.
pub fn calculate_used_size_for_node(
    styled_dom: &StyledDom,
    dom_id: Option<NodeId>,
    // M12.7: by-reference (GP-register pointer). A by-value LogicalSize is an HFA
    // (2×f32) the remill lift stages as an 8-byte double into a V register, and that
    // f64/d-register copyload mis-tracks to 0 in the wasm lift (single-f32 reads work,
    // the 64-bit one doesn't) — so cb + viewport arrived 0 and every width came out 0.
    // A pointer arg lifts cleanly. The typed `ContainingBlock` keeps that shape.
    //
    // TYPED on purpose: each axis says whether it is a LENGTH or a measurement
    // CONSTRAINT, so no arm below can do arithmetic on an `f32::INFINITY`
    // sentinel — the erasure that produced an infinite used size three
    // different ways (auto stretch-fit, `width: 100%`, percent min-width).
    cb: &super::geometry::ContainingBlock,
    intrinsic: IntrinsicSizes,
    box_props: &BoxProps,
    viewport_size: &LogicalSize,
) -> Result<LogicalSize> {
    // The two axes, consumed all over the body. `Copy` enums — reading them
    // out once keeps every use a plain register value (M12.7).
    let cb_w = cb.width;
    let cb_h = cb.height;
    // For helpers that treat a non-finite base as "cannot resolve" (the min/max
    // constraint resolvers): an indefinite axis travels as NaN, which their
    // `is_finite` guard maps to None. NEVER used in arithmetic here.
    let cbw_unresolvable_nan = cb_w.definite().unwrap_or(f32::NAN);
    let cbh_unresolvable_nan = cb_h.definite().unwrap_or(f32::NAN);

    let Some(id) = dom_id else {
        // Anonymous boxes:
        // CSS 2.2 § 9.2.1.1: Anonymous boxes inherit from their enclosing box.
        // The inline dimension fills the containing block's inline size,
        // and the block dimension is auto (content-based).
        // In horizontal-tb: inline=width, block=height.
        // In vertical modes: inline=height, block=width.
        //
        // Since anonymous boxes don't have a DOM node, we default to horizontal-tb.
        // The parent's writing mode is already reflected in containing_block_size.
        return Ok(LogicalSize::new(
            // An anonymous box fills a definite containing block; under a
            // measurement constraint it is exactly its contribution of that
            // kind — never infinitely wide.
            match cb_w {
                Text3AvailableSpace::Definite(w) => w,
                Text3AvailableSpace::MinContent => intrinsic.min_content_width.max(0.0),
                Text3AvailableSpace::MaxContent => intrinsic.max_content_width.max(0.0),
            },
            if intrinsic.max_content_height > 0.0 {
                intrinsic.max_content_height
            } else {
                // Auto height - will be resolved from content
                0.0
            },
        ));
    };

    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    let css_width = get_css_width(styled_dom, id, node_state);
    let css_height = get_css_height(styled_dom, id, node_state);
    let writing_mode = get_writing_mode(styled_dom, id, node_state);
    let display = get_display_property(styled_dom, Some(id));
    let position = get_position_type(styled_dom, dom_id);
    // CSS 2.1 9.7 ("Relationships between 'display', 'position', and
    // 'float'"): for an absolutely positioned box "display is set according
    // to the table below" - an inline box becomes a block. Its `width` and
    // `height` apply (10.3.7, 10.6.4); read as the inline box it was
    // specified as, an absolutely positioned `<span>` lost both to "the
    // width property does not apply to inline non-replaced elements" below
    // and came out 0px tall whatever its `height` said.
    let display = match display {
        MultiValue::Exact(d)
            if matches!(position, LayoutPosition::Absolute | LayoutPosition::Fixed) =>
        {
            MultiValue::Exact(super::getters::blockify_display(d))
        }
        other => other,
    };
    // A footnote of paged media is out of the flow like an absolute box,
    // but it is laid out as a block of the footnote area (CSS Generated
    // Content for Paged Media, "Footnotes"): as wide as its containing
    // block leaves it (10.3.3), not shrunk to fit, and not by its insets.
    let position = if super::getters::is_footnote(styled_dom, id) {
        LayoutPosition::Static
    } else {
        position
    };

    // Construct the full WritingModeContext from resolved styles.
    // This determines how logical dimensions (inline/block) map to physical (width/height).
    let wm_ctx = WritingModeContext::new(
        writing_mode.unwrap_or_default(),
        get_direction_property(styled_dom, id, node_state).unwrap_or_default(),
        get_text_orientation_property(styled_dom, id, node_state).unwrap_or_default(),
    );
    let is_vertical = !wm_ctx.is_horizontal();

    // +spec:display-property:06e0b1 - form controls (non-image) treated as non-replaced
    // Determine if this element is a replaced element (images, virtual views, web views)
    let node_data = &styled_dom.node_data.as_container()[id];
    let is_replaced = node_data.is_sized_replaced_node();

    // +spec:width-calculation:79cdf8 - inline non-replaced: width property does not apply
    // +spec:width-calculation:972e86 - §10.3.1: width property does not apply to inline
    // non-replaced elements For inline non-replaced elements, override any explicit width to
    // Auto.
    let css_width = if super::getters::is_inline_box_display(display.unwrap_or_default())
        && !is_replaced
    {
        MultiValue::Exact(LayoutWidth::Auto)
    } else {
        css_width
    };

    // +spec:box-model:1197a5 - height does not apply to non-replaced inline elements
    // +spec:display-property:9cb33d - height does not apply to inline boxes
    // +spec:height-calculation:c03717 - height does not apply to inline non-replaced elements
    // CSS 2.2 §10.6.1 / CSS Inline 3 §6.4: height property does not apply to
    // inline, non-replaced elements. Override any explicit height to Auto.
    let css_height = if super::getters::is_inline_box_display(display.unwrap_or_default())
        && !is_replaced
    {
        MultiValue::Exact(LayoutHeight::Auto)
    } else {
        css_height
    };

    // CSS 2.2 10.5: a percentage height against a containing block whose
    // height is not definite COMPUTES to `auto` - in every arm below, not
    // only as a value: a block-level box then starts from the 0 placeholder
    // an `auto` block gets, and `apply_content_based_height` (cache.rs) makes
    // it exactly as tall as its content. Resolved to the sizing estimate
    // (`intrinsic.max_content_height`) instead, the estimate became the floor
    // of that content height - too tall where it counted a clipped
    // preheader's text - and, for an inline-block, the height its own
    // percentage children resolved against (AzMail's paper, MAILREF8).
    let css_height =
        if percentage_height_computes_to_auto(css_height.as_exact(), cb_h.definite().is_some()) {
            MultiValue::Exact(LayoutHeight::Auto)
        } else {
            css_height
        };

    // Remember if width/height were auto before consuming them
    let width_is_auto =
        css_width.is_auto() || matches!(&css_width, MultiValue::Exact(LayoutWidth::Auto));
    let height_is_auto =
        css_height.is_auto() || matches!(&css_height, MultiValue::Exact(LayoutHeight::Auto));

    // +spec:intrinsic-sizing:9e1c9d - non-quantitative values (auto, min-content, max-content) are
    // not influenced by box-sizing
    // `fit-content` is one of them: its size is a CONTENT size (the
    // min/max-content clamp below), the padding and border go outside it
    // whatever `box-sizing` says.
    let width_is_quantitative = matches!(
        &css_width,
        MultiValue::Exact(LayoutWidth::Px(_) | LayoutWidth::Calc(_))
    );
    let height_is_quantitative = matches!(
        &css_height,
        MultiValue::Exact(LayoutHeight::Px(_) | LayoutHeight::Calc(_))
    );

    // +spec:width-calculation:50d67a - automatic sizing concepts (width/height auto resolution)
    // +spec:width-calculation:564315 - §10.3 width calculation dispatch for all box types
    // Step 1: Resolve the CSS `width` property into a concrete pixel value.
    // CSS `width` always refers to the physical horizontal dimension, regardless of writing mode.
    // Percentage values resolve against the containing block's physical width.
    // In horizontal-tb: width = inline size. In vertical modes: width = block size.
    // The physical-to-logical mapping happens in Step 5 below.
    // Percentage values for `width` are resolved against the containing block's width.
    // +spec:width-calculation:febf0c - width/height "behaves as auto" when computed auto or
    // percentage resolves against indefinite
    let resolved_width = match css_width.unwrap_or_default() {
        LayoutWidth::Auto => {
            // +spec:width-calculation:ed6a34 - auto width on replaced element uses intrinsic width
            // CSS 2.2 §10.3.2: If 'width' has a computed value of 'auto', and the element
            // has an intrinsic width, then that intrinsic width is the used value of 'width'.
            // +spec:replaced-elements:992ea5 - block-level replaced elements use inline replaced
            // width rules §10.3.4: "The used value of 'width' is determined as for
            // inline replaced elements." +spec:replaced-elements:36de3e -
            // §10.3.2/§10.3.4: auto width for inline/block replaced elements uses intrinsic width
            // +spec:replaced-elements:b9a780 - §10.3.2: inline replaced auto width = intrinsic
            // width (conditions resolved during intrinsic size calc)
            if is_replaced {
                // +spec:width-calculation:b41dbe - floating/inline replaced: auto width = intrinsic
                // width +spec:width-calculation:c62d35 - §10.3.2: auto width for
                // replaced elements uses intrinsic width +spec:width-calculation:
                // d87ca4 - abs-replaced: auto width+height uses intrinsic width For
                // replaced elements (inline or block-level), auto width = intrinsic width.
                // The intrinsic sizes were already computed with the 300px fallback per §10.3.2.
                intrinsic.max_content_width
            }
            // +spec:intrinsic-sizing:560697 - shrink-to-fit = clamp(min-content, stretch-fit,
            // max-content)
            else if get_float(styled_dom, id, node_state).unwrap_or(LayoutFloat::None)
                != LayoutFloat::None
            {
                // +spec:width-calculation:8d7047 - shrink-to-fit width per CSS2.1§10.3.5
                // +spec:width-calculation:0bb038 - shrink-to-fit for floating non-replaced elements
                // (§10.3.5) shrink-to-fit = min(max(preferred minimum width,
                // available width), preferred width) +spec:table-layout:93b13c -
                // shrink-to-fit for floats, inline-blocks, table-cells; orthogonal
                // flows would require child block size as input (not yet implemented)
                // +spec:width-calculation:a6fd29 - shrink-to-fit width for floats:
                // min(max(preferred minimum, available), preferred) CSS 2.2 §10.3.
                // 5: For floats, auto width = shrink-to-fit
                let available_width = shrink_to_fit_available_width(cb_w, box_props);
                let preferred_minimum = intrinsic.min_content_width;
                let preferred = intrinsic.max_content_width;
                preferred_minimum
                    .max(available_width)
                    .min(preferred)
                    .max(0.0)
            } else if matches!(position, LayoutPosition::Absolute | LayoutPosition::Fixed) {
                // +spec:intrinsic-sizing:12a531 - abspos auto size = fit-content (shrink-to-fit)
                // +spec:width-calculation:0bb038 - shrink-to-fit width for abs-pos non-replaced
                // elements §10.3.7: abs-pos elements with auto width use
                // shrink-to-fit +spec:intrinsic-sizing:087b57 - abspos automatic
                // size is fit-content (shrink-to-fit) +spec:width-calculation:
                // 1661b4 - abs-pos non-replaced auto width uses shrink-to-fit (§10.3.7)
                // shrink-to-fit = min(max(preferred_minimum, available), preferred)
                let available_width = shrink_to_fit_available_width(cb_w, box_props);
                let preferred_minimum = intrinsic.min_content_width;
                let preferred = intrinsic.max_content_width;
                preferred_minimum
                    .max(available_width)
                    .min(preferred)
                    .max(0.0)
            } else {
                // +spec:width-calculation:472065 - orthogonal flow auto inline size: if this block
                // container establishes an orthogonal flow (child writing mode axis differs from
                // parent), its auto inline size should use the parent's block-axis size as
                // available space, falling back to the initial containing block
                // size. Currently not implemented; auto width always resolves
                // against the containing block's width. 'auto' width resolution
                // depends on the display type.
                match display.unwrap_or_default() {
                    LayoutDisplay::Block
                    | LayoutDisplay::FlowRoot
                    | LayoutDisplay::ListItem
                    | LayoutDisplay::Flex
                    | LayoutDisplay::Grid => {
                        // +spec:box-model:503ea3 - margin + border + padding + width = containing
                        // block width +spec:box-model:5ed651 - stretch fit:
                        // size minus margins (auto=0), border, padding, floored at 0
                        // +spec:box-model:33b951 - stretch-fit inline size: available space minus
                        // margins/border/padding, floored at zero
                        // +spec:box-model:30b4d0 - stretch fit: available size minus margins (auto
                        // as zero), border, padding, floored at zero
                        // +spec:width-calculation:e2c8f6 - auto width for non-replaced blocks in
                        // normal flow per CSS2.1§10.3.3 For block-level
                        // non-replaced elements, 'auto' width fills the
                        // containing block (minus margins, borders, padding).
                        // CSS 2.2 §10.3.3: width = containing_block_width - margin_left -
                        // margin_right - border_left - border_right - padding_left - padding_right
                        // +spec:width-calculation:aef2da - auto width: other auto values become 0,
                        // width follows from constraint equality
                        // M12.7: compute in a small #[inline(never)] helper with by-ref/out-ptr
                        // args. calc_used_size is a ~6KB fn (38 maxnum, heavy SROA); the remill
                        // lift spills + diverges the available_width copyload feeding `.max`
                        // (a marker read sees 800, the maxnum's copyload reads 0 → width 0). A
                        // small fn has clean register allocation; out-ptr avoids the f32-return
                        // mis-lift. cb/bp are already &-refs (GP-pointer args lift cleanly).
                        // M12.7: compute the auto-width in a small f32-RETURNING helper.
                        // Inline-in-calc reads cb.width back 0 (huge-fn lift divergence); the
                        // out-ptr helper's readback was opt-forwarded to init 0. The f32
                        // return comes back in D0 as the call's SSA result (opt can't forward
                        // the init over it), and with D8-D15 preserved across calc's later
                        // calls the value survives to the return.
                        auto_inline_size_for(
                            cb_w,
                            box_props,
                            intrinsic.min_content_width,
                            intrinsic.max_content_width,
                        )
                    }
                    LayoutDisplay::InlineBlock
                    | LayoutDisplay::InlineBlockListItem
                    | LayoutDisplay::InlineGrid
                    | LayoutDisplay::InlineFlex => {
                        // +spec:width-calculation:c01de8 - inline-block auto width uses
                        // shrink-to-fit (§10.3.9) shrink-to-fit =
                        // min(max(preferred_minimum, available), preferred)
                        let available_width = shrink_to_fit_available_width(cb_w, box_props);
                        let preferred_minimum = intrinsic.min_content_width;
                        let preferred = intrinsic.max_content_width;
                        preferred_minimum
                            .max(available_width)
                            .min(preferred)
                            .max(0.0)
                    }
                    LayoutDisplay::Inline | LayoutDisplay::InlineListItem => {
                        // For inline elements, 'auto' width is the intrinsic/max-content width
                        intrinsic.max_content_width
                    }
                    // CSS 2.1 17.5.2.2: an auto-width table is as wide as
                    // its columns want, within its containing block:
                    // max(MIN, min(MAX, available)). Its MAX-content alone, as
                    // this was, ran a 600px newsletter table 2886px wide at a
                    // 760px viewport. (The intrinsic sizes carry the cell
                    // spacing and the caption; a `width` is floored at MIN
                    // below, after the box-sizing conversion.)
                    LayoutDisplay::Table | LayoutDisplay::InlineTable => {
                        let available_width = shrink_to_fit_available_width(cb_w, box_props);
                        intrinsic
                            .max_content_width
                            .min(available_width)
                            .max(intrinsic.min_content_width)
                            .max(0.0)
                    }
                    // Table cells: during intrinsic measurement, intrinsic sizes
                    // aren't known yet (0). Use containing block width so content
                    // can expand and be measured. The table layout algorithm sets
                    // the final cell width from computed column widths.
                    LayoutDisplay::TableCell => {
                        if matches!(cb_w, Text3AvailableSpace::MinContent) {
                            // The table's MIN-content measurement of the cell
                            // (`measure_cell_widths`, its min pass): the cell is
                            // as narrow as its content can be, so the text in
                            // it wraps at every opportunity and the column's
                            // minimum is its longest word, not its longest
                            // line (CSS 2.2 17.5.2.2). Sized at max-content
                            // here, no column ever shrank below its longest
                            // line and a narrow table ran past its width.
                            intrinsic.min_content_width.max(0.0)
                        } else if intrinsic.max_content_width > 0.0 {
                            intrinsic.max_content_width
                        } else {
                            // A definite containing block lets an unmeasured
                            // cell expand for measurement. Under a measurement
                            // CONSTRAINT there is nothing to expand into — the
                            // old sentinel arithmetic made this infinite; an
                            // unmeasured cell contributes zero until the table
                            // algorithm assigns real column widths.
                            cb_w.definite().map_or(0.0, |w| {
                                (w - box_props.margin.left
                                    - box_props.margin.right
                                    - box_props.border.left
                                    - box_props.border.right
                                    - box_props.padding.left
                                    - box_props.padding.right)
                                    .max(0.0)
                            })
                        }
                    }
                    // Other display types use intrinsic sizing
                    _ => intrinsic.max_content_width,
                }
            }
        }
        LayoutWidth::Px(px) => {
            let em = get_element_font_size(styled_dom, id, node_state);
            let rem = super::getters::get_root_font_size(styled_dom, node_state);
            // CSS `zoom` scales an absolute length (LAYOUT7).
            let pixels_opt = super::calc::resolve_pixel_value_no_percent_with_viewport(
                &px,
                em,
                rem,
                viewport_size.width,
                viewport_size.height,
            )
            .map(|v| super::getters::zoomed_length(styled_dom, id, px.metric, v));

            pixels_opt.unwrap_or_else(|| {
                px.to_percent().map_or(intrinsic.max_content_width, |p| {
                    // css-sizing-3 §5.2.1: a percentage against an indefinite
                    // size behaves as auto — the contribution of the pass's
                    // kind, never sentinel arithmetic.
                    match cb_w {
                        Text3AvailableSpace::Definite(w) => resolve_percentage_with_box_model(
                            w,
                            p.get(),
                            (box_props.margin.left, box_props.margin.right),
                            (box_props.border.left, box_props.border.right),
                            (box_props.padding.left, box_props.padding.right),
                        ),
                        Text3AvailableSpace::MinContent => intrinsic.min_content_width,
                        Text3AvailableSpace::MaxContent => intrinsic.max_content_width,
                    }
                })
            })
        }
        // +spec:intrinsic-sizing:069c75 - min-content, max-content, fit-content() sizing value
        // keywords +spec:intrinsic-sizing:1ce4fa - §3.2
        // min-content/max-content/fit-content() sizing values
        LayoutWidth::MinContent => intrinsic.min_content_width,
        LayoutWidth::MaxContent => intrinsic.max_content_width,
        // +spec:width-calculation:7b2128 - fit-content formula and non-negative inner size flooring
        // (css-sizing-3 §3.2) +spec:width-calculation:bf694a - min-content, max-content,
        // fit-content() sizing values css-sizing-3 §3.2: fit-content(<length-percentage>) =
        // min(max-content, max(min-content, <length-percentage>))
        LayoutWidth::FitContent(px) => {
            let em = get_element_font_size(styled_dom, id, node_state);
            let rem = super::getters::get_root_font_size(styled_dom, node_state);
            // An indefinite basis travels as NaN: a percent argument then
            // resolves to NaN, the fit-content formula propagates it, and the
            // non-finite net below lands on the content contribution — the
            // behaves-as-auto outcome, without sentinel arithmetic.
            let arg = super::calc::resolve_pixel_value_with_viewport(
                &px,
                cbw_unresolvable_nan,
                em,
                rem,
                viewport_size.width,
                viewport_size.height,
            );
            let arg = super::getters::zoomed_length(styled_dom, id, px.metric, arg);
            // The argument takes the place of the AVAILABLE space (css-sizing-3
            // 3.2): the content box gets its stretch-fit size, the argument
            // less this box's margins, borders and padding. So the
            // `fit-content` keyword, parsed as `fit-content(100%)`, is
            // min(max-content, max(min-content, stretch-fit)) - a padded
            // fit-content box of wrapping text fits its container. The result
            // is a content size whatever `box-sizing` says
            // (`width_is_quantitative`).
            if arg.is_finite() {
                let stretch_fit = (arg
                    - box_props.margin.left
                    - box_props.margin.right
                    - box_props.border.left
                    - box_props.border.right
                    - box_props.padding.left
                    - box_props.padding.right)
                    .max(0.0);
                intrinsic
                    .max_content_width
                    .min(intrinsic.min_content_width.max(stretch_fit))
            } else {
                // Against an indefinite basis it behaves as auto: the
                // contribution of the pass's kind.
                match cb_w {
                    Text3AvailableSpace::MinContent => intrinsic.min_content_width,
                    _ => intrinsic.max_content_width,
                }
            }
        }
        LayoutWidth::Calc(items) => {
            use azul_css::props::basic::pixel::DEFAULT_FONT_SIZE;
            let em = get_element_font_size(styled_dom, id, node_state);
            let calc_ctx = super::calc::CalcResolveContext {
                items,
                em_size: em,
                rem_size: DEFAULT_FONT_SIZE,
            };
            // A calc() with percent terms against an indefinite basis behaves
            // as auto, like the plain percentage above.
            match cb_w {
                Text3AvailableSpace::Definite(w) => super::calc::evaluate_calc(&calc_ctx, w),
                Text3AvailableSpace::MinContent => intrinsic.min_content_width,
                Text3AvailableSpace::MaxContent => intrinsic.max_content_width,
            }
        }
    };
    // css-sizing-3: "the used value is floored to preserve a non-negative inner size"
    //
    // And a net over EVERY arm above: a width that came out non-finite means
    // some input resolved against the indefinite (measurement-pass) containing
    // block — a percentage, a calc() with percent terms, anything. Spec-wise
    // such a size "behaves as auto" (febf0c), and auto under an indefinite
    // constraint is the max-content contribution (see
    // auto_block_inline_size_definite_or_max_content). Letting the infinity
    // through instead PERSISTS it as the node's used size, and no later stage
    // survives that — it becomes an infinite clip, u32::MAX device pixels, and
    // a ~900 GB pixmap request. Not loud: this is a legitimate, per-frame
    // situation during measurement, not a bug to report.
    let resolved_width = if resolved_width.is_finite() {
        resolved_width.max(0.0)
    } else {
        intrinsic.max_content_width.max(0.0)
    };

    // +spec:height-calculation:7880e3 - Distinction between box types for height/margin calculation
    // +spec:height-calculation:753d8d - Height calculation for various box types (§10.6)
    // +spec:positioning:d5184e - percentage height resolved against containing block height
    // +spec:height-calculation:6a6cac - §10.5 content height resolution (auto, length, percentage)
    // +spec:height-calculation:d398e4 - §10.5/10.6 height property resolution for different box
    // types Step 2: Resolve the CSS `height` property into a concrete pixel value.
    // CSS `height` always refers to the physical vertical dimension, regardless of writing mode.
    // Percentage values resolve against the containing block's physical height.
    // In horizontal-tb: height = block size. In vertical modes: height = inline size.
    // The physical-to-logical mapping happens in Step 5 below.
    // Percentage values for `height` are resolved against the containing block's height.
    // +spec:height-calculation:0b5b0a - abs-pos replaced elements use intrinsic height for auto
    let resolved_height = match css_height.unwrap_or_default() {
        LayoutHeight::Auto => {
            // +spec:width-calculation:be5eb1 - auto height means available block space is infinite
            // (unconstrained) +spec:replaced-elements:994ac6 - §10.6.2: auto height for
            // replaced elements uses intrinsic height or (used width)/ratio
            //
            // For block-level non-replaced containers in normal flow, CSS 2.2 §10.6.3
            // says auto height is resolved from children after layout. We return 0.0
            // as a placeholder; `apply_content_based_height` (cache.rs) overwrites it
            // with the laid-out content size. Reading `intrinsic.max_content_height`
            // here is unsafe: when the intrinsic pass short-circuits (e.g. a non-STF
            // subtree whose intrinsics are never consumed), that field is zero anyway
            // — so any caller that "trusts" the pre-layout value is depending on an
            // estimate that isn't guaranteed to exist.
            //
            // Shrink-to-fit contexts (inline-block, float, abspos, table/table-cell)
            // genuinely need intrinsic for width sizing; auto-height for those is
            // still driven by content, but we keep the intrinsic fallback for
            // backwards compatibility with the existing paths.
            // CSS 2.2 §10.6.4: an absolutely/fixed-positioned non-replaced box with
            // `height:auto` and BOTH `top` and `bottom` specified has a STRETCH-FIT
            // height = cb_height − top − bottom − margins. `position_out_of_flow_
            // elements` also derives this, but it runs AFTER the subtree is laid out —
            // so resolving it HERE (a definite, computed height) lets percentage-height
            // CHILDREN resolve against the real box during their own layout instead of
            // collapsing against a 0 placeholder. (Root cause of the slippy-map
            // VirtualView blank-bounds bug: its container fills via abs inset:0.)
            let abs_stretch_fit =
                if matches!(position, LayoutPosition::Absolute | LayoutPosition::Fixed)
                    && !is_replaced
                {
                    // §10.6.4 solves the height from the insets only against
                    // a DEFINITE containing block; under a measurement
                    // constraint there is no block to inset from, so the auto
                    // (content height) fallback below applies.
                    let off = crate::solver3::positioning::resolve_position_offsets(
                        styled_dom,
                        dom_id,
                        cb.flattened(),
                        *viewport_size,
                    );
                    match (off.top, off.bottom, cb_h.definite()) {
                        (Some(t), Some(b), Some(cbh)) => Some(
                            (cbh - t - b - box_props.margin.top - box_props.margin.bottom).max(0.0),
                        ),
                        _ => None,
                    }
                } else {
                    None
                };
            match abs_stretch_fit {
                Some(h) => h,
                // §10.6.2: auto height for a replaced element (image / VirtualView)
                // uses its intrinsic height — mirrors the auto-WIDTH replaced branch
                // above. Without this, replaced nodes (no flow content) get 0 height
                // (the blank-image / "300x0" bug).
                None if is_replaced => intrinsic.max_content_height,
                None => match display.unwrap_or_default() {
                    LayoutDisplay::Block
                    | LayoutDisplay::FlowRoot
                    | LayoutDisplay::ListItem
                    | LayoutDisplay::Flex
                    | LayoutDisplay::Grid => 0.0,
                    // Inline: height property does not apply (§10.6.1), handled earlier
                    // via css_height override, but be explicit anyway.
                    LayoutDisplay::Inline | LayoutDisplay::InlineListItem => 0.0,
                    // Shrink-to-fit and intrinsically-sized: keep using intrinsic pre-layout.
                    _ => intrinsic.max_content_height,
                },
            }
        }
        LayoutHeight::Px(px) => {
            let em = get_element_font_size(styled_dom, id, node_state);
            let rem = super::getters::get_root_font_size(styled_dom, node_state);
            // CSS `zoom` scales an absolute length (LAYOUT7).
            let pixels_opt = super::calc::resolve_pixel_value_no_percent_with_viewport(
                &px,
                em,
                rem,
                viewport_size.width,
                viewport_size.height,
            )
            .map(|v| super::getters::zoomed_length(styled_dom, id, px.metric, v));

            // +spec:height-calculation:37bc8c - percentage heights resolve against definite
            // containing block height
            pixels_opt.unwrap_or_else(|| {
                px.to_percent().map_or(intrinsic.max_content_height, |p| {
                    // Percentage against an indefinite block size behaves as
                    // auto = the content height. (Both measurement kinds map
                    // to max-content here: "min-content height" is height at
                    // min-content WIDTH, not a shorter height.)
                    cb_h.definite().map_or(intrinsic.max_content_height, |h| {
                        resolve_percentage_with_box_model(
                            h,
                            p.get(),
                            (box_props.margin.top, box_props.margin.bottom),
                            (box_props.border.top, box_props.border.bottom),
                            (box_props.padding.top, box_props.padding.bottom),
                        )
                    })
                })
            })
        }
        // equivalent to automatic size (not min_content_height which is height at min-content
        // width)
        LayoutHeight::MinContent => intrinsic.max_content_height,
        // equivalent to automatic size
        LayoutHeight::MaxContent => intrinsic.max_content_height,
        // css-sizing-3 §3.2: fit-content(<length-percentage>) = min(max-content, max(min-content,
        // <length-percentage>)) For block axis, both min-content and max-content equal auto
        // height
        LayoutHeight::FitContent(px) => {
            let em = get_element_font_size(styled_dom, id, node_state);
            let rem = super::getters::get_root_font_size(styled_dom, node_state);
            // NaN routing as in the width fit-content arm.
            let arg = super::calc::resolve_pixel_value_with_viewport(
                &px,
                cbh_unresolvable_nan,
                em,
                rem,
                viewport_size.width,
                viewport_size.height,
            );
            let arg = super::getters::zoomed_length(styled_dom, id, px.metric, arg);
            let auto_height = intrinsic.max_content_height;
            auto_height.min(auto_height.max(arg))
        }
        LayoutHeight::Calc(items) => {
            use azul_css::props::basic::pixel::DEFAULT_FONT_SIZE;
            let em = get_element_font_size(styled_dom, id, node_state);
            let calc_ctx = super::calc::CalcResolveContext {
                items,
                em_size: em,
                rem_size: DEFAULT_FONT_SIZE,
            };
            // Same indefinite-basis rule as the width calc arm.
            cb_h.definite().map_or(intrinsic.max_content_height, |h| {
                super::calc::evaluate_calc(&calc_ctx, h)
            })
        }
    };
    // css-sizing-3: "the used value is floored to preserve a non-negative inner size"
    // Same indefinite-input net as resolved_width above.
    let resolved_height = if resolved_height.is_finite() {
        resolved_height.max(0.0)
    } else {
        intrinsic.max_content_height.max(0.0)
    };

    // A picture keeps its own proportions (CSS 2.2 10.3.2 and 10.6.2): with both sizes auto
    // its tentative size is its natural size, and with one size given the other follows
    // through the natural ratio, measured on the content box. The stored min- and max-content
    // sizes cannot stand in for the natural size here: `max-width` narrows the width
    // contribution but nothing narrows the height, so the min/max table below would read a
    // far taller picture than the real one and squeeze a 256x192 photo under
    // `max-width: 16px; max-height: 16px` into a 1x16 sliver (Chrome: 16x12).
    let natural_size = match (intrinsic.preferred_width, intrinsic.preferred_height) {
        (Some(w), Some(h)) if is_replaced && w > 0.0 && h > 0.0 => Some((w, h)),
        _ => None,
    };
    let (resolved_width, resolved_height) = match natural_size {
        Some((natural_w, natural_h)) => {
            // A quantitative border-box size holds the padding and border; the ratio is the
            // content's.
            let border_box = matches!(
                get_css_box_sizing(styled_dom, id, node_state),
                MultiValue::Exact(azul_css::props::layout::LayoutBoxSizing::BorderBox)
            );
            let content_w = if border_box && width_is_quantitative {
                (resolved_width
                    - box_props.padding.left
                    - box_props.padding.right
                    - box_props.border.left
                    - box_props.border.right)
                    .max(0.0)
            } else {
                resolved_width
            };
            let content_h = if border_box && height_is_quantitative {
                (resolved_height
                    - box_props.padding.top
                    - box_props.padding.bottom
                    - box_props.border.top
                    - box_props.border.bottom)
                    .max(0.0)
            } else {
                resolved_height
            };
            match (width_is_auto, height_is_auto) {
                (true, true) => (natural_w, natural_h),
                (false, true) => (resolved_width, content_w * natural_h / natural_w),
                (true, false) => (content_h * natural_w / natural_h, resolved_height),
                (false, false) => (resolved_width, resolved_height),
            }
        }
        None => (resolved_width, resolved_height),
    };

    // +spec:replaced-elements:5a85ce - abs-pos replaced: derive auto width from height × intrinsic
    // ratio +spec:replaced-elements:aedb26 - abs-pos replaced: both auto, ratio but no
    // intrinsic w/h → block constraint CSS Position 3 §6.2 (abs-replaced-width): For absolutely
    // positioned replaced elements, if width is auto and the element has an intrinsic ratio,
    // width may be derived from height.
    let (resolved_width, resolved_height) = if is_replaced
        && width_is_auto
        && matches!(position, LayoutPosition::Absolute | LayoutPosition::Fixed)
    {
        let has_intrinsic_width = intrinsic.preferred_width.is_some_and(|w| w > 0.0);
        let has_intrinsic_height = intrinsic.preferred_height.is_some_and(|h| h > 0.0);
        let intrinsic_ratio = match (intrinsic.preferred_width, intrinsic.preferred_height) {
            (Some(iw), Some(ih)) if ih > 0.0 => Some(iw / ih),
            _ => None,
        };

        intrinsic_ratio.map_or((resolved_width, resolved_height), |ratio| {
            if height_is_auto && !has_intrinsic_width && has_intrinsic_height {
                // §6.2 case: both auto, no intrinsic width, has intrinsic height + ratio
                // → width = used height × ratio
                (resolved_height * ratio, resolved_height)
            } else if !height_is_auto {
                // §6.2 case: width auto, height not auto, has intrinsic ratio
                // → width = used height × ratio
                (resolved_height * ratio, resolved_height)
            } else if height_is_auto && !has_intrinsic_width && !has_intrinsic_height {
                // §6.2 case: both auto, has ratio but no intrinsic width or height
                // → use block-level non-replaced constraint equation for width
                // The §6.2 block constraint equation needs a definite inline
                // size; under a measurement constraint fall back to the
                // element's content contribution instead of stretching to a
                // sentinel.
                let block_width = cb_w.definite().map_or(intrinsic.max_content_width, |w| {
                    (w - box_props.margin.left
                        - box_props.margin.right
                        - box_props.border.left
                        - box_props.border.right
                        - box_props.padding.left
                        - box_props.padding.right)
                        .max(0.0)
                });
                (block_width, block_width / ratio)
            } else {
                (resolved_width, resolved_height)
            }
        })
    } else {
        (resolved_width, resolved_height)
    };

    // +spec:aspect-ratio:0 - CSS Sizing 4: a non-replaced box with `aspect-ratio` and
    // exactly one auto axis derives the auto axis from the definite one via the ratio.
    // The ratio is applied to the content box here (box-sizing:border-box, which would
    // fold in padding+border, is not yet handled). Replaced elements use their intrinsic
    // ratio in the block above.
    let (resolved_width, resolved_height) = match preferred_ratio(styled_dom, id, node_state) {
        // (the children's percentages see this height: `height_is_auto_for_children`)
        Some(ratio) if !is_replaced && height_is_auto && !width_is_auto => {
            (resolved_width, resolved_width / ratio)
        }
        Some(ratio) if !is_replaced && width_is_auto && !height_is_auto => {
            (resolved_height * ratio, resolved_height)
        }
        _ => (resolved_width, resolved_height),
    };

    // +spec:min-max-sizing:58869e - sizing properties
    // width/height/min-width/min-height/max-width/max-height applied here +spec:min-max-sizing:
    // 2e2414 - max-width/max-height specify maximum box dimensions, applied here
    // +spec:min-max-sizing:73f51a - tentative width clamped by max-width then min-width per §10.4
    // +spec:min-max-sizing:e98c4e - preferred size clamped by min/max, box-sizing handled
    // Step 3: Apply min/max constraints (CSS 2.2 § 10.4 and § 10.7)
    // "The tentative used width is calculated (without 'min-width' and 'max-width')
    // ...If the tentative used width is greater than 'max-width', the rules above are
    // applied again using the computed value of 'max-width' as the computed value for 'width'.
    // If the resulting width is smaller than 'min-width', the rules above are applied again
    // using the value of 'min-width' as the computed value for 'width'."

    // use the constraint violation table to coordinate width+height together;
    // for non-replaced elements, apply width and height constraints independently
    let has_intrinsic_ratio = intrinsic.preferred_width.is_some()
        && intrinsic.preferred_height.is_some()
        && intrinsic.preferred_width.unwrap_or(0.0) > 0.0
        && intrinsic.preferred_height.unwrap_or(0.0) > 0.0;

    // +spec:margin-collapsing:840eb6 - aspect ratio transfers size constraints across dimensions
    let (constrained_width, constrained_height) = if has_intrinsic_ratio {
        // +spec:width-calculation:ef71c4 - replaced elements with both width/height auto use
        // constraint violation table Replaced element with intrinsic ratio: use §10.4
        // constraint violation table
        apply_constraint_violation_table(
            styled_dom,
            id,
            node_state,
            resolved_width,
            resolved_height,
            // Indefinite axes travel as NaN: percent min/max constraints
            // against them are unresolvable and resolve_px_with_box_model
            // maps a non-finite basis to None (min -> 0, max -> unbounded).
            cbw_unresolvable_nan,
            cbh_unresolvable_nan,
            box_props,
        )
    } else {
        // Non-replaced element: apply width and height constraints independently.
        //
        // The min/max widths and the tentative width must be in ONE box
        // space. With `box-sizing: border-box` the min/max widths are
        // border-box sizes (CSS Box Sizing 3 s3); a quantitative width is
        // one too, but an auto / intrinsic-keyword width is a CONTENT size
        // (`width_is_quantitative`). Clamping that content size with a
        // border-box `min-width: 100%` and adding the padding afterwards made
        // AzMail's inline-block paper 524px wide in a 500px pane (MAIL6,
        // Chrome 500): the content width goes into border-box space for the
        // clamp and back out of it.
        let border_box_constraints_on_content = !width_is_quantitative
            && matches!(
                get_css_box_sizing(styled_dom, id, node_state),
                MultiValue::Exact(azul_css::props::layout::LayoutBoxSizing::BorderBox)
            );
        let cw = if border_box_constraints_on_content {
            let pb_w = box_props.padding.left
                + box_props.padding.right
                + box_props.border.left
                + box_props.border.right;
            (apply_width_constraints(
                styled_dom,
                id,
                node_state,
                resolved_width + pb_w,
                cbw_unresolvable_nan,
                box_props,
            ) - pb_w)
                .max(0.0)
        } else {
            apply_width_constraints(
                styled_dom,
                id,
                node_state,
                resolved_width,
                cbw_unresolvable_nan,
                box_props,
            )
        };

        let ch = apply_height_constraints(
            styled_dom,
            id,
            node_state,
            resolved_height,
            cbh_unresolvable_nan,
            box_props,
        );
        (cw, ch)
    };

    // +spec:box-model:cc170b - box-sizing: border-box includes padding+border in specified size;
    // content-box adds them outside; content size floored at zero +spec:box-model:d9d797 -
    // box-sizing: content-box vs border-box dimension interpretation +spec:box-model:e2a773 -
    // box-sizing: border-box includes padding+border in width/height; content-box adds them outside
    // +spec:box-sizing:8159a8 - box-sizing property indicates whether content-box or border-box is
    // measured +spec:box-sizing:b0ff05 - border-box sets border-box to specified size,
    // content-box calculated from it +spec:box-sizing:aefeb2 - box-sizing: content-box vs
    // border-box width/height interpretation +spec:box-sizing:e2e28c - width/height refer to
    // content-box size by default (content-box); box-sizing: border-box makes them refer to
    // border-box size Step 4: Convert to border-box dimensions, respecting box-sizing property
    // CSS box-sizing:
    // - content-box (default): width/height set content size, border+padding are added
    // - border-box: width/height set border-box size, border+padding are included
    let box_sizing = match get_css_box_sizing(styled_dom, id, node_state) {
        MultiValue::Exact(bs) => bs,
        MultiValue::Auto | MultiValue::Initial | MultiValue::Inherit => {
            azul_css::props::layout::LayoutBoxSizing::ContentBox
        }
    };

    let (border_box_width, border_box_height) = match box_sizing {
        azul_css::props::layout::LayoutBoxSizing::BorderBox => {
            // +spec:box-sizing:cdfe09 - box-sizing: border-box makes width/height set the border
            // box +spec:box-sizing:3ba6d3 - content-box floors at 0px, so border-box
            // can't be less than padding+border
            let min_border_box_w = box_props.padding.left
                + box_props.padding.right
                + box_props.border.left
                + box_props.border.right;
            let min_border_box_h = box_props.padding.top
                + box_props.padding.bottom
                + box_props.border.top
                + box_props.border.bottom;
            // +spec:box-model:4f423b - used values refer to the border box when box-sizing:
            // border-box border-box: The width/height values already include border and
            // padding CSS Box Sizing Level 3: "the specified width and height (and
            // respective min/max properties) on this element determine the border box
            // of the element" However, non-quantitative values (auto, min-content,
            // max-content) are not influenced by box-sizing, so they still need
            // border+padding added. Floor: content-box cannot go negative, so
            // border-box >= padding+border
            let bw = if width_is_quantitative {
                constrained_width.max(min_border_box_w)
            } else {
                constrained_width
                    + box_props.padding.left
                    + box_props.padding.right
                    + box_props.border.left
                    + box_props.border.right
            };
            let bh = if height_is_quantitative {
                constrained_height.max(min_border_box_h)
            } else {
                constrained_height
                    + box_props.padding.top
                    + box_props.padding.bottom
                    + box_props.border.top
                    + box_props.border.bottom
            };
            (bw, bh)
        }
        azul_css::props::layout::LayoutBoxSizing::ContentBox => {
            // +spec:box-sizing:fead70 - content-box: width/height set content size, border+padding
            // added outside
            let border_box_width = constrained_width
                + box_props.padding.left
                + box_props.padding.right
                + box_props.border.left
                + box_props.border.right;
            let border_box_height = constrained_height
                + box_props.padding.top
                + box_props.padding.bottom
                + box_props.border.top
                + box_props.border.bottom;
            (border_box_width, border_box_height)
        }
    };

    // CSS 2.1 17.5.2.2: a table is never narrower than its columns' minimum
    // (MIN, carried by its intrinsic min-content: the columns, the cell
    // spacing, the caption) - not with a smaller `width`, not under a
    // `max-width`. Its border box is at least MIN plus its padding and
    // border, whatever its box-sizing.
    let border_box_width = if !is_vertical
        && matches!(
            display.unwrap_or_default(),
            LayoutDisplay::Table | LayoutDisplay::InlineTable
        )
        && intrinsic.min_content_width.is_finite()
    {
        border_box_width.max(
            intrinsic.min_content_width
                + box_props.padding.left
                + box_props.padding.right
                + box_props.border.left
                + box_props.border.right,
        )
    } else {
        border_box_width
    };

    // +spec:block-formatting-context:c6fb58 - vertical writing modes swap layout dimensions
    // +spec:min-max-sizing:d97870 - width/height/min/max refer to physical dimensions; layout rules
    // are logical Step 5: Map the resolved physical dimensions to logical dimensions.
    //
    // CSS Writing Modes Level 4:
    // - In horizontal-tb: width = inline (cross) size, height = block (main) size.
    // - In vertical-rl/lr: width = block (main) size, height = inline (cross) size.
    //
    // `from_main_cross` handles this mapping: given (main, cross) and writing mode,
    // it produces the correct LogicalSize with physical (width, height).
    let (main_size, cross_size) = if is_vertical {
        // Vertical writing mode: width is the block (main) dimension,
        // height is the inline (cross) dimension.
        (border_box_width, border_box_height)
    } else {
        // Horizontal writing mode (default): width is cross, height is main.
        (border_box_height, border_box_width)
    };

    // Step 6: Construct the final LogicalSize from the logical dimensions.
    // +spec:min-max-sizing:2f66a6 - direction-dependent layout rules abstracted to logical
    // start/end via writing mode
    let result =
        LogicalSize::from_main_cross(main_size, cross_size, writing_mode.unwrap_or_default());

    Ok(result)
}

// +spec:min-max-sizing:b02ebc - sizing properties min-width/max-width/min-height/max-height and
// preferred aspect ratio +spec:replaced-elements:740f3e - constraint violation table for replaced
// elements with intrinsic ratio and both width/height auto +spec:min-max-sizing:939f2c - use
// min-width/min-height <length> with aspect ratio for replaced elements with intrinsic ratios.
// Implements all 10 cases from the spec table, coordinating +spec:min-max-sizing:07620d - CSS 2.2
// §10.4 constraint violation table for replaced elements with intrinsic ratios Implements all 11
// cases from the spec table, coordinating width and height together to preserve the aspect ratio
// while respecting min/max constraints.
fn apply_constraint_violation_table(
    styled_dom: &StyledDom,
    id: NodeId,
    node_state: &StyledNodeState,
    w: f32, // tentative width (ignoring min/max)
    h: f32, // tentative height (ignoring min/max)
    containing_block_width: f32,
    containing_block_height: f32,
    box_props: &BoxProps,
) -> (f32, f32) {
    use crate::solver3::getters::{
        get_css_max_height, get_css_max_width, get_css_min_height, get_css_min_width, MultiValue,
    };

    // Resolve em against the element's OWN font-size and rem against the root
    // font-size, NOT a hard-coded 16px.
    let em = get_element_font_size(styled_dom, id, node_state);
    let rem = super::getters::get_root_font_size(styled_dom, node_state);

    // +spec:min-max-sizing:92ab8d - constraint violation table for replaced elements with intrinsic
    // ratio (cyclic percentage contributions use auto fallback) +spec:min-max-sizing:ad8605 -
    // min-height/max-height interact with percentage heights; percentages behave as auto in
    // intrinsic contribution calc

    // +spec:positioning:c0af55 - automatic minimum size of abspos box is always zero (default 0.0)
    // Resolve min-width (default 0)
    let min_w = match get_css_min_width(styled_dom, id, node_state) {
        MultiValue::Exact(mw) => {
            resolve_px_with_box_model(&mw.inner, containing_block_width, box_props, true, em, rem)
                .map_or(0.0, |v| super::getters::zoomed_length(styled_dom, id, mw.inner.metric, v))
        }
        _ => 0.0,
    };

    // Resolve max-width (default infinity)
    let max_w = match get_css_max_width(styled_dom, id, node_state) {
        MultiValue::Exact(mw) => {
            if mw.inner.number.get() >= core::f32::MAX - 1.0 {
                f32::MAX
            } else {
                resolve_px_with_box_model(
                    &mw.inner,
                    containing_block_width,
                    box_props,
                    true,
                    em,
                    rem,
                )
                .map_or(f32::MAX, |v| super::getters::zoomed_length(styled_dom, id, mw.inner.metric, v))
            }
        }
        _ => f32::MAX,
    };

    // Resolve min-height (default 0)
    let min_h = match get_css_min_height(styled_dom, id, node_state) {
        MultiValue::Exact(mh) => resolve_px_with_box_model(
            &mh.inner,
            containing_block_height,
            box_props,
            false,
            em,
            rem,
        )
        .map_or(0.0, |v| super::getters::zoomed_length(styled_dom, id, mh.inner.metric, v)),
        _ => 0.0,
    };

    // Resolve max-height (default infinity)
    let max_h = match get_css_max_height(styled_dom, id, node_state) {
        MultiValue::Exact(mh) => {
            if mh.inner.number.get() >= core::f32::MAX - 1.0 {
                f32::MAX
            } else {
                resolve_px_with_box_model(
                    &mh.inner,
                    containing_block_height,
                    box_props,
                    false,
                    em,
                    rem,
                )
                .map_or(f32::MAX, |v| super::getters::zoomed_length(styled_dom, id, mh.inner.metric, v))
            }
        }
        _ => f32::MAX,
    };

    // max(min, max) so that min ≤ max holds true."
    let max_w = max_w.max(min_w);
    let max_h = max_h.max(min_h);

    // Guard against zero dimensions (avoid division by zero)
    if w <= 0.0 || h <= 0.0 {
        return (w.max(min_w).min(max_w), h.max(min_h).min(max_h));
    }

    let w_over = w > max_w;
    let w_under = w < min_w;
    let h_over = h > max_h;
    let h_under = h < min_h;

    // +spec:min-max-sizing:713560 - constraint violation table for replaced elements with intrinsic
    // ratio
    match (w_over, w_under, h_over, h_under) {
        // Row 1: no constraint violation
        (false, false, false, false) => (w, h),

        // Row 2: w > max-width only
        (true, false, false, false) => (max_w, (max_w * h / w).max(min_h)),

        // Row 3: w < min-width only
        (false, true, false, false) => (min_w, (min_w * h / w).min(max_h)),

        // Row 4: h > max-height only
        (false, false, true, false) => ((max_h * w / h).max(min_w), max_h),

        // Row 5: h < min-height only
        (false, false, false, true) => ((min_h * w / h).min(max_w), min_h),

        // Row 6+7: (w > max-width) and (h > max-height)
        (true, false, true, false) => {
            if max_w / w <= max_h / h {
                (max_w, (max_w * h / w).max(min_h))
            } else {
                ((max_h * w / h).max(min_w), max_h)
            }
        }

        // Row 8+9: (w < min-width) and (h < min-height)
        (false, true, false, true) => {
            if min_w / w <= min_h / h {
                ((min_h * w / h).min(max_w), min_h)
            } else {
                (min_w, (min_w * h / w).min(max_h))
            }
        }

        // Row 10: (w < min-width) and (h > max-height)
        (false, true, true, false) => (min_w, max_h),

        // Row 11: (w > max-width) and (h < min-height)
        (true, false, false, true) => (max_w, min_h),

        // Fallback (impossible combinations like w_over && w_under)
        _ => (w.max(min_w).min(max_w), h.max(min_h).min(max_h)),
    }
}

// +spec:min-max-sizing:114b53 - min-width/max-width/min-height/max-height property definitions:
// initial values, percentage resolution against containing block, applies to elements accepting
// width/height +spec:min-max-sizing:12667d - width/height/min-width/min-height/max-width/max-height
// properties from CSS Sizing 3
/// +spec:min-max-sizing:205e9e - intrinsic size constraints (min/max-content contributions, min/max
/// sizing properties)
// +spec:min-max-sizing:cac146 - min-width/min-height specify minimum box dimensions; max overridden
// by min +spec:width-calculation:e77d58 - min/max-width clamping algorithm per CSS 2.2 § 10.4
// +spec:width-calculation:1d63f0 - min-width/max-width property resolution and value meanings
/// Apply min-width and max-width constraints to tentative width
/// Per CSS 2.2 § 10.4: min-width overrides max-width if min > max
fn apply_width_constraints(
    styled_dom: &StyledDom,
    id: NodeId,
    node_state: &StyledNodeState,
    tentative_width: f32,
    containing_block_width: f32,
    box_props: &BoxProps,
) -> f32 {
    use crate::solver3::getters::{get_css_max_width, get_css_min_width, MultiValue};

    // Resolve em against the element's OWN font-size and rem against the root.
    let em = get_element_font_size(styled_dom, id, node_state);
    let rem = super::getters::get_root_font_size(styled_dom, node_state);

    // +spec:display-property:0c55e5 - auto min-width resolves to 0 for CSS2 display types
    // Resolve min-width (default is 0)
    let min_width = match get_css_min_width(styled_dom, id, node_state) {
        MultiValue::Exact(mw) => {
            resolve_px_with_box_model(&mw.inner, containing_block_width, box_props, true, em, rem)
                .map_or(0.0, |v| super::getters::zoomed_length(styled_dom, id, mw.inner.metric, v))
        }
        _ => 0.0,
    };

    // Resolve max-width (default is infinity/none)
    let max_width = match get_css_max_width(styled_dom, id, node_state) {
        MultiValue::Exact(mw) => {
            if mw.inner.number.get() >= core::f32::MAX - 1.0 {
                None
            } else {
                resolve_px_with_box_model(
                    &mw.inner,
                    containing_block_width,
                    box_props,
                    true,
                    em,
                    rem,
                )
                .map(|v| super::getters::zoomed_length(styled_dom, id, mw.inner.metric, v))
            }
        }
        _ => None,
    };

    // Apply constraints: max(min_width, min(tentative, max_width))
    // If min > max, min wins per CSS spec
    let mut result = tentative_width;
    if let Some(max) = max_width {
        result = result.min(max);
    }
    result.max(min_width)
}

/// Apply min-height and max-height constraints to tentative height
/// Per CSS 2.2 § 10.7: min-height overrides max-height if min > max
// +spec:height-calculation:22a77a - percentage min/max-height resolved against containing block; if
// CB height depends on content and element is not absolutely positioned, percentage treated as 0
// (min-height) or none (max-height) +spec:height-calculation:982aaf - min-height/max-height
// constrain box heights to a range +spec:height-calculation:c6c33a - min-height and max-height
// property resolution and application
fn apply_height_constraints(
    styled_dom: &StyledDom,
    id: NodeId,
    node_state: &StyledNodeState,
    tentative_height: f32,
    containing_block_height: f32,
    box_props: &BoxProps,
) -> f32 {
    use crate::solver3::getters::{get_css_max_height, get_css_min_height, MultiValue};

    // Resolve em against the element's OWN font-size and rem against the root.
    let em = get_element_font_size(styled_dom, id, node_state);
    let rem = super::getters::get_root_font_size(styled_dom, node_state);

    // for backwards-compat with CSS2 display types (block, inline, inline-block, table)
    // Resolve min-height (default is 0)
    let min_height = match get_css_min_height(styled_dom, id, node_state) {
        MultiValue::Exact(mh) => resolve_px_with_box_model(
            &mh.inner,
            containing_block_height,
            box_props,
            false,
            em,
            rem,
        )
        .map_or(0.0, |v| super::getters::zoomed_length(styled_dom, id, mh.inner.metric, v)),
        _ => 0.0,
    };

    // Resolve max-height (default is infinity/none)
    let max_height = match get_css_max_height(styled_dom, id, node_state) {
        MultiValue::Exact(mh) => {
            if mh.inner.number.get() >= core::f32::MAX - 1.0 {
                None
            } else {
                resolve_px_with_box_model(
                    &mh.inner,
                    containing_block_height,
                    box_props,
                    false,
                    em,
                    rem,
                )
                .map(|v| super::getters::zoomed_length(styled_dom, id, mh.inner.metric, v))
            }
        }
        _ => None,
    };

    // +spec:height-calculation:297001 - min/max height constraint algorithm per CSS 2.2 §10.7
    // Apply constraints: max(min_height, min(tentative, max_height))
    // If min > max, min wins per CSS spec
    let mut result = tentative_height;
    if let Some(max) = max_height {
        result = result.min(max);
    }
    result.max(min_height)
}

/// The used block size of a box whose block size is `auto`, from the
/// content-based size the layout of its children produced (CSS 2.2 10.7):
/// the content size clamped by `max-height`, then by `min-height`, which wins
/// a conflict.
///
/// `border_box` is the box's block-axis border-box extent as the
/// content-based sizing gave it, and the result is a border box too. The
/// limits apply to the content box under `box-sizing: content-box` and to the
/// border box under `border-box` (CSS Box Sizing 3), floored at the padding
/// and border. `horizontal` picks the axis: in a horizontal writing mode the
/// block axis is the physical height (`min-height` / `max-height`), in a
/// vertical one the physical width (`min-width` / `max-width`).
/// `containing_block_extent` is that axis of the containing block, NaN when
/// it is indefinite (a percentage limit then does not apply).
#[allow(clippy::too_many_arguments)]
pub(crate) fn clamp_auto_block_size(
    styled_dom: &StyledDom,
    id: NodeId,
    node_state: &StyledNodeState,
    border_box: f32,
    containing_block_extent: f32,
    box_props: &BoxProps,
    horizontal: bool,
) -> f32 {
    let extras = if horizontal {
        box_props.padding.top
            + box_props.padding.bottom
            + box_props.border.top
            + box_props.border.bottom
    } else {
        box_props.padding.left
            + box_props.padding.right
            + box_props.border.left
            + box_props.border.right
    };
    let constrain = |tentative: f32| {
        if horizontal {
            apply_height_constraints(
                styled_dom,
                id,
                node_state,
                tentative,
                containing_block_extent,
                box_props,
            )
        } else {
            apply_width_constraints(
                styled_dom,
                id,
                node_state,
                tentative,
                containing_block_extent,
                box_props,
            )
        }
    };
    let border_box_sizing = matches!(
        get_css_box_sizing(styled_dom, id, node_state),
        MultiValue::Exact(azul_css::props::layout::LayoutBoxSizing::BorderBox)
    );
    if border_box_sizing {
        constrain(border_box).max(extras)
    } else {
        constrain((border_box - extras).max(0.0)) + extras
    }
}

#[must_use]
pub fn extract_text_from_node(styled_dom: &StyledDom, node_id: NodeId) -> Option<String> {
    match &styled_dom.node_data.as_container()[node_id].get_node_type() {
        NodeType::Text(text_data) => Some(text_data.as_str().to_string()),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::too_many_lines)]
mod autotest_generated {
    use std::collections::{BTreeMap, HashMap, HashSet};

    use azul_core::{
        dom::{Dom, DomId, IdOrClass},
        selection::TextSelection,
    };
    use azul_css::props::basic::{FontRef, SizeMetric};

    use super::*;
    use crate::solver3::{
        geometry::{EdgeSizes, MarginAuto, PackedBoxProps},
        layout_tree::{generate_layout_tree, LayoutNodeCold, LayoutNodeWarm},
    };

    // ==================================================================
    // Fixtures
    // ==================================================================

    const VIEWPORT: LogicalSize = LogicalSize {
        width: 800.0,
        height: 600.0,
    };

    const BLOCK: FormattingContext = FormattingContext::Block {
        establishes_new_context: false,
    };

    fn size(w: f32, h: f32) -> LogicalSize {
        LogicalSize::new(w, h)
    }

    fn all_edges(v: f32) -> EdgeSizes {
        EdgeSizes {
            top: v,
            right: v,
            bottom: v,
            left: v,
        }
    }

    /// `BoxProps` with the same value on every edge of each ring.
    fn props(margin: f32, border: f32, padding: f32) -> BoxProps {
        BoxProps {
            margin: all_edges(margin),
            border: all_edges(border),
            padding: all_edges(padding),
            margin_auto: MarginAuto::default(),
        }
    }

    fn zero_props() -> BoxProps {
        props(0.0, 0.0, 0.0)
    }

    fn isz(min_w: f32, max_w: f32, min_h: f32, max_h: f32) -> IntrinsicSizes {
        IntrinsicSizes {
            min_content_width: min_w,
            max_content_width: max_w,
            preferred_width: None,
            min_content_height: min_h,
            max_content_height: max_h,
            preferred_height: None,
            preferred_aspect_ratio: None,
        }
    }

    fn styled(dom: Dom, css_str: &str) -> StyledDom {
        let mut dom = dom;
        let (css, _warnings) = azul_css::parser2::new_from_str(css_str);
        StyledDom::create(&mut dom, css)
    }

    fn div_class(class: &str) -> Dom {
        Dom::create_div().with_ids_and_classes(vec![IdOrClass::Class(class.into())].into())
    }

    /// Owns everything a `LayoutContext` borrows. A font-less `FontManager`
    /// (empty `FcFontCache`) is enough for every function exercised here:
    /// text *shaping* is never reached — the DOM fixtures that go through the
    /// intrinsic-sizing pass carry no text nodes, and the text fixtures only
    /// go through `collect_inline_content`, which gathers but never measures.
    struct Env {
        styled_dom: StyledDom,
        font_manager: FontManager<FontRef>,
        text_selections: BTreeMap<DomId, TextSelection>,
        counters: HashMap<(usize, String), i32>,
        image_cache: azul_core::resources::ImageCache,
        debug_messages: Option<Vec<LayoutDebugMessage>>,
    }

    impl Env {
        fn new(styled_dom: StyledDom) -> Self {
            Self {
                styled_dom,
                font_manager: FontManager::new(FcFontCache::default())
                    .expect("FontManager over an empty font cache"),
                text_selections: BTreeMap::new(),
                counters: HashMap::new(),
                image_cache: azul_core::resources::ImageCache::default(),
                debug_messages: None,
            }
        }

        fn ctx(&mut self) -> LayoutContext<'_, FontRef> {
            LayoutContext {
                owner_colors: Default::default(),
                seat_focus_rings: Vec::new(),
                paint_selection_handles: false,
                reflowed_ifcs: BTreeSet::new(),
                style_cache: Default::default(),
                virtual_view_sizes: None,
                scrollbar_style_cache: core::cell::RefCell::new(HashMap::new()),
                pass_memo: Default::default(),
                styled_dom: &self.styled_dom,
                font_manager: &self.font_manager,
                text_selections: &self.text_selections,
                debug_messages: &mut self.debug_messages,
                counters: &mut self.counters,
                viewport_size: VIEWPORT,
                canvas_rect: azul_core::geom::LogicalRect::new(azul_core::geom::LogicalPosition::zero(), VIEWPORT),
                fragmentation_context: None,
                cursor_is_visible: true,
                cursor_locations: Vec::new(),
                preedit_text: None,
                cache_map: crate::solver3::cache::LayoutCacheMap::default(),
                image_cache: &self.image_cache,
                content_overlay: None,
                system_style: None,
                get_system_time_fn: azul_core::task::GetSystemTimeCallback {
                    cb: azul_core::task::get_system_time_libstd,
                },
            }
        }
    }

    fn hot(parent: Option<usize>, fc: FormattingContext, bp: &BoxProps) -> LayoutNodeHot {
        LayoutNodeHot {
            box_props: PackedBoxProps::pack(bp),
            dom_node_id: None,
            used_size: None,
            formatting_context: fc,
            parent,
        }
    }

    /// Hand-builds a `LayoutTree` (SoA invariants kept consistent) from hot
    /// nodes + per-node child lists. `dom_node_id` is `None` throughout, which
    /// is exactly the "anonymous box" path through the sizing code.
    fn tree_of(nodes: Vec<LayoutNodeHot>, child_lists: &[Vec<usize>]) -> LayoutTree {
        let n = nodes.len();
        let mut children_arena: Vec<usize> = Vec::new();
        let mut children_offsets: Vec<(u32, u32)> = Vec::with_capacity(n);
        for cl in child_lists {
            let start = u32::try_from(children_arena.len()).expect("arena fits in u32");
            children_arena.extend_from_slice(cl);
            children_offsets.push((start, u32::try_from(cl.len()).expect("len fits in u32")));
        }
        while children_offsets.len() < n {
            children_offsets.push((0, 0));
        }
        LayoutTree {
            nodes,
            warm: vec![LayoutNodeWarm::default(); n],
            cold: vec![LayoutNodeCold::default(); n],
            root: 0,
            dom_to_layout: Default::default(),
            children_arena,
            children_offsets,
            subtree_needs_intrinsic: Vec::new(),
        }
    }

    /// The single layout index of a DOM node (fixtures never produce splits).
    fn layout_index(tree: &LayoutTree, dom_id: NodeId) -> usize {
        tree.dom_to_layout
            .get(&dom_id)
            .and_then(|v| v.first())
            .expect("DOM node has a layout node")
            .index()
    }

    // ==================================================================
    // resolve_percentage_with_box_model  (numeric)
    // ==================================================================

    #[test]
    fn resolve_percentage_at_zero_is_zero_on_both_operands() {
        assert_eq!(
            resolve_percentage_with_box_model(0.0, 0.5, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)),
            0.0
        );
        assert_eq!(
            resolve_percentage_with_box_model(800.0, 0.0, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)),
            0.0
        );
    }

    #[test]
    fn resolve_percentage_ignores_the_box_model_arguments_entirely() {
        // Documented contract: margins/borders/paddings are accepted for
        // call-site convenience and MUST NOT influence the result (CSS 2.1
        // §10.2 — percentages resolve against the containing block itself).
        let plain =
            resolve_percentage_with_box_model(800.0, 0.5, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
        let poisoned = resolve_percentage_with_box_model(
            800.0,
            0.5,
            (f32::NAN, f32::INFINITY),
            (f32::MAX, f32::MIN),
            (-1e30, 1e30),
        );
        assert_eq!(plain, 400.0);
        assert_eq!(
            poisoned, 400.0,
            "box-model args must not leak into the result"
        );
    }

    #[test]
    fn resolve_percentage_floors_negative_products_at_zero() {
        // +spec:containing-block:f1344e — negative CB width yields zero.
        assert_eq!(
            resolve_percentage_with_box_model(-800.0, 0.5, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)),
            0.0
        );
        assert_eq!(
            resolve_percentage_with_box_model(800.0, -0.5, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)),
            0.0
        );
        // Two negatives multiply back to a positive — still deterministic.
        assert_eq!(
            resolve_percentage_with_box_model(-800.0, -0.5, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)),
            400.0
        );
    }

    #[test]
    fn resolve_percentage_never_returns_nan() {
        // f32::max(NaN, 0.0) == 0.0, so every NaN-producing combination
        // (NaN operand, or inf * 0 == NaN) collapses to a defined 0.0.
        for (cb, pct) in [
            (f32::NAN, 0.5),
            (800.0, f32::NAN),
            (f32::NAN, f32::NAN),
            (f32::INFINITY, 0.0),
            (f32::NEG_INFINITY, 0.0),
            (f32::NEG_INFINITY, 0.5),
        ] {
            let r = resolve_percentage_with_box_model(cb, pct, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
            assert!(!r.is_nan(), "NaN escaped for cb={cb}, pct={pct}");
            assert_eq!(r, 0.0, "cb={cb}, pct={pct}");
        }
    }

    #[test]
    fn resolve_percentage_saturates_to_infinity_on_overflow() {
        // f32::MAX * 100 overflows to +inf — saturation, not a panic.
        let r =
            resolve_percentage_with_box_model(f32::MAX, 100.0, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
        assert!(r.is_infinite() && r.is_sign_positive());
        // An infinite CB with a finite non-zero percentage stays infinite.
        let r = resolve_percentage_with_box_model(
            f32::INFINITY,
            0.5,
            (0.0, 0.0),
            (0.0, 0.0),
            (0.0, 0.0),
        );
        assert!(r.is_infinite() && r.is_sign_positive());
    }

    #[test]
    fn resolve_percentage_is_monotone_in_the_percentage() {
        let at = |p: f32| {
            resolve_percentage_with_box_model(800.0, p, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0))
        };
        assert!(at(0.0) <= at(0.25) && at(0.25) <= at(0.5) && at(0.5) <= at(1.0));
        assert_eq!(at(1.0), 800.0);
    }

    // ==================================================================
    // resolve_px_with_box_model  (numeric)
    // ==================================================================

    #[test]
    fn resolve_px_absolute_length_ignores_the_containing_block() {
        let bp = props(7.0, 3.0, 11.0);
        let px = PixelValue::const_px(50);
        assert_eq!(
            resolve_px_with_box_model(&px, 800.0, &bp, true, 16.0, 16.0),
            Some(50.0)
        );
        // A wildly different containing block cannot move an absolute length.
        assert_eq!(
            resolve_px_with_box_model(&px, -1.0e30, &bp, false, 16.0, 16.0),
            Some(50.0)
        );
    }

    #[test]
    fn resolve_px_percentage_resolves_against_the_containing_block_on_either_axis() {
        let bp = props(10.0, 2.0, 5.0);
        let px = PixelValue::const_percent(50);
        let horizontal = resolve_px_with_box_model(&px, 800.0, &bp, true, 16.0, 16.0);
        let vertical = resolve_px_with_box_model(&px, 800.0, &bp, false, 16.0, 16.0);
        assert_eq!(horizontal, Some(400.0));
        // `is_horizontal` picks which box-model edges are passed down, but the
        // resolver discards them — so both axes agree for the same CB extent.
        assert_eq!(vertical, horizontal);
    }

    #[test]
    fn resolve_px_percentage_against_a_degenerate_containing_block_cannot_resolve() {
        // A non-finite containing dimension is INDEFINITE, and css-sizing-3
        // says a percentage against it cannot resolve — so the answer is None,
        // routing each caller to its own "no constraint" fallback. The old
        // contract answered Some(0.0) instead, which zeroed a percent
        // max-width under a measurement pass and crushed the box.
        let bp = zero_props();
        let px = PixelValue::const_percent(50);
        for cb in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY] {
            assert_eq!(
                resolve_px_with_box_model(&px, cb, &bp, true, 16.0, 16.0),
                None,
                "cb={cb} is indefinite and must not resolve"
            );
        }
        // A negative but FINITE containing block is still definite — it
        // resolves, floored to zero.
        assert_eq!(
            resolve_px_with_box_model(&px, -800.0, &bp, true, 16.0, 16.0),
            Some(0.0)
        );
    }

    #[test]
    fn resolve_px_em_and_rem_resolve_against_the_supplied_font_sizes() {
        let bp = zero_props();
        assert_eq!(
            resolve_px_with_box_model(&PixelValue::const_em(3), 800.0, &bp, true, 20.0, 16.0),
            Some(60.0)
        );
        assert_eq!(
            resolve_px_with_box_model(
                &PixelValue::from_metric(SizeMetric::Rem, 2.0),
                800.0,
                &bp,
                true,
                20.0,
                16.0
            ),
            Some(32.0)
        );
        // A zero font-size collapses em to 0 rather than producing NaN.
        assert_eq!(
            resolve_px_with_box_model(&PixelValue::const_em(3), 800.0, &bp, true, 0.0, 0.0),
            Some(0.0)
        );
    }

    #[test]
    fn resolve_px_returns_none_for_viewport_units() {
        // Viewport units are neither absolute (no viewport is threaded in here)
        // nor percentages, so this resolver reports "cannot resolve". Every
        // caller (`apply_width_constraints`, `apply_height_constraints`,
        // `apply_constraint_violation_table`) turns that into the *default*
        // (0 / none), i.e. a `min-width: 10vw` constraint is silently dropped.
        let bp = zero_props();
        for metric in [
            SizeMetric::Vw,
            SizeMetric::Vh,
            SizeMetric::Vmin,
            SizeMetric::Vmax,
        ] {
            let px = PixelValue::from_metric(metric, 10.0);
            assert_eq!(
                resolve_px_with_box_model(&px, 800.0, &bp, true, 16.0, 16.0),
                None,
                "{metric:?} unexpectedly resolved"
            );
        }
    }

    #[test]
    fn resolve_px_extreme_lengths_stay_finite() {
        // `PixelValue` stores its number as a fixed-point isize, so f32
        // extremes are clamped at construction — nothing infinite or NaN can
        // reach the sizing math through a `PixelValue`.
        let bp = zero_props();
        for raw in [
            f32::MAX,
            f32::MIN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ] {
            let px = PixelValue::px(raw);
            let r = resolve_px_with_box_model(&px, 800.0, &bp, true, 16.0, 16.0)
                .expect("px metric always resolves to Some");
            assert!(
                r.is_finite(),
                "non-finite length from PixelValue::px({raw})"
            );
        }
        assert_eq!(
            resolve_px_with_box_model(&PixelValue::px(f32::NAN), 800.0, &bp, true, 16.0, 16.0),
            Some(0.0),
            "NaN saturates to 0 in the fixed-point encoding"
        );
    }

    // ==================================================================
    // auto_block_inline_size  (numeric)
    // ==================================================================

    #[test]
    fn auto_block_inline_size_subtracts_the_full_horizontal_box_model() {
        let cb = size(800.0, 600.0);
        // margin 10 + border 2 + padding 5, on both sides = 34 total.
        assert_eq!(auto_block_inline_size(&cb, &props(10.0, 2.0, 5.0)), 766.0);
        assert_eq!(auto_block_inline_size(&cb, &zero_props()), 800.0);
    }

    #[test]
    fn auto_block_inline_size_floors_at_zero_when_the_box_model_exceeds_the_cb() {
        let cb = size(10.0, 600.0);
        assert_eq!(auto_block_inline_size(&cb, &props(100.0, 50.0, 25.0)), 0.0);
        // A zero-width containing block is exactly the boundary case.
        assert_eq!(auto_block_inline_size(&size(0.0, 0.0), &zero_props()), 0.0);
        // A negative containing block never yields a negative inline size.
        assert_eq!(
            auto_block_inline_size(&size(-800.0, 0.0), &zero_props()),
            0.0
        );
    }

    #[test]
    fn auto_block_inline_size_never_returns_nan() {
        let cases = [
            (size(f32::NAN, 0.0), zero_props()),
            (size(f32::INFINITY, 0.0), props(f32::INFINITY, 0.0, 0.0)),
            (size(f32::NEG_INFINITY, 0.0), zero_props()),
            (size(0.0, 0.0), props(f32::NAN, 0.0, 0.0)),
        ];
        for (cb, bp) in cases {
            let r = auto_block_inline_size(&cb, &bp);
            assert!(!r.is_nan(), "NaN escaped for cb.width={}", cb.width);
            assert_eq!(r, 0.0);
        }
    }

    #[test]
    fn an_auto_width_answers_each_constraint_kind_with_its_own_contribution() {
        // Definite stretches; a MIN-content pass gets the min-content
        // contribution and a MAX-content pass the max-content one. The
        // pre-typed helper could only say "not finite" and answered
        // max-content for both — wrong for every min-content measurement.
        let bp = props(10.0, 2.0, 5.0);
        assert_eq!(
            auto_inline_size_for(Text3AvailableSpace::Definite(800.0), &bp, 120.0, 420.0),
            766.0,
            "800 - (10+2+5)*2, exactly as the untyped stretch-fit did"
        );
        assert_eq!(
            auto_inline_size_for(Text3AvailableSpace::MinContent, &bp, 120.0, 420.0),
            120.0,
        );
        assert_eq!(
            auto_inline_size_for(Text3AvailableSpace::MaxContent, &bp, 120.0, 420.0),
            420.0,
        );
    }

    #[test]
    fn auto_inline_size_is_finite_for_every_constraint_and_intrinsic() {
        // Including unmeasured (NaN/negative) intrinsics — a zero-width box is
        // recoverable, a non-finite one poisons the display list, the clip and
        // the scroll clamp.
        let kinds = [
            Text3AvailableSpace::Definite(800.0),
            Text3AvailableSpace::Definite(-800.0),
            Text3AvailableSpace::MinContent,
            Text3AvailableSpace::MaxContent,
        ];
        for cbw in kinds {
            for c in [420.0, 0.0, -1.0, f32::NAN] {
                let r = auto_inline_size_for(cbw, &props(1.0, 1.0, 1.0), c, c);
                assert!(r.is_finite(), "{cbw:?} content={c} produced {r}");
                assert!(r >= 0.0, "{cbw:?} content={c} produced {r}");
            }
        }
    }

    #[test]
    fn shrink_to_fit_available_width_clamps_to_the_right_contribution() {
        // min(max(pref_min, available), preferred): 0 under min-content pins
        // the minimum, MAX under max-content pins the preferred — and the MAX
        // can never escape because every caller clamps with `.min(preferred)`.
        let bp = props(10.0, 2.0, 5.0);
        assert_eq!(
            shrink_to_fit_available_width(Text3AvailableSpace::Definite(800.0), &bp),
            766.0
        );
        assert_eq!(
            shrink_to_fit_available_width(Text3AvailableSpace::MinContent, &bp),
            0.0
        );
        assert_eq!(
            shrink_to_fit_available_width(Text3AvailableSpace::MaxContent, &bp),
            f32::MAX
        );
    }

    #[test]
    fn auto_block_inline_size_saturates_rather_than_overflowing() {
        // f32::MAX minus finite edges stays finite; +inf CB stays +inf.
        let r = auto_block_inline_size(&size(f32::MAX, 0.0), &props(1.0, 1.0, 1.0));
        assert!(r.is_finite() && r > 0.0);
        let r = auto_block_inline_size(&size(f32::INFINITY, 0.0), &props(1.0, 1.0, 1.0));
        assert!(r.is_infinite() && r.is_sign_positive());
    }

    // ==================================================================
    // compute_dirty_ancestor_closure  (other)
    // ==================================================================

    /// 0 → 1 → 2 (2's parent is 1, 1's parent is 0).
    fn chain_tree() -> LayoutTree {
        let bp = zero_props();
        tree_of(
            vec![
                hot(None, BLOCK, &bp),
                hot(Some(0), BLOCK, &bp),
                hot(Some(1), BLOCK, &bp),
            ],
            &[vec![1], vec![2], vec![]],
        )
    }

    #[test]
    fn dirty_closure_of_an_empty_set_is_empty() {
        let tree = chain_tree();
        let closure = compute_dirty_ancestor_closure(&tree, &BTreeSet::new());
        assert!(closure.is_empty());
    }

    #[test]
    fn dirty_closure_of_a_leaf_contains_every_ancestor_up_to_the_root() {
        let tree = chain_tree();
        let dirty: BTreeSet<usize> = [2].into_iter().collect();
        let closure = compute_dirty_ancestor_closure(&tree, &dirty);
        assert_eq!(closure, [0, 1, 2].into_iter().collect::<HashSet<usize>>());
    }

    #[test]
    fn dirty_closure_tolerates_out_of_range_dirty_indices() {
        let tree = chain_tree();
        let dirty: BTreeSet<usize> = [usize::MAX, 999, 2].into_iter().collect();
        let closure = compute_dirty_ancestor_closure(&tree, &dirty);
        // The bogus ids are inserted (they have no parent to walk), the real
        // one still drags in its ancestors. No panic, no index arithmetic.
        assert!(closure.contains(&usize::MAX) && closure.contains(&999));
        assert!(closure.contains(&0) && closure.contains(&1) && closure.contains(&2));
    }

    #[test]
    fn dirty_closure_terminates_on_a_cyclic_parent_chain() {
        // A malformed tree (0's parent is 1, 1's parent is 0) must not spin
        // forever: the `insert` returning false breaks the walk.
        let bp = zero_props();
        let tree = tree_of(
            vec![hot(Some(1), BLOCK, &bp), hot(Some(0), BLOCK, &bp)],
            &[vec![], vec![]],
        );
        let dirty: BTreeSet<usize> = [0].into_iter().collect();
        let closure = compute_dirty_ancestor_closure(&tree, &dirty);
        assert_eq!(closure, [0, 1].into_iter().collect::<HashSet<usize>>());
    }

    #[test]
    fn dirty_closure_terminates_on_a_self_parenting_node() {
        let bp = zero_props();
        let tree = tree_of(vec![hot(Some(0), BLOCK, &bp)], &[vec![]]);
        let dirty: BTreeSet<usize> = [0].into_iter().collect();
        let closure = compute_dirty_ancestor_closure(&tree, &dirty);
        assert_eq!(closure, [0].into_iter().collect::<HashSet<usize>>());
    }

    // ==================================================================
    // IntrinsicSizeCalculator::new  (constructor)
    // ==================================================================

    #[test]
    fn intrinsic_size_calculator_new_starts_without_a_dirty_closure() {
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);
        assert!(
            calc.dirty_closure.is_none(),
            "a fresh calculator must not skip any node"
        );
        assert_eq!(calc.ctx.viewport_size, VIEWPORT, "ctx is threaded through");
    }

    // ==================================================================
    // calculate_intrinsic_recursive / calculate_node_intrinsic_sizes
    // ==================================================================

    #[test]
    fn calculate_intrinsic_recursive_rejects_an_out_of_range_node_index() {
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let mut calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);
        let mut tree = chain_tree();

        for bogus in [3, 999, usize::MAX] {
            let r = calc.calculate_intrinsic_recursive(&mut tree, bogus, false);
            assert!(
                matches!(r, Err(LayoutError::InvalidTree)),
                "index {bogus} must be rejected, not panic"
            );
        }
    }

    #[test]
    fn calculate_node_intrinsic_sizes_rejects_an_out_of_range_node_index() {
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let mut calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);
        let tree = chain_tree();
        let r = calc.calculate_node_intrinsic_sizes(&tree, usize::MAX, &[]);
        assert!(matches!(r, Err(LayoutError::InvalidTree)));
    }

    #[test]
    fn calculate_intrinsic_recursive_skips_stray_child_indices_instead_of_aborting() {
        // Reconcile can mis-list a child index that has no node (the g52 case).
        // The whole pass must survive it, not abort with InvalidTree.
        let bp = zero_props();
        let mut tree = tree_of(
            vec![hot(None, BLOCK, &bp), hot(Some(0), BLOCK, &bp)],
            &[vec![1, 4242], vec![]],
        );
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let mut calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let r = calc.calculate_intrinsic_recursive(&mut tree, 0, false);
        let sizes = r.expect("a stray child index must be skipped, not fatal");
        assert!(sizes.min_content_width.is_finite());
        assert!(tree
            .warm(LayoutNodeId::new(0))
            .and_then(|w| w.intrinsic_sizes)
            .is_some());
    }

    #[test]
    fn calculate_intrinsic_recursive_reuses_the_cache_for_nodes_outside_the_dirty_closure() {
        let mut tree = chain_tree();
        let cached = isz(11.0, 22.0, 33.0, 44.0);
        tree.warm_mut(LayoutNodeId::new(0))
            .expect("root warm slot")
            .intrinsic_sizes = Some(cached);

        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let mut calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);
        // An empty closure means "nothing is dirty" — the cached value wins
        // and the descent is skipped entirely.
        calc.dirty_closure = Some(DirtyAncestors::default());

        let sizes = calc
            .calculate_intrinsic_recursive(&mut tree, 0, false)
            .expect("cached path");
        assert_eq!(sizes.min_content_width, 11.0);
        assert_eq!(sizes.max_content_width, 22.0);
        assert_eq!(sizes.min_content_height, 33.0);
        assert_eq!(sizes.max_content_height, 44.0);
        // Children were never visited, so their warm slots stay empty.
        assert!(tree
            .warm(LayoutNodeId::new(1))
            .and_then(|w| w.intrinsic_sizes)
            .is_none());
    }

    // ==================================================================
    // calculate_block_intrinsic_sizes  (numeric)
    // ==================================================================

    /// root(0) with `n` block children, no box-model extras.
    fn block_parent_with_children(n: usize) -> LayoutTree {
        parent_with_children(BLOCK, n)
    }

    /// root(0) establishing `fc`, with `n` childless block children.
    fn parent_with_children(fc: FormattingContext, n: usize) -> LayoutTree {
        let bp = zero_props();
        let mut nodes = vec![hot(None, fc, &bp)];
        let mut kids = Vec::new();
        for i in 0..n {
            nodes.push(hot(Some(0), BLOCK, &bp));
            kids.push(i + 1);
        }
        let mut child_lists = vec![kids];
        child_lists.resize(n + 1, Vec::new());
        tree_of(nodes, &child_lists)
    }

    #[test]
    fn block_intrinsic_sizes_take_the_max_width_and_the_sum_of_heights() {
        let tree = block_parent_with_children(2);
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let children = [
            (1usize, isz(10.0, 20.0, 5.0, 6.0)),
            (2usize, isz(30.0, 40.0, 7.0, 8.0)),
        ];
        let r = calc
            .calculate_block_intrinsic_sizes(&tree, 0, &children)
            .expect("valid tree");
        assert_eq!(r.min_content_width, 30.0, "cross axis = widest child");
        assert_eq!(r.max_content_width, 40.0);
        assert_eq!(r.min_content_height, 14.0, "main axis = stacked heights");
        assert_eq!(r.max_content_height, 14.0);
    }

    #[test]
    fn block_intrinsic_sizes_ignore_children_missing_from_the_intrinsics_slice() {
        let tree = block_parent_with_children(2);
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let r = calc
            .calculate_block_intrinsic_sizes(&tree, 0, &[])
            .expect("valid tree");
        assert_eq!(r.min_content_width, 0.0);
        assert_eq!(r.max_content_width, 0.0);
        assert_eq!(r.min_content_height, 0.0);
        assert_eq!(r.max_content_height, 0.0);
    }

    #[test]
    fn block_intrinsic_sizes_saturate_to_infinity_instead_of_overflowing() {
        let tree = block_parent_with_children(2);
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let huge = isz(f32::MAX, f32::MAX, f32::MAX, f32::MAX);
        let children = [(1usize, huge), (2usize, huge)];
        let r = calc
            .calculate_block_intrinsic_sizes(&tree, 0, &children)
            .expect("valid tree");
        // MAX + MAX overflows the f32 range: +inf, not a wrap, not a panic.
        assert!(r.min_content_height.is_infinite() && r.min_content_height.is_sign_positive());
        assert_eq!(r.max_content_width, f32::MAX, "cross axis only takes a max");
    }

    #[test]
    fn block_intrinsic_sizes_sanitize_nan_on_the_cross_axis() {
        let tree = block_parent_with_children(1);
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let nan = isz(f32::NAN, f32::NAN, f32::NAN, f32::NAN);
        let r = calc
            .calculate_block_intrinsic_sizes(&tree, 0, &[(1usize, nan)])
            .expect("valid tree");
        // The cross axis goes through `f32::max`, which drops NaN — so a NaN
        // child cannot poison the parent's width. The main axis is a sum, but
        // it ends in `max(blocks, marker)` (a list item is as tall as the
        // taller of its blocks and a marker riding no line, FIX9 1.4), and
        // that `f32::max` drops the NaN as well: a NaN child poisons neither
        // axis.
        assert!(!r.min_content_width.is_nan() && r.min_content_width == 0.0);
        assert!(!r.max_content_width.is_nan() && r.max_content_width == 0.0);
        assert!(!r.min_content_height.is_nan() && r.min_content_height == 0.0);
        assert!(!r.max_content_height.is_nan() && r.max_content_height == 0.0);
    }

    #[test]
    fn block_intrinsic_sizes_reject_an_out_of_range_node_index() {
        let tree = block_parent_with_children(1);
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);
        let r = calc.calculate_block_intrinsic_sizes(&tree, usize::MAX, &[]);
        assert!(matches!(r, Err(LayoutError::InvalidTree)));
    }

    // ==================================================================
    // calculate_flex_intrinsic_sizes  (numeric)
    // ==================================================================

    fn flex_parent_with_children(n: usize) -> LayoutTree {
        parent_with_children(FormattingContext::Flex, n)
    }

    #[test]
    fn flex_row_intrinsic_sizes_sum_the_main_axis_and_max_the_cross_axis() {
        let tree = flex_parent_with_children(2);
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let children = [
            (1usize, isz(10.0, 20.0, 5.0, 6.0)),
            (2usize, isz(30.0, 40.0, 7.0, 8.0)),
        ];
        let r = calc
            .calculate_flex_intrinsic_sizes(&tree, 0, &children)
            .expect("valid tree");
        // No DOM node → default flex-direction: row, default flex-wrap: nowrap
        // → single line → min-content main = SUM of item min-contents.
        assert_eq!(r.min_content_width, 40.0);
        assert_eq!(r.max_content_width, 60.0);
        assert_eq!(r.min_content_height, 7.0);
        assert_eq!(r.max_content_height, 8.0);
    }

    #[test]
    fn flex_intrinsic_sizes_are_zero_when_no_child_intrinsics_are_supplied() {
        let tree = flex_parent_with_children(3);
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let r = calc
            .calculate_flex_intrinsic_sizes(&tree, 0, &[])
            .expect("valid tree");
        assert_eq!(r.min_content_width, 0.0);
        assert_eq!(r.max_content_width, 0.0);
        assert_eq!(r.min_content_height, 0.0);
        assert_eq!(r.max_content_height, 0.0);
    }

    #[test]
    fn flex_intrinsic_sizes_saturate_on_a_summing_overflow() {
        let tree = flex_parent_with_children(2);
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let huge = isz(f32::MAX, f32::MAX, 1.0, 2.0);
        let children = [(1usize, huge), (2usize, huge)];
        let r = calc
            .calculate_flex_intrinsic_sizes(&tree, 0, &children)
            .expect("valid tree");
        assert!(r.min_content_width.is_infinite() && r.min_content_width.is_sign_positive());
        assert!(r.max_content_width.is_infinite() && r.max_content_width.is_sign_positive());
        // The cross axis only takes maxima, so it stays finite.
        assert_eq!(r.max_content_height, 2.0);
    }

    #[test]
    fn flex_intrinsic_sizes_reject_an_out_of_range_node_index() {
        let tree = flex_parent_with_children(1);
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);
        let r = calc.calculate_flex_intrinsic_sizes(&tree, usize::MAX, &[]);
        assert!(matches!(r, Err(LayoutError::InvalidTree)));
    }

    // ==================================================================
    // calculate_table_intrinsic_sizes  (numeric)
    // ==================================================================

    /// table(0) > row(1) > [cell(2), cell(3)]
    fn table_tree() -> LayoutTree {
        let bp = zero_props();
        tree_of(
            vec![
                hot(None, FormattingContext::Table, &bp),
                hot(Some(0), FormattingContext::TableRow, &bp),
                hot(Some(1), FormattingContext::TableCell, &bp),
                hot(Some(1), FormattingContext::TableCell, &bp),
            ],
            &[vec![1], vec![2, 3], vec![], vec![]],
        )
    }

    #[test]
    fn table_intrinsic_sizes_sum_columns_and_stack_row_heights() {
        let tree = table_tree();
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let mut calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        // Cell intrinsics keyed by the *cell* indices (the aggregation path).
        let cells = [
            (2usize, isz(30.0, 50.0, 10.0, 20.0)),
            (3usize, isz(40.0, 60.0, 10.0, 15.0)),
        ];
        let r = calc.calculate_table_intrinsic_sizes(&tree, 0, &cells);
        assert_eq!(r.min_content_width, 70.0, "sum of per-column minima");
        assert_eq!(r.max_content_width, 110.0, "sum of per-column maxima");
        assert_eq!(r.min_content_height, 20.0, "row height = tallest cell");
        assert_eq!(r.max_content_height, 20.0);
    }

    #[test]
    fn table_intrinsic_sizes_are_zero_when_cells_carry_no_measurable_content() {
        // The real caller passes the table's *direct* children (rows), so cell
        // lookups miss and each cell is re-measured through the IFC path. With
        // anonymous (DOM-less) cells there is nothing to measure → all zeros.
        let tree = table_tree();
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let mut calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let rows = [(1usize, isz(1.0, 2.0, 3.0, 4.0))];
        let r = calc.calculate_table_intrinsic_sizes(&tree, 0, &rows);
        assert_eq!(r.min_content_width, 0.0);
        assert_eq!(r.max_content_width, 0.0);
        assert_eq!(r.max_content_height, 0.0);
    }

    #[test]
    fn table_intrinsic_sizes_of_a_table_without_rows_are_zero() {
        // A `FormattingContext::Table` whose children are neither rows nor row
        // groups must not panic — it simply aggregates nothing.
        let bp = zero_props();
        let tree = tree_of(
            vec![
                hot(None, FormattingContext::Table, &bp),
                hot(Some(0), BLOCK, &bp),
            ],
            &[vec![1], vec![]],
        );
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let mut calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let r =
            calc.calculate_table_intrinsic_sizes(&tree, 0, &[(1usize, isz(9.0, 9.0, 9.0, 9.0))]);
        assert_eq!(r.min_content_width, 0.0);
        assert_eq!(r.max_content_width, 0.0);
        assert_eq!(r.min_content_height, 0.0);
    }

    #[test]
    fn table_intrinsic_sizes_saturate_on_extreme_cell_widths() {
        let tree = table_tree();
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let mut calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        let huge = isz(f32::MAX, f32::MAX, 1.0, 1.0);
        let cells = [(2usize, huge), (3usize, huge)];
        let r = calc.calculate_table_intrinsic_sizes(&tree, 0, &cells);
        assert!(r.min_content_width.is_infinite() && r.min_content_width.is_sign_positive());
        assert!(r.max_content_width.is_infinite() && r.max_content_width.is_sign_positive());
        assert_eq!(r.max_content_height, 1.0);
    }

    #[test]
    fn table_intrinsic_sizes_with_an_out_of_range_index_are_zero() {
        let tree = table_tree();
        let mut env = Env::new(styled(Dom::create_body(), ""));
        let mut ctx = env.ctx();
        let mut text_cache = LayoutCache::new();
        let mut calc = IntrinsicSizeCalculator::new(&mut ctx, &mut text_cache);

        // `tree.children(usize::MAX)` must yield an empty slice, not panic.
        let r = calc.calculate_table_intrinsic_sizes(&tree, usize::MAX, &[]);
        assert_eq!(r.min_content_width, 0.0);
        assert_eq!(r.max_content_height, 0.0);
    }

    // ==================================================================
    // calculate_intrinsic_sizes (phase 2a entry point)
    // ==================================================================

    /// `body(0) > .flex(1) > .a(2)` — deliberately text-free, so the whole
    /// intrinsic pass runs without ever entering text shaping. `.flex` is a
    /// shrink-to-fit context, so Fix C does not short-circuit the subtree.
    fn flex_dom() -> StyledDom {
        styled(
            Dom::create_body().with_child(div_class("flex").with_child(div_class("a"))),
            ".flex { display: flex; } .a { display: block; min-width: 120px; min-height: 30px; }",
        )
    }

    #[test]
    fn calculate_intrinsic_sizes_is_a_no_op_when_nothing_is_dirty() {
        let mut env = Env::new(flex_dom());
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("layout tree");
        let mut text_cache = LayoutCache::new();

        calculate_intrinsic_sizes(&mut ctx, &mut tree, &mut text_cache, &BTreeSet::new())
            .expect("empty dirty set returns early");
        assert!(
            tree.warm.iter().all(|w| w.intrinsic_sizes.is_none()),
            "an empty dirty set must not compute anything"
        );
    }

    #[test]
    fn calculate_intrinsic_sizes_applies_the_min_width_floor_bottom_up() {
        let mut env = Env::new(flex_dom());
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("layout tree");
        let mut text_cache = LayoutCache::new();
        let dirty: BTreeSet<usize> = (0..tree.nodes.len()).collect();

        calculate_intrinsic_sizes(&mut ctx, &mut tree, &mut text_cache, &dirty).expect("sizing");

        // `.a` is an empty block: its content intrinsic is 0, but `min-width`
        // / `min-height` are <length>s, so they floor both min- and
        // max-content (+spec:min-max-sizing:970fef).
        let a = layout_index(&tree, NodeId::new(2));
        let a_sizes = tree
            .warm(LayoutNodeId::new(a))
            .and_then(|w| w.intrinsic_sizes)
            .expect("`.a` was measured");
        assert_eq!(a_sizes.min_content_width, 120.0);
        assert_eq!(a_sizes.max_content_width, 120.0);
        assert_eq!(a_sizes.min_content_height, 30.0);
        assert_eq!(a_sizes.max_content_height, 30.0);

        // The flex container aggregates its single item on both axes.
        let f = layout_index(&tree, NodeId::new(1));
        let f_sizes = tree
            .warm(LayoutNodeId::new(f))
            .and_then(|w| w.intrinsic_sizes)
            .expect("`.flex` was measured");
        assert_eq!(f_sizes.min_content_width, 120.0);
        assert_eq!(f_sizes.max_content_width, 120.0);
        assert_eq!(f_sizes.max_content_height, 30.0);
    }

    #[test]
    fn calculate_intrinsic_sizes_tolerates_bogus_dirty_node_indices() {
        let mut env = Env::new(flex_dom());
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("layout tree");
        let mut text_cache = LayoutCache::new();
        // Dirty ids that no longer exist (a stale dirty set after a DOM shrink)
        // must not index out of bounds nor abort the pass.
        let dirty: BTreeSet<usize> = [0, 999, usize::MAX].into_iter().collect();

        calculate_intrinsic_sizes(&mut ctx, &mut tree, &mut text_cache, &dirty)
            .expect("stale dirty ids must be ignored, not fatal");
        let root = tree
            .warm(LayoutNodeId::new(tree.root))
            .and_then(|w| w.intrinsic_sizes);
        assert!(root.is_some(), "the root is still measured");
    }

    #[test]
    fn calculate_intrinsic_sizes_is_idempotent_across_repeated_passes() {
        let mut env = Env::new(flex_dom());
        let mut ctx = env.ctx();
        let mut tree = generate_layout_tree(&mut ctx).expect("layout tree");
        let mut text_cache = LayoutCache::new();
        let dirty: BTreeSet<usize> = (0..tree.nodes.len()).collect();

        calculate_intrinsic_sizes(&mut ctx, &mut tree, &mut text_cache, &dirty).expect("pass 1");
        let a = layout_index(&tree, NodeId::new(2));
        let first = tree
            .warm(LayoutNodeId::new(a))
            .and_then(|w| w.intrinsic_sizes)
            .expect("measured");

        calculate_intrinsic_sizes(&mut ctx, &mut tree, &mut text_cache, &dirty).expect("pass 2");
        let second = tree
            .warm(LayoutNodeId::new(a))
            .and_then(|w| w.intrinsic_sizes)
            .expect("measured");

        assert_eq!(first.min_content_width, second.min_content_width);
        assert_eq!(first.max_content_width, second.max_content_width);
        assert_eq!(first.min_content_height, second.min_content_height);
        assert_eq!(first.max_content_height, second.max_content_height);
    }

    // ==================================================================
    // collect_inline_content / collect_inline_content_recursive
    // ==================================================================

    fn text_dom(text: &str) -> StyledDom {
        styled(
            Dom::create_body().with_child(div_class("p").with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper(text),
            )),
            ".p { display: block; }",
        )
    }

    fn collected_text(items: &[InlineContent]) -> String {
        items
            .iter()
            .filter_map(|item| match item {
                InlineContent::Text(run) => Some(String::from(&*run.text)),
                _ => None,
            })
            .collect()
    }

    /// The layout node the IFC sizer measures the text through: the text node's
    /// own layout node when reconcile produced one, otherwise the enclosing
    /// block (whose DOM-children scan then picks the text up). Both routes must
    /// surface the same characters — which is exactly the invariant under test.
    fn text_ifc_index(tree: &LayoutTree, text_dom: NodeId, block_dom: NodeId) -> usize {
        tree.dom_to_layout
            .get(&text_dom)
            .and_then(|v| v.first())
            .copied()
            .unwrap_or_else(|| LayoutNodeId::new(layout_index(tree, block_dom)))
            .index()
    }

    #[test]
    fn collect_inline_content_gathers_the_text_of_an_ifc_root() {
        let mut env = Env::new(text_dom("hello world"));
        let mut ctx = env.ctx();
        let tree = generate_layout_tree(&mut ctx).expect("layout tree");
        let idx = text_ifc_index(&tree, NodeId::new(2), NodeId::new(1));

        let items = collect_inline_content(&mut ctx, &tree, idx).expect("collect");
        assert!(!items.is_empty(), "the IFC root must see its text");
        assert!(collected_text(&items).contains("hello"));
    }

    #[test]
    fn collect_inline_content_preserves_unicode_verbatim() {
        // Combining marks, an RTL run, an emoji ZWJ sequence — none of this may
        // be truncated, re-encoded, or split mid-scalar.
        let needle = "e\u{301}llo مرحبا 👨\u{200d}👩\u{200d}👧";
        let mut env = Env::new(text_dom(needle));
        let mut ctx = env.ctx();
        let tree = generate_layout_tree(&mut ctx).expect("layout tree");
        let idx = text_ifc_index(&tree, NodeId::new(2), NodeId::new(1));

        let items = collect_inline_content(&mut ctx, &tree, idx).expect("collect");
        let text = collected_text(&items);
        assert!(text.contains('\u{301}'), "combining acute survived");
        assert!(text.contains("مرحبا"), "RTL run survived");
        assert!(
            text.contains("👨\u{200d}👩\u{200d}👧"),
            "ZWJ sequence survived"
        );
    }

    #[test]
    fn collect_inline_content_handles_whitespace_only_and_very_long_text() {
        for text in [" \n\t".to_string(), "x".repeat(20_000)] {
            let mut env = Env::new(text_dom(&text));
            let mut ctx = env.ctx();
            let tree = generate_layout_tree(&mut ctx).expect("layout tree");
            let idx = text_ifc_index(&tree, NodeId::new(2), NodeId::new(1));
            let items = collect_inline_content(&mut ctx, &tree, idx)
                .expect("degenerate text must still collect");
            // The DOM-children scan and the layout-children walk must not BOTH
            // pick the run up (that double-count made inline-blocks 2× too wide).
            assert!(
                collected_text(&items).len() <= text.len(),
                "the same text run was collected more than once"
            );
        }
    }

    #[test]
    fn collect_inline_content_rejects_an_out_of_range_root_index() {
        let mut env = Env::new(text_dom("hello"));
        let mut ctx = env.ctx();
        let tree = generate_layout_tree(&mut ctx).expect("layout tree");

        for bogus in [tree.nodes.len(), 999, usize::MAX] {
            let r = collect_inline_content(&mut ctx, &tree, bogus);
            assert!(
                matches!(r, Err(LayoutError::InvalidTree)),
                "index {bogus} must be rejected, not panic"
            );
        }
    }

    #[test]
    fn collect_inline_content_of_a_text_free_subtree_is_empty() {
        let mut env = Env::new(flex_dom());
        let mut ctx = env.ctx();
        let tree = generate_layout_tree(&mut ctx).expect("layout tree");
        let a = layout_index(&tree, NodeId::new(2));

        let items = collect_inline_content(&mut ctx, &tree, a).expect("collect");
        assert!(
            collected_text(&items).is_empty(),
            "a childless block has no inline text"
        );
    }

    // ==================================================================
    // subtree_contains_text  (other)
    // ==================================================================

    #[test]
    fn subtree_contains_text_sees_the_node_itself_and_its_descendants() {
        let dom = text_dom("hi");
        // body(0) > .p(1) > text(2)
        assert!(
            subtree_contains_text(&dom, NodeId::new(2)),
            "the text node itself"
        );
        assert!(subtree_contains_text(&dom, NodeId::new(1)), "its parent");
        assert!(subtree_contains_text(&dom, NodeId::new(0)), "the root");
    }

    #[test]
    fn subtree_contains_text_is_false_for_a_text_free_subtree() {
        let dom = styled(
            Dom::create_body().with_child(div_class("a").with_child(div_class("b"))),
            "",
        );
        assert!(!subtree_contains_text(&dom, NodeId::new(0)));
        assert!(!subtree_contains_text(&dom, NodeId::new(1)));
        assert!(!subtree_contains_text(&dom, NodeId::new(2)));
    }

    #[test]
    fn subtree_contains_text_walks_a_deeply_nested_subtree() {
        // The recursion is unbounded in depth — 200 levels must not blow up.
        const DEPTH: usize = 200;
        let mut inner = Dom::create_div().with_child(
            Dom::create_text_do_not_use_without_block_level_wrapper("deep"),
        );
        for _ in 0..DEPTH {
            inner = Dom::create_div().with_child(inner);
        }
        let dom = styled(Dom::create_body().with_child(inner), "");
        assert!(subtree_contains_text(&dom, NodeId::new(0)));

        let mut empty = Dom::create_div();
        for _ in 0..DEPTH {
            empty = Dom::create_div().with_child(empty);
        }
        let dom = styled(Dom::create_body().with_child(empty), "");
        assert!(!subtree_contains_text(&dom, NodeId::new(0)));
    }

    // ==================================================================
    // extract_text_from_node  (other)
    // ==================================================================

    #[test]
    fn extract_text_from_node_round_trips_the_string_as_the_input_rule_reads_it() {
        for needle in [
            "hello world",
            " \n\t",
            "e\u{301}llo مرحبا 👨\u{200d}👩\u{200d}👧",
            "line1\nline2\r\n\u{0}nul",
        ] {
            let dom = text_dom(needle);
            // The DOM holds a text as the input rule reads it (CR LF as LF, NUL as
            // U+FFFD); nothing else of it may change.
            assert_eq!(
                extract_text_from_node(&dom, NodeId::new(2)).as_deref(),
                Some(&*azul_css::input_chars::normalize_input_text(needle)),
                "text must survive the DOM round-trip as the input rule reads it"
            );
        }
    }

    #[test]
    fn extract_text_from_node_is_none_for_non_text_nodes() {
        let dom = text_dom("hello");
        assert_eq!(extract_text_from_node(&dom, NodeId::new(0)), None, "body");
        assert_eq!(extract_text_from_node(&dom, NodeId::new(1)), None, "div");
    }

    #[test]
    fn extract_text_from_node_handles_a_very_long_string() {
        let long = "ü".repeat(50_000);
        let dom = text_dom(&long);
        let got = extract_text_from_node(&dom, NodeId::new(2)).expect("text node");
        assert_eq!(got.chars().count(), 50_000);
        assert_eq!(got, long);
    }

    // ==================================================================
    // calculate_used_size_for_node  (numeric)
    // ==================================================================

    /// One classed div per constraint case; DOM ids follow pre-order.
    ///  body(0), .plain(1), .pct(2), .clamped(3), .maxed(4), .pctmin(5),
    ///  .bbox(6), .autoblock(7), .vwmin(8), .em(9), .hclamped(10), .row10(11)
    fn constraints_dom() -> StyledDom {
        styled(
            Dom::create_body()
                .with_child(div_class("plain"))
                .with_child(div_class("pct"))
                .with_child(div_class("clamped"))
                .with_child(div_class("maxed"))
                .with_child(div_class("pctmin"))
                .with_child(div_class("bbox"))
                .with_child(div_class("autoblock"))
                .with_child(div_class("vwmin"))
                .with_child(div_class("em"))
                .with_child(div_class("hclamped"))
                .with_child(div_class("row10")),
            "
            .plain     { display: block; width: 50px; height: 20px; }
            .pct       { display: block; width: 50%; height: 25%; }
            .clamped   { display: block; width: 300px; min-width: 200px; max-width: 100px; }
            .maxed     { display: block; width: 300px; max-width: 100px; }
            .pctmin    { display: block; min-width: 50%; }
            .bbox      { display: block; width: 5px; height: 5px; box-sizing: border-box; }
            .autoblock { display: block; }
            .vwmin     { display: block; width: 300px; min-width: 10vw; }
            .em        { display: block; font-size: 20px; min-width: 3em; }
            .hclamped  { display: block; height: 300px; min-height: 200px; max-height: 100px; }
            .row10     { display: block; min-width: 200px; max-height: 50px; }
            ",
        )
    }

    const PLAIN: NodeId = NodeId::new(1);
    const PCT: NodeId = NodeId::new(2);
    const CLAMPED: NodeId = NodeId::new(3);
    const MAXED: NodeId = NodeId::new(4);
    const PCTMIN: NodeId = NodeId::new(5);
    const BBOX: NodeId = NodeId::new(6);
    const AUTOBLOCK: NodeId = NodeId::new(7);
    const VWMIN: NodeId = NodeId::new(8);
    const EM: NodeId = NodeId::new(9);
    const HCLAMPED: NodeId = NodeId::new(10);
    const ROW10: NodeId = NodeId::new(11);

    fn node_state(dom: &StyledDom, id: NodeId) -> StyledNodeState {
        dom.styled_nodes.as_container()[id].styled_node_state
    }

    fn used_size(dom: &StyledDom, id: NodeId, cb: LogicalSize, bp: &BoxProps) -> LogicalSize {
        // Legacy-shaped entry: adopt the flattened size the way migration call
        // sites do (non-finite axis -> max-content).
        let cb = crate::solver3::geometry::ContainingBlock::from_flattened(cb);
        calculate_used_size_for_node(dom, Some(id), &cb, IntrinsicSizes::default(), bp, &VIEWPORT)
            .expect("used size")
    }

    fn used_size_typed(
        dom: &StyledDom,
        id: NodeId,
        cb: crate::solver3::geometry::ContainingBlock,
        bp: &BoxProps,
    ) -> LogicalSize {
        calculate_used_size_for_node(dom, Some(id), &cb, IntrinsicSizes::default(), bp, &VIEWPORT)
            .expect("used size")
    }

    #[test]
    fn used_size_of_an_anonymous_box_fills_the_cb_inline_and_uses_content_height() {
        let dom = constraints_dom();
        let cb = size(800.0, 600.0);
        let bp = zero_props();

        let tcb = crate::solver3::geometry::ContainingBlock::from_flattened(cb);
        let r = calculate_used_size_for_node(
            &dom,
            None,
            &tcb,
            isz(0.0, 0.0, 0.0, 42.0),
            &bp,
            &VIEWPORT,
        )
        .expect("anonymous box");
        assert_eq!(r.width, 800.0);
        assert_eq!(r.height, 42.0);

        // A non-positive content height means "auto" — resolved later from the
        // laid-out children, so 0.0 (not the negative value) is stored now.
        let r = calculate_used_size_for_node(
            &dom,
            None,
            &tcb,
            isz(0.0, 0.0, 0.0, -5.0),
            &bp,
            &VIEWPORT,
        )
        .expect("anonymous box");
        assert_eq!(r.height, 0.0);
    }

    #[test]
    fn used_size_resolves_absolute_lengths_and_adds_the_content_box_extras() {
        let dom = constraints_dom();
        let cb = size(800.0, 600.0);

        let r = used_size(&dom, PLAIN, cb, &zero_props());
        assert_eq!(r.width, 50.0);
        assert_eq!(r.height, 20.0);

        // content-box (default): padding + border grow the border box.
        let r = used_size(&dom, PLAIN, cb, &props(0.0, 2.0, 10.0));
        assert_eq!(r.width, 50.0 + 2.0 * (2.0 + 10.0));
        assert_eq!(r.height, 20.0 + 2.0 * (2.0 + 10.0));
    }

    #[test]
    fn used_size_resolves_percentages_against_the_physical_containing_block() {
        let dom = constraints_dom();
        let r = used_size(&dom, PCT, size(800.0, 600.0), &zero_props());
        assert_eq!(r.width, 400.0, "50% of the CB width");
        assert_eq!(r.height, 150.0, "25% of the CB height");
    }

    #[test]
    fn used_size_percentages_against_degenerate_containing_blocks_never_produce_nan() {
        let dom = constraints_dom();
        let bp = zero_props();
        for cb in [
            size(f32::NAN, f32::NAN),
            size(-800.0, -600.0),
            size(0.0, 0.0),
            size(f32::NEG_INFINITY, f32::NEG_INFINITY),
        ] {
            let r = used_size(&dom, PCT, cb, &bp);
            assert!(!r.width.is_nan() && !r.height.is_nan(), "NaN for cb={cb:?}");
            assert!(
                r.width >= 0.0 && r.height >= 0.0,
                "negative size for cb={cb:?}"
            );
        }
        // An infinite CB is a MEASUREMENT constraint, not a length: a
        // percentage against it behaves as auto (max-content), never as an
        // infinite used size. The earlier form of this test asserted the
        // saturation instead — a green test encoding the very bug that grew a
        // u32::MAX-wide compositor layer.
        let r = used_size(&dom, PCT, size(f32::INFINITY, f32::INFINITY), &bp);
        assert!(
            r.width.is_finite() && r.height.is_finite(),
            "percent against an indefinite CB must behave as auto, got {r:?}"
        );
    }

    #[test]
    fn an_auto_width_under_a_min_content_pass_is_its_min_content_contribution() {
        // The interim (pre-typed) fix answered max-content for EVERY
        // indefinite containing block, because `f32::INFINITY` cannot say
        // which measurement produced it. The typed axis can — and a
        // min-content pass must get the min-content contribution, or every
        // auto block reports the same number for both passes and shrink-to-fit
        // collapses to a constant.
        use crate::{solver3::geometry::ContainingBlock, text3::cache::AvailableSpace};
        let dom = constraints_dom();
        let bp = zero_props();
        let min_cb = ContainingBlock::from_axes(
            AvailableSpace::MinContent,
            AvailableSpace::MaxContent,
            size(f32::INFINITY, f32::INFINITY),
        );
        let max_cb = ContainingBlock::from_flattened(size(f32::INFINITY, f32::INFINITY));
        let intrinsic = isz(120.0, 420.0, 0.0, 30.0);
        let r_min =
            calculate_used_size_for_node(&dom, Some(AUTOBLOCK), &min_cb, intrinsic, &bp, &VIEWPORT)
                .expect("min pass");
        let r_max =
            calculate_used_size_for_node(&dom, Some(AUTOBLOCK), &max_cb, intrinsic, &bp, &VIEWPORT)
                .expect("max pass");
        assert_eq!(r_min.width, 120.0, "min-content pass -> min-content width");
        assert_eq!(r_max.width, 420.0, "max-content pass -> max-content width");
    }

    #[test]
    fn a_percent_width_under_each_measurement_pass_behaves_as_auto_of_that_kind() {
        // css-sizing-3 §5.2.1 — and with the typed axis, "behaves as auto"
        // can finally distinguish the two passes for percentages too.
        use crate::{solver3::geometry::ContainingBlock, text3::cache::AvailableSpace};
        let dom = constraints_dom();
        let bp = zero_props();
        let intrinsic = isz(120.0, 420.0, 0.0, 30.0);
        let min_cb = ContainingBlock::from_axes(
            AvailableSpace::MinContent,
            AvailableSpace::MaxContent,
            size(f32::INFINITY, f32::INFINITY),
        );
        let r = calculate_used_size_for_node(&dom, Some(PCT), &min_cb, intrinsic, &bp, &VIEWPORT)
            .expect("pct under min pass");
        assert_eq!(r.width, 120.0);
        let max_cb = ContainingBlock::from_flattened(size(f32::INFINITY, f32::INFINITY));
        let r = calculate_used_size_for_node(&dom, Some(PCT), &max_cb, intrinsic, &bp, &VIEWPORT)
            .expect("pct under max pass");
        assert_eq!(r.width, 420.0);
    }

    #[test]
    fn a_percent_min_width_cannot_reinfect_a_width_with_infinity() {
        // The main width resolution already treats an indefinite CB as auto —
        // but min/max constraints are clamped on AFTERWARDS. A percent
        // min-width resolved against the same indefinite CB used to come out
        // infinite, and `.max(min_w)` then forced the finished width back to
        // infinity. Per css-sizing-3 an unresolvable percentage minimum is
        // simply ignored.
        let dom = constraints_dom();
        let bp = zero_props();
        let r = used_size(&dom, PCTMIN, size(f32::INFINITY, f32::INFINITY), &bp);
        assert!(
            r.width.is_finite(),
            "percent min-width against an indefinite CB must be ignored, got {r:?}"
        );
    }

    #[test]
    fn every_node_shape_yields_a_finite_used_size_under_a_measurement_pass() {
        // Taffy's MinContent/MaxContent passes hand the bridge an INFINITE
        // available size on purpose, and whatever this function returns is
        // PERSISTED as the node's real used size. So for every CSS shape in
        // the fixture — plain px, percent, clamped, box-sizing, auto, vw, em —
        // the answer under that constraint must be a finite number. One
        // infinity here became an infinite clip rect, a u32::MAX-wide
        // compositor layer, and a ~900 GB allocation.
        let dom = constraints_dom();
        let bp = zero_props();
        for id in [
            PLAIN, PCT, CLAMPED, MAXED, PCTMIN, BBOX, AUTOBLOCK, VWMIN, EM, HCLAMPED, ROW10,
        ] {
            let r = used_size(&dom, id, size(f32::INFINITY, f32::INFINITY), &bp);
            assert!(
                r.width.is_finite() && r.height.is_finite(),
                "node {id:?} leaked a non-finite used size under max-content: {r:?}"
            );
        }
    }

    #[test]
    fn used_size_min_width_overrides_max_width_when_they_conflict() {
        // CSS 2.2 §10.4: if min-width > max-width, min-width wins.
        let dom = constraints_dom();
        let cb = size(800.0, 600.0);
        assert_eq!(used_size(&dom, CLAMPED, cb, &zero_props()).width, 200.0);
        // Without the conflicting min, max-width clamps normally.
        assert_eq!(used_size(&dom, MAXED, cb, &zero_props()).width, 100.0);
    }

    #[test]
    fn used_size_min_height_overrides_max_height_when_they_conflict() {
        let dom = constraints_dom();
        let cb = size(800.0, 600.0);
        assert_eq!(used_size(&dom, HCLAMPED, cb, &zero_props()).height, 200.0);
    }

    #[test]
    fn used_size_border_box_floors_at_the_padding_plus_border_sum() {
        // box-sizing: border-box with width:5px and 10px padding per side:
        // the content box cannot go negative, so the border box floors at 20.
        let dom = constraints_dom();
        let r = used_size(&dom, BBOX, size(800.0, 600.0), &props(0.0, 0.0, 10.0));
        assert_eq!(r.width, 20.0);
        assert_eq!(r.height, 20.0);

        // With no padding/border the specified size IS the border box.
        let r = used_size(&dom, BBOX, size(800.0, 600.0), &zero_props());
        assert_eq!(r.width, 5.0);
        assert_eq!(r.height, 5.0);
    }

    #[test]
    fn used_size_auto_width_block_fills_the_cb_minus_its_box_model() {
        let dom = constraints_dom();
        let cb = size(800.0, 600.0);

        let r = used_size(&dom, AUTOBLOCK, cb, &props(100.0, 0.0, 0.0));
        assert_eq!(r.width, 600.0, "800 - 2*100 margin");
        assert_eq!(r.height, 0.0, "auto block height is filled in after layout");

        // Box model wider than the CB → floored at 0, never negative.
        let r = used_size(&dom, AUTOBLOCK, size(10.0, 600.0), &props(100.0, 0.0, 0.0));
        assert_eq!(r.width, 0.0);
    }

    // ==================================================================
    // apply_width_constraints / apply_height_constraints  (numeric)
    // ==================================================================

    fn width_constrained(dom: &StyledDom, id: NodeId, tentative: f32, cb_width: f32) -> f32 {
        let state = node_state(dom, id);
        apply_width_constraints(dom, id, &state, tentative, cb_width, &zero_props())
    }

    fn height_constrained(dom: &StyledDom, id: NodeId, tentative: f32, cb_height: f32) -> f32 {
        let state = node_state(dom, id);
        apply_height_constraints(dom, id, &state, tentative, cb_height, &zero_props())
    }

    #[test]
    fn width_constraints_are_the_identity_without_min_or_max() {
        let dom = constraints_dom();
        for tentative in [0.0, 42.0, f32::MAX] {
            assert_eq!(width_constrained(&dom, PLAIN, tentative, 800.0), tentative);
        }
    }

    #[test]
    fn width_constraints_clamp_then_let_min_win_over_max() {
        let dom = constraints_dom();
        assert_eq!(
            width_constrained(&dom, MAXED, 300.0, 800.0),
            100.0,
            "max clamps"
        );
        assert_eq!(
            width_constrained(&dom, MAXED, 50.0, 800.0),
            50.0,
            "below max: untouched"
        );
        assert_eq!(
            width_constrained(&dom, CLAMPED, 300.0, 800.0),
            200.0,
            "min-width overrides max-width per §10.4"
        );
    }

    #[test]
    fn width_constraints_resolve_percentage_minimums_against_the_containing_block() {
        let dom = constraints_dom();
        assert_eq!(width_constrained(&dom, PCTMIN, 10.0, 800.0), 400.0);
        // A negative CB floors the percentage at 0, so the min is inert.
        assert_eq!(width_constrained(&dom, PCTMIN, 10.0, -800.0), 10.0);
        // A NaN CB must not poison the result.
        let r = width_constrained(&dom, PCTMIN, 10.0, f32::NAN);
        assert!(!r.is_nan() && r == 10.0);
    }

    #[test]
    fn width_constraints_resolve_em_minimums_against_the_elements_own_font_size() {
        // .em has font-size: 20px and min-width: 3em → 60px, NOT 3 × 16px.
        let dom = constraints_dom();
        assert_eq!(width_constrained(&dom, EM, 10.0, 800.0), 60.0);
    }

    #[test]
    fn width_constraints_never_return_nan() {
        // A NaN tentative width is sanitized by the final `.max(min_width)`
        // (f32::max drops NaN), so nothing downstream can see a NaN size.
        let dom = constraints_dom();
        assert_eq!(width_constrained(&dom, PLAIN, f32::NAN, 800.0), 0.0);
        // MAXED has a max-width, so the FIRST `.min(max_width)` absorbs the NaN (IEEE
        // 754: f32::min drops NaN) and lands on the max, before `.max(min_width)` ever
        // sees it. NaN doesn't always collapse to min_width -- it collapses to
        // whichever clamp touches it first.
        assert_eq!(width_constrained(&dom, MAXED, f32::NAN, 800.0), 100.0);
        assert_eq!(width_constrained(&dom, CLAMPED, f32::NAN, 800.0), 200.0);
    }

    #[test]
    fn width_constraints_handle_infinite_tentative_widths() {
        let dom = constraints_dom();
        assert_eq!(width_constrained(&dom, MAXED, f32::INFINITY, 800.0), 100.0);
        // No max-width → +inf survives (a definite size is never produced from
        // an infinite one, but the function must not panic or wrap).
        assert!(width_constrained(&dom, PLAIN, f32::INFINITY, 800.0).is_infinite());
        assert_eq!(
            width_constrained(&dom, CLAMPED, f32::NEG_INFINITY, 800.0),
            200.0
        );
    }

    #[test]
    fn width_constraints_ignore_viewport_unit_minimums() {
        // KNOWN GAP: `resolve_px_with_box_model` cannot resolve vw/vh/vmin/vmax
        // (no viewport is threaded into it), so `min-width: 10vw` silently
        // defaults to 0 and never floors the width — even though `width: 10vw`
        // on the very same element DOES resolve (via
        // `resolve_pixel_value_no_percent_with_viewport`).
        let dom = constraints_dom();
        assert_eq!(width_constrained(&dom, VWMIN, 300.0, 800.0), 300.0);
        assert_eq!(
            width_constrained(&dom, VWMIN, 10.0, 800.0),
            10.0,
            "10vw (= 80px on an 800px viewport) does not floor the width"
        );
    }

    #[test]
    fn height_constraints_clamp_then_let_min_win_over_max() {
        let dom = constraints_dom();
        assert_eq!(height_constrained(&dom, HCLAMPED, 300.0, 600.0), 200.0);
        assert_eq!(height_constrained(&dom, PLAIN, 42.0, 600.0), 42.0);
    }

    #[test]
    fn height_constraints_never_return_nan() {
        let dom = constraints_dom();
        assert_eq!(height_constrained(&dom, PLAIN, f32::NAN, 600.0), 0.0);
        assert_eq!(height_constrained(&dom, HCLAMPED, f32::NAN, 600.0), 200.0);
    }

    #[test]
    fn height_constraints_are_stable_at_the_f32_boundaries() {
        let dom = constraints_dom();
        assert_eq!(height_constrained(&dom, HCLAMPED, f32::MAX, 600.0), 200.0);
        assert_eq!(height_constrained(&dom, HCLAMPED, f32::MIN, 600.0), 200.0);
        // The implicit min-height of 0 floors any negative tentative height,
        // so a negative size can never escape into layout.
        assert_eq!(height_constrained(&dom, PLAIN, f32::MIN, 600.0), 0.0);
        assert_eq!(height_constrained(&dom, PLAIN, -1.0, 600.0), 0.0);
        assert!(height_constrained(&dom, PLAIN, f32::MAX, 600.0).is_finite());
    }

    // ==================================================================
    // apply_constraint_violation_table  (numeric)
    // ==================================================================

    fn cvt(dom: &StyledDom, id: NodeId, w: f32, h: f32) -> (f32, f32) {
        let state = node_state(dom, id);
        apply_constraint_violation_table(dom, id, &state, w, h, 800.0, 600.0, &zero_props())
    }

    #[test]
    fn constraint_violation_table_row1_leaves_an_unviolated_box_alone() {
        let dom = constraints_dom();
        assert_eq!(cvt(&dom, PLAIN, 200.0, 100.0), (200.0, 100.0));
    }

    #[test]
    fn constraint_violation_table_row2_preserves_the_aspect_ratio_under_max_width() {
        // w=200 > max-width=100 → w := 100, h scaled by the same factor.
        let dom = constraints_dom();
        assert_eq!(cvt(&dom, MAXED, 200.0, 100.0), (100.0, 50.0));
    }

    #[test]
    fn constraint_violation_table_row10_pins_min_width_and_max_height_together() {
        // .row10: min-width 200, max-height 50. w=100 (< min) and h=100 (> max)
        // → the ratio cannot be preserved; the spec pins both constraints.
        let dom = constraints_dom();
        assert_eq!(cvt(&dom, ROW10, 100.0, 100.0), (200.0, 50.0));
    }

    #[test]
    fn constraint_violation_table_guards_against_division_by_zero() {
        // The w<=0 / h<=0 guard must fire BEFORE any `w / h` division.
        let dom = constraints_dom();
        assert_eq!(cvt(&dom, MAXED, 0.0, 100.0), (0.0, 100.0));
        assert_eq!(cvt(&dom, MAXED, 200.0, 0.0), (100.0, 0.0));
        assert_eq!(cvt(&dom, MAXED, 0.0, 0.0), (0.0, 0.0));
        assert_eq!(
            cvt(&dom, MAXED, -50.0, -50.0),
            (0.0, 0.0),
            "negatives clamp up to 0"
        );
    }

    #[test]
    fn constraint_violation_table_survives_extreme_ratios() {
        // A near-degenerate ratio (MAX / MIN_POSITIVE) must not produce NaN or
        // panic — the scaled dimension underflows to 0 and is then floored.
        let dom = constraints_dom();
        let (w, h) = cvt(&dom, MAXED, f32::MAX, f32::MIN_POSITIVE);
        assert_eq!(w, 100.0, "max-width still clamps");
        assert!(h.is_finite() && h >= 0.0, "scaled height stays finite: {h}");

        let (w, h) = cvt(&dom, MAXED, f32::MIN_POSITIVE, f32::MAX);
        assert!(w.is_finite() && w >= 0.0, "w={w}");
        assert!(h.is_finite() && h >= 0.0, "h={h}");
    }

    #[test]
    fn constraint_violation_table_is_idempotent() {
        // Re-applying the table to its own output must be a fixed point —
        // otherwise a re-layout would keep shrinking the box.
        let dom = constraints_dom();
        for (id, w, h) in [
            (MAXED, 200.0_f32, 100.0_f32),
            (ROW10, 100.0, 100.0),
            (PLAIN, 200.0, 100.0),
        ] {
            let first = cvt(&dom, id, w, h);
            let second = cvt(&dom, id, first.0, first.1);
            assert_eq!(first, second, "not a fixed point for {id:?}");
        }
    }
}

/// The intrinsic sizes of an ANONYMOUS block that holds a container's inline
/// content (CSS 2.2 s9.2.1.1): it has no DOM node of its own and inherits
/// the container's style - its `text-indent` (only when it holds the
/// container's first formatted line, CSS 2.1 s16.1 / CSS Text 3 s8.1) and
/// its `white-space`. Font-free where a number is asserted (inline-blocks).
#[cfg(test)]
mod anonymous_ifc_intrinsic_tests {
    use azul_core::{
        dom::{Dom, DomId, NodeId},
        geom::LogicalSize,
        resources::RendererResources,
        styled_dom::StyledDom,
    };
    use rust_fontconfig::FcFontCache;

    use crate::{
        callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
    };

    /// `<body style="margin: 0">{child}</body>` laid out in an 800 x 600 window.
    fn laid_out(child: Dom, fonts: FcFontCache) -> LayoutWindow {
        let mut lw = LayoutWindow::new(fonts).expect("a layout window");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(800.0, 600.0);
        lw.current_window_state = ws.clone();
        lw.layout_and_generate_display_list(
            StyledDom::create_from_dom(Dom::create_body().with_css("margin: 0;").with_child(child)),
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the fixture lays out");
        lw
    }

    /// The used border-box width of DOM node 1 (the body's child).
    fn width_of_the_container(lw: &LayoutWindow) -> f32 {
        let lr = &lw.layout_results[&DomId::ROOT_ID];
        let index = *lr
            .layout_tree
            .dom_to_layout
            .get(&NodeId::new(1))
            .and_then(|v| v.first())
            .expect("the container is laid out");
        lr.layout_tree
            .get(index)
            .and_then(|n| n.used_size)
            .expect("the container has a size")
            .width
    }

    fn inline_block(width: u32) -> Dom {
        Dom::create_div().with_css(&format!(
            "display: inline-block; width: {width}px; height: 10px;"
        ))
    }

    #[test]
    fn an_anonymous_block_that_starts_its_container_adds_the_indent_to_its_max_content() {
        // `<div float text-indent: 40px>[10px]<div text-indent: 0>[10px]</div></div>`:
        // the anonymous block around the first inline-block holds the
        // container's first line - indented by 40px, so the float's
        // max-content is 40 + 10. It was 10: the intrinsic scan never looked
        // at the anonymous box's (inherited) text-indent.
        let lw = laid_out(
            Dom::create_div()
                .with_css("float: left; text-indent: 40px;")
                .with_child(inline_block(10))
                .with_child(
                    Dom::create_div()
                        .with_css("text-indent: 0;")
                        .with_child(inline_block(10)),
                ),
            FcFontCache::default(),
        );
        let w = width_of_the_container(&lw);
        assert!(
            (w - 50.0).abs() < 0.5,
            "40px indent + 10px content (Chrome 50): {w}"
        );
    }

    #[test]
    fn an_anonymous_block_after_a_nested_block_adds_no_indent_to_its_max_content() {
        // `<div float text-indent: 40px><div text-indent: 0>[10px]</div>[30px]</div>`:
        // the first formatted line is the nested block's, so the anonymous
        // block after it is not indented (fc::layout_ifc, 64d3cb633) and its
        // max-content is its 30px alone - the float is 30 wide, not 70.
        let lw = laid_out(
            Dom::create_div()
                .with_css("float: left; text-indent: 40px;")
                .with_child(
                    Dom::create_div()
                        .with_css("text-indent: 0;")
                        .with_child(inline_block(10)),
                )
                .with_child(inline_block(30)),
            FcFontCache::default(),
        );
        let w = width_of_the_container(&lw);
        assert!(
            (w - 30.0).abs() < 0.5,
            "no indent after the nested block (Chrome 30): {w}"
        );
    }

    #[test]
    fn an_anonymous_block_measures_its_min_content_with_its_containers_white_space() {
        // `<div width: min-content; white-space: nowrap>[10px] [10px]<div></div></div>`:
        // nowrap leaves the space no soft wrap opportunity, so the anonymous
        // block's min-content is the whole line (10 + space + 10). It was
        // 10: the scan measured the anonymous box as white-space: normal.
        let lw = laid_out(
            Dom::create_div()
                .with_css("width: min-content; white-space: nowrap;")
                .with_child(inline_block(10))
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(" "))
                .with_child(inline_block(10))
                .with_child(Dom::create_div().with_css("height: 10px;")),
            FcFontCache::build(),
        );
        let w = width_of_the_container(&lw);
        assert!(w >= 19.5, "one unbreakable line of both inline-blocks: {w}");
    }
}

#[cfg(test)]
mod audit_a3_solver_tests {
    use super::*;

    /// `compute_dirty_ancestor_closure`'s walk over a table of parents: what
    /// [`DirtyAncestors`] must hold.
    fn hashed_closure(
        parents: &[Option<usize>],
        dirty: &BTreeSet<usize>,
    ) -> std::collections::HashSet<usize> {
        let mut closure = std::collections::HashSet::new();
        for &node in dirty {
            let mut cur = Some(node);
            while let Some(idx) = cur {
                if !closure.insert(idx) {
                    break;
                }
                cur = parents.get(idx).copied().flatten();
            }
        }
        closure
    }

    /// A3-solver-26. The intrinsic pass asks a flag per node where it asked
    /// a hash set: the flags hold the hash set's members, in a tree, for
    /// dirty indices that are no node, for a parent link out of range and on
    /// a cycle of parents.
    ///
    /// Mutation: `DirtyAncestors::contains` without its `beyond` (`None =>
    /// false`) loses the members that are no node; `walk` without the step
    /// to the parent loses the ancestors.
    #[test]
    fn the_dirty_flags_hold_the_members_of_the_hashed_closure() {
        let cases: Vec<(Vec<Option<usize>>, Vec<usize>)> = vec![
            // 0 <- 1 <- 2, the leaf dirty.
            (vec![None, Some(0), Some(1)], vec![2]),
            // 0 <- {1, 2}, 1 <- 3, 2 <- 4: two leaves, then nothing.
            (vec![None, Some(0), Some(0), Some(1), Some(2)], vec![3, 4]),
            (vec![None, Some(0), Some(0), Some(1), Some(2)], vec![]),
            // Dirty indices that are no node.
            (vec![None, Some(0), Some(1)], vec![2, 999, usize::MAX]),
            // A parent link out of range, a cycle of two, a node its own parent.
            (vec![Some(7), Some(0)], vec![1]),
            (vec![Some(1), Some(0)], vec![0]),
            (vec![Some(0)], vec![0]),
        ];
        for (parents, dirty) in cases {
            let dirty: BTreeSet<usize> = dirty.into_iter().collect();
            let hashed = hashed_closure(&parents, &dirty);
            let flags = DirtyAncestors::walk(parents.len(), &dirty, |idx| {
                parents.get(idx).copied().flatten()
            });
            for node in (0..parents.len() + 9).chain([999, usize::MAX]) {
                assert_eq!(
                    flags.contains(node),
                    hashed.contains(&node),
                    "node {node} of {parents:?} with {dirty:?} dirty"
                );
            }
        }
        // And by hand: the leaf of a chain makes every node of it a member.
        let dirty: BTreeSet<usize> = [2, 999].into_iter().collect();
        let chain: [Option<usize>; 4] = [None, Some(0), Some(1), Some(2)];
        let flags =
            DirtyAncestors::walk(chain.len(), &dirty, |idx| chain.get(idx).copied().flatten());
        assert!(flags.contains(0) && flags.contains(1) && flags.contains(2));
        assert!(!flags.contains(3) && flags.contains(999) && !flags.contains(998));
    }

    /// A3-solver-19, the loop. A later turn of `layout_document`'s loop
    /// measures again, of the nodes the first turn measured, the nearest one
    /// at or above each box whose box props the layout changed (the pass
    /// adds its ancestors) - and nothing where nothing changed.
    ///
    /// `0 <- {1, 4}`, `1 <- 2 <- 3`, `4 <- 5`; node 2 is dirty, so the first
    /// turn measured 2, 1 and 0.
    ///
    /// Mutation: `measure_again_by` returning the empty set for every input
    /// (a later turn measures nothing) fails the cases with a changed box.
    #[test]
    fn a_later_turn_measures_again_the_measured_nodes_above_a_changed_box() {
        let parents: [Option<usize>; 6] = [None, Some(0), Some(1), Some(2), Some(0), Some(4)];
        let dirty: BTreeSet<usize> = [2].into_iter().collect();
        let again = |changed: &[usize]| -> Vec<usize> {
            measure_again_by(parents.len(), &dirty, changed, |idx| {
                parents.get(idx).copied().flatten()
            })
            .into_iter()
            .collect()
        };
        assert!(again(&[]).is_empty(), "nothing changed: nothing is measured again");
        assert_eq!(again(&[2]), vec![2], "the dirty node itself");
        assert_eq!(again(&[1]), vec![1], "a measured ancestor of it");
        assert_eq!(again(&[3]), vec![2], "a clean box below it: the node above is measured again");
        assert_eq!(
            again(&[5]),
            vec![0],
            "a clean box in another branch: the first measured node above it is the root"
        );
        assert_eq!(again(&[3, 5, 3]), vec![0, 2], "each once");
        assert_eq!(again(&[999]), Vec::<usize>::new(), "an index that is no node");
        // Nothing dirty: nothing was measured, nothing is measured again.
        let nothing = BTreeSet::new();
        let none = measure_again_by(parents.len(), &nothing, &[3], |idx| {
            parents.get(idx).copied().flatten()
        });
        assert!(none.is_empty());
    }
    /// A3-solver-50. What a measure shaped is handed to the layout of the same
    /// root once, and only for the content and the paragraph direction it was
    /// shaped with; `hand_up` moves it to the box around the measured one.
    ///
    /// Mutations: `take` without the comparison of the content (the first
    /// assertion fails) or of the direction (the third), `take` leaving the
    /// entry in place (the second), `hand_up` as a no-op (the last two).
    #[test]
    fn a_measured_paragraph_is_taken_once_for_the_content_it_was_shaped_from() {
        let text = |t: &str| {
            InlineContent::Text(crate::text3::cache::StyledRun {
                text: Arc::from(t),
                style: Arc::new(StyleProperties::default()),
                logical_start_byte: 0,
                source_node_id: None,
            })
        };
        let shaped = || -> ShapedParagraph { (Arc::new(Vec::new()), Arc::new(Vec::new())) };
        let constraints = UnifiedConstraints::default();
        let mut memo = MeasuredParagraphs::default();

        memo.keep(7, vec![text("label")], &constraints, shaped(), 0);
        assert!(memo.take(7, &[text("other")], &constraints, 0).is_none(), "other content");
        assert!(memo.take(7, &[text("label")], &constraints, 0).is_none(), "gone after one try");

        memo.keep(7, vec![text("label")], &constraints, shaped(), 0);
        let turned = UnifiedConstraints {
            direction: Some(match constraints.direction {
                Some(crate::text3::cache::BidiDirection::Rtl) => {
                    crate::text3::cache::BidiDirection::Ltr
                }
                _ => crate::text3::cache::BidiDirection::Rtl,
            }),
            ..UnifiedConstraints::default()
        };
        assert!(memo.take(7, &[text("label")], &turned, 0).is_none(), "another direction");

        memo.keep(7, vec![text("label")], &constraints, shaped(), 0);
        memo.hand_up(7, 3);
        assert!(memo.take(7, &[text("label")], &constraints, 0).is_none(), "handed up");
        assert!(memo.take(3, &[text("label")], &constraints, 0).is_some(), "to the box around");
        assert_eq!(memo.items_kept, 0);

        // The intrinsic measure sets no direction (`ifc_measure_constraints`), the layout
        // of the same box its `ltr`: `shape_content` shapes both left to right, so the
        // layout takes the measure's. Mutation: the declared directions compared (`None`
        // against `Some(Ltr)`) -> refused, and no label of a page is ever taken.
        assert_eq!(constraints.direction, None, "harness: the measure's constraints set none");
        let ltr = UnifiedConstraints {
            direction: Some(crate::text3::cache::BidiDirection::Ltr),
            ..UnifiedConstraints::default()
        };
        memo.keep(7, vec![text("label")], &constraints, shaped(), 0);
        assert!(
            memo.take(7, &[text("label")], &ltr, 0).is_some(),
            "a measure without a direction and a layout in `ltr` shape alike"
        );
    }
}
