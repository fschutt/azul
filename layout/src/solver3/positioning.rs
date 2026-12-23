//! Final positioning of layout nodes (relative, absolute, and fixed schemes)
// +spec:positioning:79d47e - Implements relative, absolute, and fixed positioning schemes

use std::collections::BTreeMap;

use azul_core::{
    dom::{NodeId, NodeType},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    hit_test::ScrollPosition,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_css::{
    corety::LayoutDebugMessage,
    css::CssPropertyValue,
    props::{
        basic::pixel::PixelValue,
        layout::{LayoutPosition, LayoutWritingMode},
        property::{CssProperty, CssPropertyType},
    },
};

use crate::{
    debug_log,
    font_traits::{FontLoaderTrait, ParsedFontTrait, TextLayoutCache},
    solver3::{
        fc::{layout_formatting_context, FloatingContext, LayoutConstraints, TextAlign},
        getters::{
            get_aspect_ratio_property, get_css_bottom, get_css_height, get_css_left, get_css_right,
            get_css_top, get_css_width, get_direction_property, get_display_property, get_position,
            get_writing_mode, MultiValue,
        },
        layout_tree::{LayoutNodeId, LayoutTree},
        LayoutContext, LayoutError, Result,
    },
};

#[derive(Debug, Default)]
pub(crate) struct PositionOffsets {
    pub(crate) top: Option<f32>,
    pub(crate) right: Option<f32>,
    pub(crate) bottom: Option<f32>,
    pub(crate) left: Option<f32>,
}

/// How often [`get_position_type`] was asked on this thread. Nearly every walk
/// of the solver over a box's children, siblings or ancestors asks it, so its
/// count at n and at 4 n boxes is the size sweep of `audit_tests::a3_solver`
/// for a scan per child that nobody has found yet.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static POSITION_TYPE_LOOKUPS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

// +spec:positioning:94ef0f - position property: static|relative|absolute|sticky|fixed, initial
// static, applies to all elements except table-column-group/table-column
/// Looks up the `position` property using the compact-cache-aware getter.
// +spec:positioning:ba937d - positioned elements have position != static
#[must_use]
pub fn get_position_type(styled_dom: &StyledDom, dom_id: Option<NodeId>) -> LayoutPosition {
    #[cfg(test)]
    POSITION_TYPE_LOOKUPS.with(|n| n.set(n.get() + 1));
    let Some(id) = dom_id else {
        return LayoutPosition::Static;
    };
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    get_position(styled_dom, id, node_state).unwrap_or_default()
}

// +spec:positioning:bda1d5 - resolves inset properties (top/right/bottom/left) as inward offsets
// per CSS Position 3 §3.1 +spec:positioning:bf9168 - resolves inset properties
// (top/right/bottom/left) to control positioned box location +spec:positioning:f8e0a1 - inset
// properties (top/right/bottom/left) resolved for positioned elements; auto = unconstrained
/// Reads and resolves `top`, `right`, `bottom`, `left` properties,
/// including percentages relative to the containing block's size, and em/rem units.
// +spec:positioning:7ec143 - top/right/bottom/left offset resolution with percentage against
// containing block
#[allow(clippy::field_reassign_with_default)] // struct built incrementally / test setup; a struct
                                              // literal is not clearer here
pub(crate) fn resolve_position_offsets(
    styled_dom: &StyledDom,
    dom_id: Option<NodeId>,
    cb_size: LogicalSize,
    viewport_size: LogicalSize,
) -> PositionOffsets {
    use azul_css::props::basic::pixel::{PhysicalSize, PropertyContext, ResolutionContext};

    // CSS `zoom` scales an absolute offset (LAYOUT7).
    use crate::solver3::getters::{
        get_element_font_size, get_parent_font_size, get_root_font_size, zoomed_length,
    };

    let Some(id) = dom_id else {
        return PositionOffsets::default();
    };

    // An OVERLAY - a `<transient-window>` shown inside its window (`TransientDocks::overlay`) - is
    // where the transient manager put it, whatever its CSS says: the manager measured it and placed
    // it by the one placement rule. Both insets of an axis set and the size `auto` is exactly that
    // box (§10.3.7 / §10.6.4 stretch-fit), for the solve here and for the sizing that asks for it
    // before the subtree is laid out.
    if let Some([top, right, bottom, left]) =
        super::layout_tree::overlay_insets_of(id, viewport_size)
    {
        return PositionOffsets {
            top: Some(top),
            right: Some(right),
            bottom: Some(bottom),
            left: Some(left),
        };
    }
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;

    // Create resolution context with font sizes and containing block size
    let element_font_size = get_element_font_size(styled_dom, id, node_state);
    let parent_font_size = get_parent_font_size(styled_dom, id, node_state);
    let root_font_size = get_root_font_size(styled_dom, node_state);

    let containing_block_size = PhysicalSize::new(cb_size.width, cb_size.height);

    let resolution_context = ResolutionContext {
        vertical_writing_mode: false,
        element_font_size,
        parent_font_size,
        root_font_size,
        containing_block_size,
        element_size: None, // Not needed for position offsets
        viewport_size: PhysicalSize::new(viewport_size.width, viewport_size.height),
    };

    let mut offsets = PositionOffsets::default();

    // +spec:containing-block:d4b3b9 - percentage offsets resolve against CB width (left/right) or
    // height (top/bottom) Resolve offsets using compact-cache-aware getters
    // top/bottom use Height context (% refers to containing block height)
    offsets.top = match get_css_top(styled_dom, id, node_state) {
        MultiValue::Exact(pv) => Some(zoomed_length(
            styled_dom,
            id,
            pv.metric,
            pv.resolve_with_context(&resolution_context, PropertyContext::Height),
        )),
        _ => None,
    };

    offsets.bottom = match get_css_bottom(styled_dom, id, node_state) {
        MultiValue::Exact(pv) => Some(zoomed_length(
            styled_dom,
            id,
            pv.metric,
            pv.resolve_with_context(&resolution_context, PropertyContext::Height),
        )),
        _ => None,
    };

    // left/right use Width context (% refers to containing block width)
    offsets.left = match get_css_left(styled_dom, id, node_state) {
        MultiValue::Exact(pv) => Some(zoomed_length(
            styled_dom,
            id,
            pv.metric,
            pv.resolve_with_context(&resolution_context, PropertyContext::Width),
        )),
        _ => None,
    };

    offsets.right = match get_css_right(styled_dom, id, node_state) {
        MultiValue::Exact(pv) => Some(zoomed_length(
            styled_dom,
            id,
            pv.metric,
            pv.resolve_with_context(&resolution_context, PropertyContext::Width),
        )),
        _ => None,
    };

    offsets
}

/// How many interiors of absolutely positioned boxes
/// [`position_out_of_flow_elements`] laid out on this thread, and how many it
/// read off the box's last run instead (`cache::AbsInterior`): what the tests
/// count (`audit_tests::a3_solver`). A run made only to check a reuse (see
/// [`checks_interior_reuse`]) counts as a reuse.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static ABS_INTERIORS_LAID_OUT: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    pub(crate) static ABS_INTERIORS_REUSED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The `direction` of the containing block of the absolutely or fixed
/// positioned box at `node_index`: of its nearest positioned ancestor, `ltr`
/// for the viewport (a fixed box, or no positioned ancestor).
fn containing_block_direction(
    tree: &LayoutTree,
    styled_dom: &StyledDom,
    node_index: usize,
    position_type: LayoutPosition,
) -> azul_css::props::style::StyleDirection {
    use azul_css::props::style::StyleDirection;
    let cb_dom_id = if position_type == LayoutPosition::Fixed {
        None // viewport CB, default LTR
    } else {
        let mut parent = tree.nodes[node_index].parent;
        let mut found = None;
        while let Some(pidx) = parent {
            if let Some(pnode) = tree.get(LayoutNodeId::new(pidx)) {
                if get_position_type(styled_dom, pnode.dom_node_id).is_positioned() {
                    found = pnode.dom_node_id;
                    break;
                }
                parent = pnode.parent;
            } else {
                break;
            }
        }
        found
    };
    match cb_dom_id {
        Some(cb_id) => {
            let cb_ns = &styled_dom.styled_nodes.as_container()[cb_id].styled_node_state;
            match get_direction_property(styled_dom, cb_id, cb_ns) {
                MultiValue::Exact(v) => v,
                _ => StyleDirection::Ltr,
            }
        }
        None => StyleDirection::Ltr,
    }
}

/// How many absolutely positioned boxes [`position_out_of_flow_elements`]
/// solved on this thread and how many it placed from their last solve
/// (`cache::AbsPlacement`): what the tests count. A solve made only to check
/// a placement (see [`checks_interior_reuse`]) counts as a placement.
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static ABS_BOXES_SOLVED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    pub(crate) static ABS_BOXES_PLACED_AS_KEPT: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Where the flow puts the out-of-flow box at `node_index`: its parent's
/// content box plus the offset its parent's layout stored for it
/// (`warm.relative_position`, its static position seen from there) - what
/// `cache::position_bfc_child_descendants` writes into the box's slot when
/// it derives the positions below the parent. `None` when no offset was
/// stored or the parent has no position.
fn flow_static_position(
    tree: &LayoutTree,
    calculated_positions: &super::PositionVec,
    node_index: usize,
) -> Option<LogicalPosition> {
    let offset = tree
        .warm(LayoutNodeId::new(node_index))
        .and_then(|w| w.relative_position)?;
    let parent = tree.get(LayoutNodeId::new(node_index)).and_then(|n| n.parent)?;
    let parent_pos = super::pos_get(calculated_positions, parent)?;
    let edges = tree.get(LayoutNodeId::new(parent))?.box_props.unpack();
    Some(LogicalPosition::new(
        parent_pos.x + edges.border.left + edges.padding.left + offset.x,
        parent_pos.y + edges.border.top + edges.padding.top + offset.y,
    ))
}

/// Whether a reused interior (`cache::AbsInterior`) is laid out anyway and
/// compared with what the reuse kept: in this crate's tests always, elsewhere
/// when the pass runs under `SolverSettings::check_abs_interior_reuse`
/// (`AZ_CHECK_ABS_INTERIOR_REUSE`). A difference panics: the reuse
/// kept something a run would have changed.
const fn checks_interior_reuse(settings: &crate::settings::SolverSettings) -> bool {
    cfg!(test) || settings.check_abs_interior_reuse
}

/// The used size and the offset from its parent of every box below
/// `node_index`, as bits: what an interior run of the box writes that the
/// rest of the pass and the display list read.
// a tuple of this function's own types, spelled once where it is built: a named type would be used once
#[allow(clippy::type_complexity)]
fn interior_state(tree: &LayoutTree, node_index: usize) -> Vec<(usize, Option<(u32, u32)>, Option<(u32, u32)>)> {
    let mut state = Vec::new();
    let mut stack: Vec<usize> = tree.children(node_index).to_vec();
    while let Some(index) = stack.pop() {
        let size = tree
            .get(LayoutNodeId::new(index))
            .and_then(|n| n.used_size)
            .map(|s| (s.width.to_bits(), s.height.to_bits()));
        let offset = tree
            .warm(LayoutNodeId::new(index))
            .and_then(|w| w.relative_position)
            .map(|p| (p.x.to_bits(), p.y.to_bits()));
        state.push((index, size, offset));
        stack.extend_from_slice(tree.children(index));
    }
    state
}

// +spec:block-formatting-context:f5f992 - Out-of-flow: floated or absolutely positioned boxes laid
// out outside normal flow +spec:positioning:bb19f8 - absolute/fixed positioning: out-of-flow,
// positioned relative to containing block/viewport
/// After the main layout pass, this function iterates through the tree and correctly
/// calculates the final positions of out-of-flow elements (`absolute`, `fixed`).
// +spec:positioning:5bfef3 - abspos elements use static position for auto offsets, resolve against
// nearest positioned ancestor CB +spec:positioning:7fff75 - Absolute positioning: removed from
// flow, offset relative to containing block, establishes new CB +spec:positioning:839cbb - absolute
// elements positioned/sized solely relative to their containing block, modified by inset properties
// +spec:positioning:898590 - absolute positioning takes elements out of flow and positions them
// relative to containing block +spec:positioning:c37c1b - abspos boxes laid out in containing block
// after its final size is determined +spec:positioning:cbe481 - absolute positioning removes
// elements from flow and positions them relative to containing block +spec:positioning:ebff77 -
// absolute positioning layout model (replaces old §6 abspos model) +spec:positioning:3b3ba4 -
// Absolute positioning: box offset from containing block, removed from normal flow; fixed
// positioning: CB = viewport
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
/// # Panics
///
/// Panics if a resolved offset (`top`/`bottom`) is None where both edges are expected.
pub fn position_out_of_flow_elements<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    text_cache: &mut TextLayoutCache,
    calculated_positions: &mut super::PositionVec,
    viewport: LogicalRect,
) {
    position_out_of_flow_elements_with_sticky(
        ctx,
        tree,
        text_cache,
        calculated_positions,
        viewport,
        None,
    );
}

/// [`position_out_of_flow_elements`] in a document with sticky boxes.
///
/// `sticky`: the scroll offsets of the pass and where the constraints of the
/// sticky boxes BELOW the placed boxes go (`shift_sticky_descendants`; a box
/// below two nested absolutely positioned boxes is pushed twice, the later
/// entry is the one that stands). `None` shifts no sticky box: a document
/// without one, a paged pass.
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
/// # Panics
///
/// Panics if a resolved offset (`top`/`bottom`) is None where both edges are expected.
// a tuple of this function's own types, spelled once where it is built: a named type would be used once
#[allow(clippy::type_complexity)]
pub fn position_out_of_flow_elements_with_sticky<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    text_cache: &mut TextLayoutCache,
    calculated_positions: &mut super::PositionVec,
    viewport: LogicalRect,
    mut sticky: Option<(
        &BTreeMap<NodeId, ScrollPosition>,
        &mut Vec<(usize, StickyConstraint)>,
    )>,
) {
    use azul_css::props::style::StyleDirection;
    // The margin notes placed so far (`margin_note_place`), for the ones
    // after them on the same side of the same container.
    let mut margin_notes: Vec<PlacedMarginNote> = Vec::new();
    // Scratch of `shift_relative_descendants`.
    let mut boxes_below: Vec<usize> = Vec::new();
    // Whether this pass may read a box's interior off its last run
    // (`cache::AbsInterior`). Not where something lays boxes out that the
    // entry's bookkeeping does not see: a paged pass (fragments, footnote
    // bodies), named flows (laid out through their regions after this
    // function), content the overlay holds in place of the DOM's. And not
    // with `SolverSettings::abs_interior_reuse` off (`AZ_NO_ABS_INTERIOR_REUSE`) -
    // the switch back to a run per box per pass.
    let reuse_interiors = ctx.pass_memo.settings.abs_interior_reuse
        && ctx.fragmentation_context.is_none()
        && !ctx.styled_dom.css_property_cache.ptr.paged_footnotes.get()
        && !super::regions::document_has_named_flows(ctx.styled_dom)
        && !ctx
            .content_overlay
            .is_some_and(crate::overlay::ContentOverlay::shapes_layout);
    // Returns `()` (not Result<()>): inner fallible calls use skip-on-err (see above), so this fn
    // never propagates Err. Avoids the lift-fragile Result<(),LayoutError> Ok-niche read.
    for node_index in 0..tree.nodes.len() {
        let node = &tree.nodes[node_index];
        let Some(dom_id) = node.dom_node_id else {
            continue;
        };

        let position_type = get_position_type(ctx.styled_dom, Some(dom_id));

        // +spec:positioning:1d87f6 - Fixed/absolute positioning schemes with box offset resolution
        // (top/right/bottom/left) +spec:positioning:8bde1d - absolute: out of flow,
        // positioned by containing block +spec:positioning:c11be9 - absolute positioning:
        // effect of box offsets depends on which properties are auto (non-replaced) or intrinsic
        // dimensions (replaced) +spec:positioning:9020aa - "absolutely positioned" means
        // position:absolute or position:fixed
        if super::getters::is_footnote(ctx.styled_dom, dom_id) {
            place_footnote(
                ctx,
                tree,
                text_cache,
                calculated_positions,
                viewport,
                node_index,
                dom_id,
            );
            continue;
        }
        if position_type == LayoutPosition::Absolute || position_type == LayoutPosition::Fixed {
            // An absolutely positioned child of a flex or grid container that IS
            // its containing block (the container is positioned) was already
            // placed by taffy, grid-placement included (CSS Grid §9.1); keep that.
            //
            // Only then. Taffy has no `static`: it treats every container as
            // positioned, so it places an abspos child against its immediate
            // flex/grid parent even when the real containing block is further up
            // (the nearest positioned ancestor, else the initial containing
            // block) - and a `fixed` child against it too. Flexbox §4.1 lets the
            // flex parent supply only the STATIC position, which taffy's result
            // already is for an axis whose insets are both auto. Skipping every
            // flex/grid child pinned the Toast widget (`bottom; right`) to the
            // bottom of a label-high unpositioned column, over the row above it.
            {
                use azul_core::dom::FormattingContext;
                let parent_is_the_flex_or_grid_cb = position_type == LayoutPosition::Absolute
                    && node
                        .parent
                        .and_then(|p| tree.get(LayoutNodeId::new(p)))
                        .is_some_and(|pn| {
                            matches!(
                                pn.formatting_context,
                                FormattingContext::Flex | FormattingContext::Grid
                            ) && get_position_type(ctx.styled_dom, pn.dom_node_id)
                                .is_positioned()
                        });
                if parent_is_the_flex_or_grid_cb {
                    continue;
                }
            }

            // Get parent info before any mutable borrows
            let parent_info: Option<(usize, LogicalPosition, f32, f32, f32, f32)> = {
                let node = &tree.nodes[node_index];
                node.parent.and_then(|parent_idx| {
                    let parent_node = tree.get(LayoutNodeId::new(parent_idx))?;
                    let parent_dom_id = parent_node.dom_node_id?;
                    let parent_position = get_position_type(ctx.styled_dom, Some(parent_dom_id));
                    if parent_position == LayoutPosition::Absolute
                        || parent_position == LayoutPosition::Fixed
                    {
                        calculated_positions.get(parent_idx).map(|parent_pos| {
                            let pbp = parent_node.box_props.unpack();
                            (
                                parent_idx,
                                *parent_pos,
                                pbp.border.left,
                                pbp.border.top,
                                pbp.padding.left,
                                pbp.padding.top,
                            )
                        })
                    } else {
                        None
                    }
                })
            };

            // +spec:containing-block:17a946 - fixed boxes use viewport as containing block
            // +spec:containing-block:83a32a - fixed positioning: containing block is viewport;
            // absolute: nearest positioned ancestor or initial CB
            // +spec:containing-block:9b617d - fixed elements use viewport (initial fixed containing
            // block) +spec:containing-block:899e47 - fixed elements use viewport
            // (initial fixed containing block) +spec:containing-block:faa9a3 - fixed
            // positioning falls back to initial containing block (viewport) when no ancestor
            // establishes one +spec:containing-block:faa9a3 - fixed positioning CB
            // falls back to initial containing block (viewport) when no ancestor establishes one
            // +spec:positioning:067eab - CB for fixed = viewport, for absolute = nearest positioned
            // ancestor +spec:positioning:067eab - fixed CB is viewport; absolute CB is
            // nearest positioned ancestor's padding-box +spec:positioning:9777da -
            // fixed positioning uses viewport as containing block +spec:positioning:
            // 9777da - Fixed positioning uses viewport as containing block
            // +spec:positioning:9ccf9a - fixed-position CB is viewport
            // (transform/will-change/contain could override, not yet implemented)
            // +spec:positioning:a68970 - fixed positioning uses viewport as containing block
            // +spec:positioning:8fff44 - fixed: same as absolute but positioned relative to
            // viewport +spec:positioning:744713 - fixed position uses viewport as
            // containing block +spec:positioning:f0ad47 - fixed elements use viewport
            // as containing block; content outside viewport cannot be scrolled to
            // +spec:containing-block:df8387 - fixed positioning: containing block is the viewport
            let containing_block_rect = if position_type == LayoutPosition::Fixed {
                viewport
            } else {
                // skip-on-err (was `?`): a CB-resolution failure for one out-of-flow node skips
                // that node rather than aborting the whole layout. Lets this fn return `()`
                // (no Result<(),LayoutError> Ok-niche read, which the remill→wasm lift mis-lowers).
                match find_absolute_containing_block_rect(
                    tree,
                    node_index,
                    ctx.styled_dom,
                    calculated_positions,
                    viewport,
                ) {
                    Ok(r) => r,
                    Err(_) => continue,
                }
            };

            // Whether this box's interior and placement are tracked
            // (`cache::AbsInterior`): only for a box nothing else lays out -
            // one whose parent is a block container (a flex or grid
            // container's taffy lays its absolutely positioned children out
            // itself, a table its boxes), and no `::marker` or other pseudo
            // box (laid out by its element's flow, under its element's node).
            let interior_is_tracked = reuse_interiors
                && tree
                    .warm(LayoutNodeId::new(node_index))
                    .is_some_and(|w| w.pseudo_element.is_none())
                && tree.nodes[node_index]
                    .parent
                    .and_then(|p| tree.get(LayoutNodeId::new(p)))
                    .is_none_or(|pn| {
                        matches!(
                            pn.formatting_context,
                            azul_core::dom::FormattingContext::Block { .. }
                                | azul_core::dom::FormattingContext::Inline
                                | azul_core::dom::FormattingContext::InlineBlock
                        )
                    });
            let cb_direction =
                containing_block_direction(tree, ctx.styled_dom, node_index, position_type);
            // The inputs of the solve that can move while the box's cache
            // entry stands (`cache::AbsPlacement`), and the solve of the pass
            // before if it was made from these: then the box is placed from
            // it. Its own style is not among them - see there.
            let placement_inputs = (
                super::cache::AbsPlacement::rect_bits(containing_block_rect),
                super::cache::AbsPlacement::viewport_bits(viewport, ctx.viewport_size),
                matches!(cb_direction, StyleDirection::Rtl),
            );
            let kept_placement = if interior_is_tracked && position_type == LayoutPosition::Absolute
            {
                let slot = calculated_positions
                    .get(node_index)
                    .copied()
                    .unwrap_or_default();
                let props = tree.nodes[node_index].box_props;
                let margin_auto = [
                    props.margin_auto.top,
                    props.margin_auto.right,
                    props.margin_auto.bottom,
                    props.margin_auto.left,
                ];
                ctx.cache_map
                    .entries
                    .get(node_index)
                    .and_then(|entry| entry.abs_interior.as_deref())
                    .filter(|run| {
                        run.margin == props.margin
                            && run.padding == props.padding
                            && run.border == props.border
                    })
                    .and_then(|run| run.placement)
                    .filter(|kept| {
                        kept.is_for(
                            placement_inputs.0,
                            placement_inputs.1,
                            placement_inputs.2,
                            margin_auto,
                            slot,
                        )
                    })
            } else {
                None
            };
            if let Some(kept) = kept_placement {
                #[cfg(test)]
                ABS_BOXES_PLACED_AS_KEPT.with(|n| n.set(n.get() + 1));
                if !checks_interior_reuse(&ctx.pass_memo.settings) {
                    let final_pos = kept.final_position();
                    super::pos_set(calculated_positions, node_index, final_pos);
                    if let Some(node_mut) = tree.get_mut(LayoutNodeId::new(node_index)) {
                        node_mut.used_size = Some(kept.solved_size());
                    }
                    if !tree.children(node_index).is_empty() {
                        let bp = tree.nodes[node_index].box_props.unpack();
                        crate::solver3::cache::position_bfc_child_descendants(
                            tree,
                            node_index,
                            LogicalPosition::new(
                                final_pos.x + bp.border.left + bp.padding.left,
                                final_pos.y + bp.border.top + bp.padding.top,
                            ),
                            calculated_positions,
                        );
                        shift_relative_descendants(
                            ctx,
                            tree,
                            calculated_positions,
                            viewport,
                            node_index,
                            &mut boxes_below,
                        );
                        if let Some((scroll_offsets, constraints)) = sticky.as_mut() {
                            shift_sticky_descendants(
                                ctx,
                                tree,
                                calculated_positions,
                                scroll_offsets,
                                viewport,
                                &boxes_below,
                                constraints,
                            );
                        }
                    }
                    continue;
                }
            } else {
                #[cfg(test)]
                ABS_BOXES_SOLVED.with(|n| n.set(n.get() + 1));
            }
            // Whether the interior below was read off its last run or laid
            // out by one that reported a height: with it the box may be
            // placed from this solve next time.
            let mut interior_stands = false;

            // Get node again after containing block calculation
            let node = &tree.nodes[node_index];

            // Calculate used size for out-of-flow elements. ALWAYS solve from
            // the containing block + own CSS + intrinsics: abs elements are
            // skipped by the in-flow pass, so a pre-existing `used_size` here
            // is junk from that skip (typically Some(0x0)) — trusting it made
            // an auto-sized abs box (`top/left` only) keep 0x0 forever and
            // its children disappear. §10.3.7: their used size never depends
            // on in-flow layout, so recomputing is deterministic.
            let element_size = {
                let mut intrinsic = tree
                    .warm(LayoutNodeId::new(node_index))
                    .and_then(|w| w.intrinsic_sizes)
                    .unwrap_or_default();
                // An SVG text is measured in its user units and laid out
                // scaled through its `<svg>` (`fc::layout_ifc`): its box is
                // as wide as what it draws, or a click on the text past its
                // unscaled width misses it.
                if let Some(scale) = super::svg::text_scale(ctx.styled_dom, tree, node_index) {
                    intrinsic.min_content_width *= scale;
                    intrinsic.max_content_width *= scale;
                    intrinsic.min_content_height *= scale;
                    intrinsic.max_content_height *= scale;
                }
                let Ok(size) = crate::solver3::sizing::calculate_used_size_for_node(
                    ctx.styled_dom,
                    Some(dom_id),
                    // An abs-pos box resolves against its containing block's
                    // RESOLVED rect — definite by construction here.
                    &crate::solver3::geometry::ContainingBlock::definite(
                        containing_block_rect.size,
                    ),
                    intrinsic,
                    &node.box_props.unpack(),
                    &ctx.viewport_size,
                ) else {
                    continue;
                };

                // Store the calculated size in the tree node
                if let Some(node_mut) = tree.get_mut(LayoutNodeId::new(node_index)) {
                    node_mut.used_size = Some(size);
                }

                size
            };

            // +spec:positioning:dc23fa - sizing/positioning into inset-modified containing block
            // (§4) +spec:positioning:623e45 - inset properties reduce the containing
            // block into the inset-modified containing block Resolve offsets using the
            // now-known containing block size.
            let offsets = resolve_position_offsets(
                ctx.styled_dom,
                Some(dom_id),
                containing_block_rect.size,
                viewport.size,
            );

            // +spec:box-model:ae3899 - static position is the margin-edge position from normal flow
            // +spec:positioning:9a90a3 - static position: the position the element would have had
            // in normal flow +spec:positioning:ca3e89 - static-position rectangle uses
            // block-start inline-start alignment (CSS2.1 hypothetical box)
            let mut static_pos = calculated_positions
                .get(node_index)
                .copied()
                .unwrap_or_default();

            // Special case: If this is a fixed-position element and it has a positioned
            // parent, update static_pos to be relative to the parent's final absolute
            // position (content-box). The initial static_pos from process_out_of_flow_children
            // may include border/padding offsets, so we must always recalculate here.
            if position_type == LayoutPosition::Fixed {
                if let Some((_, parent_pos, border_left, border_top, padding_left, padding_top)) =
                    parent_info
                {
                    // Add parent's border and padding to get content-box position
                    static_pos = LogicalPosition::new(
                        parent_pos.x + border_left + padding_left,
                        parent_pos.y + border_top + padding_top,
                    );
                }
            }

            let mut final_pos = LogicalPosition::zero();

            // +spec:box-model:ea2f43 - top + margin + border + padding + height + bottom = CB
            // height +spec:box-model:b4f5b3 - vertical constraint equation for abs-pos
            // non-replaced elements +spec:positioning:16d82c - vertical dimension
            // constraint for abs-positioned non-replaced elements +spec:positioning:
            // 8f474b - §10.6.4 vertical constraint for absolutely positioned non-replaced elements
            // +spec:positioning:50218d - absolute: top margin edge offset below containing block
            // top edge top + margin-top + border-top + padding-top + height +
            // padding-bottom + border-bottom + margin-bottom + bottom = containing
            // block height
            let node_state = &ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;

            // Extract all box_props values upfront to avoid borrow conflicts with tree.get_mut()
            let (
                margin_top_val,
                margin_bottom_val,
                margin_auto,
                margin_left_val,
                margin_right_val,
                margin_left_auto_flag,
                margin_right_auto_flag,
            ) = {
                let node = &tree.nodes[node_index];
                let nbp = node.box_props.unpack();
                (
                    nbp.margin.top,
                    nbp.margin.bottom,
                    nbp.margin_auto,
                    nbp.margin.left,
                    nbp.margin.right,
                    nbp.margin_auto.left,
                    nbp.margin_auto.right,
                )
            };
            // +spec:positioning:d730e5 - CB height is independent of the abspos element, so
            // percentage heights always resolve
            let cb_height = containing_block_rect.size.height;

            let css_height = get_css_height(ctx.styled_dom, dom_id, node_state);
            // +spec:replaced-elements:7d8ba8 - §10.6.5: for absolutely positioned replaced
            // elements, height is determined first (as for inline replaced elements), so treat
            // it as "not auto" in the constraint equation even if CSS says auto.
            let node_data = &ctx.styled_dom.node_data.as_container()[dom_id];
            let is_replaced = node_data.is_sized_replaced_node();
            let height_is_auto = css_height.is_auto() && !is_replaced;
            // +spec:overflow:941a06 - resolve auto inset properties: if only one is auto, solved to
            // zero via constraint; if both auto, use static position
            let top_is_auto = offsets.top.is_none();
            let bottom_is_auto = offsets.bottom.is_none();

            // element_size is border-box (includes border + padding + content).
            // The constraint equation is:
            //   top + margin-top + border-box-height + margin-bottom + bottom = CB height
            // (border-top, padding-top, content-height, padding-bottom, border-bottom
            //  are all inside border-box-height)
            let mut used_height = element_size.height;
            // +spec:height-calculation:44939a - set auto values for margin-top/margin-bottom to 0
            // +spec:height-calculation:2f6e10 - if bottom is auto, replace auto
            // margin-top/margin-bottom with 0
            let mut used_margin_top = if margin_auto.top { 0.0 } else { margin_top_val };
            let mut used_margin_bottom = if margin_auto.bottom {
                0.0
            } else {
                margin_bottom_val
            };

            // +spec:box-model:3a9c2a - resolving auto insets: static position fallback when insets
            // are auto +spec:box-model:bd442c - weaker inset resolves to align margin
            // box with inset-modified CB edge +spec:height-calculation:93e91c - abs
            // non-replaced height: auto margin centering, single auto margin solve,
            // over-constrained ignore bottom +spec:positioning:6e7732 - §10.6.4
            // vertical constraint equation for abspos non-replaced elements
            // +spec:positioning:b63d0f - absolute positioning with top:auto uses static position
            // (change bars example) +spec:positioning:da8a0c - resolving auto insets:
            // normal alignment treated as start, so auto insets resolve to static position
            // +spec:positioning:820b22 - 10.6.4: absolutely positioned non-replaced elements
            // vertical constraint equation and 6 rules
            if top_is_auto && height_is_auto && bottom_is_auto {
                // +spec:positioning:08e0ac - absolute element with top:auto uses static position
                // (current line) +spec:positioning:aab294 - both inset properties
                // auto: resolve to static position +spec:positioning:d9bb3c -
                // hypothetical position: UA may guess static position rather than fully computing
                // hypothetical box All three auto: set top to static position,
                // height from content, solve for bottom +spec:height-calculation:
                // 51627d - auto margins to 0, top = static position, height from content (rule 3)
                // +spec:positioning:460f2f - All three auto: set top to static position, height
                // from content, solve for bottom
                final_pos.y = static_pos.y;
            } else if !top_is_auto && !height_is_auto && !bottom_is_auto {
                // +spec:overflow:fc0c9e - over-constrained abspos: auto margins minimize overflow
                // (CSS2.1 equivalent of Box Alignment 3 safe alignment)
                // +spec:positioning:88f760 - auto margins of absolutely-positioned boxes (vertical)
                // None are auto: over-constrained case
                // +spec:height-calculation:03c071 - none auto: equal auto margins, solve single
                // auto margin, or ignore bottom if over-constrained
                let top_val = offsets.top.unwrap();
                let bottom_val = offsets.bottom.unwrap();
                if margin_auto.top && margin_auto.bottom {
                    // +spec:height-calculation:5112a4 - both margin-top/bottom auto: solve with
                    // equal values
                    let available = cb_height - top_val - used_height - bottom_val;
                    let each = available / 2.0;
                    used_margin_top = each;
                    used_margin_bottom = each;
                } else if margin_auto.top {
                    used_margin_top =
                        cb_height - top_val - used_height - used_margin_bottom - bottom_val;
                } else if margin_auto.bottom {
                    used_margin_bottom =
                        cb_height - top_val - used_height - used_margin_top - bottom_val;
                }
                // else: over-constrained, ignore bottom
                final_pos.y = containing_block_rect.origin.y + top_val + used_margin_top;
            } else if top_is_auto && height_is_auto && !bottom_is_auto {
                // +spec:height-calculation:909b50 - top and height auto, bottom not auto: height
                // from BFC auto heights, solve for top Rule 1: height from content,
                // auto margins to 0, solve for top
                let bottom_val = offsets.bottom.unwrap();
                let top_val =
                    cb_height - used_margin_top - used_height - used_margin_bottom - bottom_val;
                final_pos.y = containing_block_rect.origin.y + top_val + used_margin_top;
            } else if top_is_auto && bottom_is_auto && !height_is_auto {
                // +spec:positioning:64e1ba - top+bottom auto, height not auto: set top to static
                // position, solve for bottom
                final_pos.y = static_pos.y;
            } else if height_is_auto && bottom_is_auto && !top_is_auto {
                // Rule 3: height from content, auto margins to 0, solve for bottom
                let top_val = offsets.top.unwrap();
                final_pos.y = containing_block_rect.origin.y + top_val + used_margin_top;
            } else if top_is_auto && !height_is_auto && !bottom_is_auto {
                // +spec:height-calculation:33dce8 - top auto, height and bottom not auto: solve for
                // top Rule 4: auto margins to 0, solve for top
                let bottom_val = offsets.bottom.unwrap();
                let top_val =
                    cb_height - used_margin_top - used_height - used_margin_bottom - bottom_val;
                final_pos.y = containing_block_rect.origin.y + top_val + used_margin_top;
            } else if height_is_auto && !top_is_auto && !bottom_is_auto {
                // +spec:intrinsic-sizing:566a43 - abspos auto height with non-auto insets:
                // stretch-fit size +spec:intrinsic-sizing:c7227f - except: if box
                // has aspect-ratio, ratio-dependent axis uses max-content
                let has_aspect_ratio = matches!(
                    get_aspect_ratio_property(ctx.styled_dom, dom_id, node_state),
                    MultiValue::Exact(azul_css::props::style::effects::StyleAspectRatio::Ratio(_))
                );
                let top_val = offsets.top.unwrap();
                let bottom_val = offsets.bottom.unwrap();
                if !has_aspect_ratio {
                    // solve for height from constraint equation (stretch-fit):
                    // height = cb_height - top - margin_top - margin_bottom - bottom
                    // +spec:containing-block:b3f0dd - clamp effective CB size to zero when insets
                    // exceed it (weaker inset reduced)
                    used_height =
                        (cb_height - top_val - used_margin_top - used_margin_bottom - bottom_val)
                            .max(0.0);
                }
                // else: keep content-based height (max-content) per aspect-ratio exception
                final_pos.y = containing_block_rect.origin.y + top_val + used_margin_top;
                // Update the element size with the resolved height
                if let Some(node_mut) = tree.get_mut(LayoutNodeId::new(node_index)) {
                    if let Some(ref mut size) = node_mut.used_size {
                        size.height = used_height;
                    }
                }
            } else if bottom_is_auto && !top_is_auto && !height_is_auto {
                // Rule 6: auto margins to 0, solve for bottom
                let top_val = offsets.top.unwrap();
                final_pos.y = containing_block_rect.origin.y + top_val + used_margin_top;
            } else {
                // Fallback to static position
                final_pos.y = static_pos.y;
            }

            // +spec:box-model:984243 - horizontal constraint equation for abs-pos non-replaced
            // elements +spec:positioning:3be194 - position abs replaced element after
            // establishing width Constraint: left + margin-left + border-left +
            // padding-left + width + +spec:width-calculation:1661b4 - constraint
            // equation and six rules for abs-pos horizontal (§10.3.7)
            // left + margin-left + border-left + padding-left + width +
            //   padding-right + border-right + margin-right + right = CB width
            // Since element_size.width is border-box (border + padding + content),
            // simplifies to: left + margin-left + border_box_width + margin-right + right = CB
            // width
            {
                let margin_left = margin_left_val;
                let margin_right = margin_right_val;
                let margin_left_auto = margin_left_auto_flag;
                let margin_right_auto = margin_right_auto_flag;
                let cb_width = containing_block_rect.size.width;
                let border_box_width = element_size.width;
                let left_val = offsets.left;
                let right_val = offsets.right;
                let left_is_auto = left_val.is_none();
                let right_is_auto = right_val.is_none();

                // The direction of the containing block, for the
                // over-constrained resolution: `cb_direction`, read above
                // (`containing_block_direction`).

                // +spec:replaced-elements:7d8ba8 - §10.3.8: for absolutely positioned replaced
                // elements, width is determined first (as for inline replaced), so
                // treat as "not auto" in the constraint.
                let width_is_auto =
                    get_css_width(ctx.styled_dom, dom_id, node_state).is_auto() && !is_replaced;

                if !left_is_auto && !width_is_auto && !right_is_auto {
                    // +spec:positioning:88f760 - auto margins of absolutely-positioned boxes
                    // (horizontal) +spec:width-calculation:942c77 - abs-pos
                    // non-replaced width: auto margins, over-constrained resolution
                    // None of left/width/right are auto — solve for margins or handle
                    // over-constrained +spec:width-calculation:dff69d - §10.3.7
                    // abs-pos non-replaced: none auto → equal auto margins, solve single auto
                    // margin, or over-constrained
                    let left = left_val.unwrap();
                    let right = right_val.unwrap();
                    let remaining = cb_width - left - border_box_width - right;

                    // +spec:writing-modes:9c3b40 - abspos auto margins: if negative remaining in
                    // inline axis, start margin=0, end margin gets remainder
                    if margin_left_auto && margin_right_auto {
                        // +spec:positioning:ab47b3 - auto margins can be negative in absolute
                        // positioning Both margins auto: equal values
                        // unless negative
                        let each_margin = remaining / 2.0;
                        if each_margin < 0.0 {
                            match cb_direction {
                                StyleDirection::Ltr => {
                                    final_pos.x = containing_block_rect.origin.x + left;
                                }
                                StyleDirection::Rtl => {
                                    final_pos.x = containing_block_rect.origin.x + left + remaining;
                                }
                            }
                        } else {
                            final_pos.x = containing_block_rect.origin.x + left + each_margin;
                        }
                    } else if margin_left_auto {
                        let solved_margin_left = remaining - margin_right;
                        final_pos.x = containing_block_rect.origin.x + left + solved_margin_left;
                    } else if margin_right_auto {
                        final_pos.x = containing_block_rect.origin.x + left + margin_left;
                    } else {
                        // Over-constrained: ignore right (LTR) or left (RTL)
                        match cb_direction {
                            StyleDirection::Ltr => {
                                final_pos.x = containing_block_rect.origin.x + left + margin_left;
                            }
                            StyleDirection::Rtl => {
                                let solved_left = cb_width
                                    - margin_left
                                    - border_box_width
                                    - margin_right
                                    - right;
                                final_pos.x =
                                    containing_block_rect.origin.x + solved_left + margin_left;
                            }
                        }
                    }
                } else {
                    // +spec:overflow:f323cb - auto inset: align margin box to stronger inset edge
                    // (may overflow CB) +spec:width-calculation:bbf97a - set
                    // auto margins to 0 for abspos when left/width/right has auto
                    // Set auto margins to 0, apply six rules
                    // +spec:box-model:2da091 - if either inset is auto, auto margins resolve to
                    // zero +spec:intrinsic-sizing:087b57 - abspos auto margins
                    // resolve to 0 when any inset is auto
                    // +spec:width-calculation:0c29ce - set auto margins to 0, then apply six rules
                    // for abs pos width
                    let m_left = if margin_left_auto { 0.0 } else { margin_left };
                    let m_right = if margin_right_auto { 0.0 } else { margin_right };

                    // +spec:width-calculation:2b2852 - all three auto: set auto margins to 0, use
                    // static position for left (LTR) +spec:width-calculation:
                    // c120b3 - all three of left/width/right auto: set auto margins to 0, then use
                    // direction to pick static position
                    if left_is_auto && width_is_auto && right_is_auto {
                        match cb_direction {
                            StyleDirection::Ltr => {
                                // Set left to static position, apply rule 3 (width from content,
                                // solve for right)
                                final_pos.x = static_pos.x;
                            }
                            StyleDirection::Rtl => {
                                // Set right to static position, apply rule 1 (width from content,
                                // solve for left)
                                // The static position as the flow has it, not
                                // the box's slot: a pass that did not place the
                                // box again left LAST pass's solved position in
                                // the slot, and this arm does not solve a
                                // position to itself (it comes out
                                // `static - margin-right`), so the box moved
                                // left by its right margin on every such pass.
                                // A fixed box under a positioned parent has
                                // its static position set above.
                                let static_x = if position_type == LayoutPosition::Absolute {
                                    flow_static_position(tree, calculated_positions, node_index)
                                        .map_or(static_pos.x, |flow| flow.x)
                                } else {
                                    static_pos.x
                                };
                                let static_offset = static_x - containing_block_rect.origin.x;
                                let right_static =
                                    (cb_width - static_offset - border_box_width).max(0.0);
                                let solved_left =
                                    cb_width - m_left - border_box_width - m_right - right_static;
                                final_pos.x = containing_block_rect.origin.x + solved_left + m_left;
                            }
                        }
                    } else if left_is_auto && width_is_auto && !right_is_auto {
                        // left+width auto, right not auto: width from content, solve for left
                        let right = right_val.unwrap();
                        let solved_left = cb_width - m_left - border_box_width - m_right - right;
                        final_pos.x = containing_block_rect.origin.x + solved_left + m_left;
                    } else if left_is_auto && !width_is_auto && right_is_auto {
                        // left+right auto: set left to static position (LTR)
                        final_pos.x = static_pos.x;
                    } else if !left_is_auto && width_is_auto && right_is_auto {
                        // width+right auto: position from left
                        let left = left_val.unwrap();
                        final_pos.x = containing_block_rect.origin.x + left + m_left;
                    } else if left_is_auto && !width_is_auto && !right_is_auto {
                        // left auto: solve for left
                        let right = right_val.unwrap();
                        let solved_left = cb_width - m_left - border_box_width - m_right - right;
                        final_pos.x = containing_block_rect.origin.x + solved_left + m_left;
                    } else if !left_is_auto && width_is_auto && !right_is_auto {
                        // +spec:intrinsic-sizing:566a43 - abspos auto width with non-auto insets:
                        // stretch-fit size +spec:intrinsic-sizing:c7227f -
                        // except: if box has aspect-ratio, ratio-dependent axis uses max-content
                        let has_aspect_ratio = matches!(
                            get_aspect_ratio_property(ctx.styled_dom, dom_id, node_state),
                            MultiValue::Exact(
                                azul_css::props::style::effects::StyleAspectRatio::Ratio(_)
                            )
                        );
                        let left = left_val.unwrap();
                        let right = right_val.unwrap();
                        if !has_aspect_ratio {
                            // width = cb_width - left - margin_left - margin_right - right
                            let used_width = (cb_width - left - m_left - m_right - right).max(0.0);
                            if let Some(node_mut) = tree.get_mut(LayoutNodeId::new(node_index)) {
                                if let Some(ref mut size) = node_mut.used_size {
                                    size.width = used_width;
                                }
                            }
                        }
                        // else: keep content-based width (max-content) per aspect-ratio exception
                        final_pos.x = containing_block_rect.origin.x + left + m_left;
                    } else if !left_is_auto && !width_is_auto && right_is_auto {
                        // right auto: position from left
                        let left = left_val.unwrap();
                        final_pos.x = containing_block_rect.origin.x + left + m_left;
                    } else {
                        final_pos.x = static_pos.x;
                    }
                }
            }

            // A margin note (`--azul-margin-note: outside`) stands beside
            // the multi-column container its static position is in, not in
            // the column (`margin_note_place`).
            let margin_note = (offsets.top.is_none()
                && offsets.bottom.is_none()
                && offsets.left.is_none()
                && offsets.right.is_none()
                && position_type == LayoutPosition::Absolute)
                .then(|| {
                    margin_note_place(
                        ctx.styled_dom,
                        tree,
                        calculated_positions,
                        ctx.viewport_size,
                        node_index,
                        dom_id,
                        static_pos,
                    )
                })
                .flatten();
            if let Some(note) = &margin_note {
                final_pos.x = note.x;
            }

            super::pos_set(calculated_positions, node_index, final_pos);

            // The absolute box is now at its FINAL, definite size (§10.3.7 /
            // §10.6.4) — "abspos boxes laid out in containing block after its
            // final size is determined". The in-flow pass deliberately skips
            // abs subtrees, so THIS is the one authoritative interior layout:
            // against the solved box, unconditionally (before, a collapsed-
            // child heuristic left block interiors unlaid — children of an
            // abs box simply disappeared — and the flex path let the taffy
            // root re-derive the box's own height from content, clobbering
            // the §10.6.4 stretch-fit). The solved border-box size is
            // restored after the run precisely because a formatting-context
            // root may re-derive its own size; child positions are then
            // propagated from the final box (the interior run only writes
            // warm relative positions). The abs box's used size is
            // independent of its content, so this cannot loop.
            let mut solved_size = tree.nodes[node_index].used_size.unwrap_or(element_size);
            if !tree.children(node_index).is_empty() {
                let inner = tree.nodes[node_index]
                    .box_props
                    .inner_size(solved_size, LayoutWritingMode::HorizontalTb);
                let constraints = LayoutConstraints {
                    available_size: inner,
                    writing_mode: LayoutWritingMode::HorizontalTb,
                    writing_mode_ctx: super::geometry::WritingModeContext::default(),
                    bfc_state: None,
                    text_align: TextAlign::Start,
                    containing_block_size: inner,
                    available_width_type: crate::text3::cache::AvailableSpace::Definite(
                        inner.width,
                    ),
                    fragmentainer: None,
                    column_flow: None,
                };
                // The run this box's interior was last laid out by, if the
                // box is the one it ran in and its subtree is as that run
                // left it (`cache::AbsInterior`: a dirty node below the box
                // and a visit from the parent's flow that wrote anything
                // drop the entry). Laying the interior out again would leave
                // the tree as it is, so the content height is read off the
                // entry. Only for a tracked box (`interior_is_tracked`).
                let laid_out_in = tree.nodes[node_index].box_props;
                let kept_run = ctx
                    .cache_map
                    .entries
                    .get(node_index)
                    .and_then(|entry| entry.abs_interior.as_deref().copied())
                    .filter(|run| interior_is_tracked && run.is_for(solved_size, &laid_out_in));
                // The content height of the interior, where a run gave one.
                let interior_height: Option<f32> = if let (Some(run), false) =
                    (kept_run, checks_interior_reuse(&ctx.pass_memo.settings))
                {
                    #[cfg(test)]
                    ABS_INTERIORS_REUSED.with(|n| n.set(n.get() + 1));
                    Some(run.overflow_height)
                } else {
                    // What the reuse would have kept, to compare it with
                    // what the run leaves (`checks_interior_reuse`).
                    let kept_state = kept_run.map(|_| interior_state(tree, node_index));
                    #[cfg(test)]
                    {
                        if kept_run.is_some() {
                            ABS_INTERIORS_REUSED.with(|n| n.set(n.get() + 1));
                        } else {
                            ABS_INTERIORS_LAID_OUT.with(|n| n.set(n.get() + 1));
                        }
                    }
                    let mut reflow_float_cache: std::collections::HashMap<usize, FloatingContext> =
                        std::collections::HashMap::new();
                    let interior = layout_formatting_context(
                        ctx,
                        tree,
                        text_cache,
                        node_index,
                        &constraints,
                        &mut reflow_float_cache,
                    );

                    // The interior run writes each child's position into
                    // `output.positions` but NOT into `warm.relative_position`,
                    // which `position_bfc_child_descendants` (below) reads. Without
                    // this transfer, an absolutely-positioned box's 2nd+ in-flow
                    // children all collapse onto its content-box origin — a
                    // multi-item dropdown/list draws every row on top of the first.
                    // Mirrors the flex-item transfer in taffy_bridge.rs (~L2110).
                    if let Ok(res) = &interior {
                        for (child_idx, child_pos) in &res.output.positions {
                            if let Some(child_warm) = tree.warm_mut(LayoutNodeId::new(*child_idx)) {
                                child_warm.relative_position = Some(*child_pos);
                            }
                        }
                    }
                    // A flex or grid container has taken its bar into its own layout.
                    let is_container = matches!(
                        tree.nodes[node_index].formatting_context,
                        azul_core::dom::FormattingContext::Flex
                            | azul_core::dom::FormattingContext::Grid
                    );
                    let height = interior.as_ref().ok().map(|res| {
                        let content = res.output.overflow_size;
                        if is_container {
                            return content.height;
                        }
                        let state = ctx
                            .styled_dom
                            .styled_nodes
                            .as_container()
                            .get(dom_id)
                            .map_or_default(|n| n.styled_node_state);
                        content.height
                            + super::cache::horizontal_bar_at_the_foot(
                                ctx,
                                dom_id,
                                &state,
                                content.width,
                                inner.width,
                            )
                    });
                    if let (Some(run), Some(kept_state)) = (kept_run, kept_state) {
                        assert!(
                            height.map(f32::to_bits) == Some(run.overflow_height.to_bits())
                                && kept_state == interior_state(tree, node_index),
                            "the interior of the absolutely positioned box {node_index} was read \
                             off its last run, and a run now leaves it otherwise: content height \
                             {:?} for the kept {:?}, or a size or an offset below the box moved \
                             (`cache::AbsInterior`)",
                            height,
                            run.overflow_height,
                        );
                    }
                    // What the next pass may read off this run. Stored after
                    // it: the run itself writes into the subtree.
                    if let Some(entry) = ctx.cache_map.entries.get_mut(node_index) {
                        entry.abs_interior = height.filter(|_| interior_is_tracked).map(|h| {
                            Box::new(super::cache::AbsInterior::new(solved_size, &laid_out_in, h))
                        });
                    }
                    height
                };
                interior_stands = interior_is_tracked && interior_height.is_some();

                // §10.6.4 rules 1 and 3: with height:auto and at most one
                // vertical inset, the used height IS the laid-out content
                // height — adopt it from the interior run (the pre-layout
                // value was the 0 placeholder). Rule 1 (bottom set, top
                // auto) then re-derives top with the REAL height.
                if height_is_auto && (top_is_auto || bottom_is_auto) {
                    if let Some(overflow_height) = interior_height {
                        let bp = tree.nodes[node_index].box_props.unpack();
                        // A flex or grid box's overflow size already includes its
                        // padding (taffy measures the padding box); a block's does
                        // not. Adding the padding again made an auto-height
                        // padded flex abspos box (the Toast) a padding too tall.
                        let padding_in_overflow = matches!(
                            tree.nodes[node_index].formatting_context,
                            azul_core::dom::FormattingContext::Flex
                                | azul_core::dom::FormattingContext::Grid
                        );
                        let padding = if padding_in_overflow {
                            0.0
                        } else {
                            bp.padding.top + bp.padding.bottom
                        };
                        solved_size.height = overflow_height
                            + padding
                            + bp.border.top
                            + bp.border.bottom;
                        if top_is_auto && !bottom_is_auto {
                            let bottom_val = offsets.bottom.unwrap_or(0.0);
                            let top_val = cb_height
                                - used_margin_top
                                - solved_size.height
                                - used_margin_bottom
                                - bottom_val;
                            final_pos.y =
                                containing_block_rect.origin.y + top_val + used_margin_top;
                            super::pos_set(calculated_positions, node_index, final_pos);
                        }
                    }
                }

                if let Some(node_mut) = tree.get_mut(LayoutNodeId::new(node_index)) {
                    node_mut.used_size = Some(solved_size);
                }
                let bp = tree.nodes[node_index].box_props.unpack();
                // An SVG `<text>` is placed by its own attributes, not by CSS
                // insets: its first baseline at its `x` / `y` through its
                // `<svg>`'s mapping (`solver3::svg`) - in the `<svg>`'s padding
                // box, where its absolutely positioned content is placed.
                if let Some(mapping) = super::svg::text_mapping(ctx.styled_dom, tree, dom_id) {
                    let (x, y) = super::svg::text_anchor(ctx.styled_dom, dom_id);
                    let (px, py) = mapping.apply(x, y);
                    let baseline = tree
                        .warm(LayoutNodeId::new(node_index))
                        .and_then(|w| w.baseline)
                        .unwrap_or(0.0);
                    #[allow(clippy::cast_possible_truncation)] // window-logical px
                    {
                        final_pos = LogicalPosition::new(
                            containing_block_rect.origin.x + px as f32 - bp.border.left - bp.padding.left,
                            containing_block_rect.origin.y + py as f32
                                - baseline
                                - bp.border.top
                                - bp.padding.top,
                        );
                    }
                    super::pos_set(calculated_positions, node_index, final_pos);
                }
                let content_pos = LogicalPosition::new(
                    final_pos.x + bp.border.left + bp.padding.left,
                    final_pos.y + bp.border.top + bp.padding.top,
                );
                crate::solver3::cache::position_bfc_child_descendants(
                    tree,
                    node_index,
                    content_pos,
                    calculated_positions,
                );
                // ...which are the flow's positions: the relatively
                // positioned boxes below the box are shifted from them, and
                // then the sticky ones.
                shift_relative_descendants(
                    ctx,
                    tree,
                    calculated_positions,
                    viewport,
                    node_index,
                    &mut boxes_below,
                );
                if let Some((scroll_offsets, constraints)) = sticky.as_mut() {
                    shift_sticky_descendants(
                        ctx,
                        tree,
                        calculated_positions,
                        scroll_offsets,
                        viewport,
                        &boxes_below,
                        constraints,
                    );
                }
            }

            let is_margin_note = margin_note.is_some();
            // Two margin notes on one side of a container do not overlap:
            // the later one stands below the earlier ones it would cover.
            // (CSS has no rule for boxes placed like this; a choice of this
            // engine.) Its height is final only now.
            if let Some(note) = margin_note {
                let height = tree.nodes[node_index].used_size.map_or(0.0, |s| s.height);
                let mut top = final_pos.y;
                // The notes placed so far, from the top: each one this note
                // would cover pushes it below itself.
                let mut earlier: Vec<(f32, f32)> = margin_notes
                    .iter()
                    .filter(|m| m.container == note.container && m.left == note.left)
                    .map(|m| (m.top, m.bottom))
                    .collect();
                earlier.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (earlier_top, earlier_bottom) in earlier {
                    if top < earlier_bottom && top + height > earlier_top {
                        top = earlier_bottom;
                    }
                }
                margin_notes.push(PlacedMarginNote {
                    container: note.container,
                    left: note.left,
                    top,
                    bottom: top + height,
                });
                if top != final_pos.y {
                    final_pos.y = top;
                    super::pos_set(calculated_positions, node_index, final_pos);
                    let bp = tree.nodes[node_index].box_props.unpack();
                    crate::solver3::cache::position_bfc_child_descendants(
                        tree,
                        node_index,
                        LogicalPosition::new(
                            final_pos.x + bp.border.left + bp.padding.left,
                            final_pos.y + bp.border.top + bp.padding.top,
                        ),
                        calculated_positions,
                    );
                    shift_relative_descendants(
                        ctx,
                        tree,
                        calculated_positions,
                        viewport,
                        node_index,
                        &mut boxes_below,
                    );
                    if let Some((scroll_offsets, constraints)) = sticky.as_mut() {
                        shift_sticky_descendants(
                            ctx,
                            tree,
                            calculated_positions,
                            scroll_offsets,
                            viewport,
                            &boxes_below,
                            constraints,
                        );
                    }
                }
            }

            // What the next pass may place this box from
            // (`cache::AbsPlacement`), and the check of what this pass would
            // have placed it from (`checks_interior_reuse`). Kept with the
            // interior's entry, so only for a box whose interior stands; not
            // for a fixed box, a margin note (placed among the notes before
            // it) or an SVG text (placed by its attributes).
            let solved_now = tree.nodes[node_index].used_size;
            if let Some(kept) = kept_placement {
                assert!(
                    (final_pos.x.to_bits(), final_pos.y.to_bits()) == kept.final_bits
                        && solved_now.map(|s| (s.width.to_bits(), s.height.to_bits()))
                            == Some(kept.solved_bits),
                    "the absolutely positioned box {node_index} was placed from its last solve \
                     at {:?} with the size {:?}, and solving it now gives {:?} and {:?}: an \
                     input of the solve is missing in `cache::AbsPlacement`",
                    kept.final_position(),
                    kept.solved_size(),
                    final_pos,
                    solved_now,
                );
            }
            let placement = (interior_stands
                && position_type == LayoutPosition::Absolute
                && !is_margin_note
                && super::svg::text_scale(ctx.styled_dom, tree, node_index).is_none()
                && super::svg::text_mapping(ctx.styled_dom, tree, dom_id).is_none())
            .then_some(solved_now)
            .flatten()
            .map(|size| {
                let props = tree.nodes[node_index].box_props;
                super::cache::AbsPlacement {
                    containing_block: placement_inputs.0,
                    viewport: placement_inputs.1,
                    rtl: placement_inputs.2,
                    margin_auto: [
                        props.margin_auto.top,
                        props.margin_auto.right,
                        props.margin_auto.bottom,
                        props.margin_auto.left,
                    ],
                    static_bits: (static_pos.x.to_bits(), static_pos.y.to_bits()),
                    final_bits: (final_pos.x.to_bits(), final_pos.y.to_bits()),
                    solved_bits: (size.width.to_bits(), size.height.to_bits()),
                }
            });
            if let Some(run) = ctx
                .cache_map
                .entries
                .get_mut(node_index)
                .and_then(|entry| entry.abs_interior.as_deref_mut())
            {
                run.placement = placement;
            }
        }
    }
}

/// Where a margin note goes: beside which container, on which side.
struct MarginNotePlace {
    /// The multi-column container (its layout index).
    container: usize,
    /// On the container's left side (else its right).
    left: bool,
    /// The note's border-box left edge.
    x: f32,
}

/// A margin note that has its place, for the ones after it.
struct PlacedMarginNote {
    container: usize,
    left: bool,
    top: f32,
    bottom: f32,
}

/// The place of the MARGIN NOTE at `node_index`, if it is one.
///
/// An extension of this engine, no CSS (CSS Page Floats has
/// `float-reference` and floats to the block or inline start or end of a
/// page or column, nothing that stands outside a multi-column container on
/// the side of one of its columns): an absolutely positioned box with all
/// insets `auto` and the custom property `--azul-margin-note: outside`,
/// whose static position (CSS 2.1 10.3.7 / 10.6.4) lies inside a
/// multi-column block container, stands OUTSIDE that container, beside the
/// column its static position is in:
///
/// - for a column in the left half of the container its right border edge is `gap` left of the
///   container's left border edge, for any other column its left border edge is `gap` right of
///   the container's right border edge. (With two columns: the left column's notes left, the
///   right column's right. For more than two, and for a middle column, "the half its centre is
///   in, the middle to the right" is a choice.)
/// - `gap` is `--azul-margin-note-gap`, a length in px; 12px when it is not set or not a px
///   length (a choice).
/// - its block position stays its static position: the line of its anchor.
///
/// The container is the nearest multi-column ancestor of the box. A box
/// whose static position is not inside that container's content box (a box
/// inside a margin note, which inherits the property) is none.
fn margin_note_place(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    calculated_positions: &super::PositionVec,
    viewport_size: LogicalSize,
    node_index: usize,
    dom_id: NodeId,
    static_pos: LogicalPosition,
) -> Option<MarginNotePlace> {
    let node_state = &styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
    let gap = super::getters::margin_note_gap(styled_dom, dom_id, node_state)?;

    // The nearest multi-column ancestor.
    let mut ancestor = tree.nodes[node_index].parent;
    let mut container = None;
    // At most one step per box: a malformed parent chain cannot loop.
    for _ in 0..tree.nodes.len() {
        let Some(index) = ancestor else { break };
        let node = tree.get(LayoutNodeId::new(index))?;
        if super::multicol::is_multicol_box(styled_dom, node.dom_node_id) {
            container = Some(index);
            break;
        }
        ancestor = node.parent;
    }
    let container = container?;
    let node = tree.get(LayoutNodeId::new(container))?;
    let container_dom = node.dom_node_id?;
    let pos = super::pos_get(calculated_positions, container)?;
    let size = node.used_size?;
    let bp = node.box_props.unpack();
    let content_left = pos.x + bp.border.left + bp.padding.left;
    let content_width =
        size.width - bp.border.left - bp.border.right - bp.padding.left - bp.padding.right;
    let content_top = pos.y + bp.border.top + bp.padding.top;
    let content_bottom = pos.y + size.height - bp.border.bottom - bp.padding.bottom;
    if !(static_pos.x >= content_left - 0.01
        && static_pos.x <= content_left + content_width + 0.01
        && static_pos.y >= content_top - 0.01
        && static_pos.y <= content_bottom + 0.01)
    {
        return None;
    }
    let container_state = &styled_dom.styled_nodes.as_container()[container_dom].styled_node_state;
    let geometry = super::multicol::column_style(
        styled_dom,
        container_dom,
        container_state,
        viewport_size,
    )?
    .geometry(content_width);
    let rtl = matches!(
        get_direction_property(styled_dom, container_dom, container_state),
        MultiValue::Exact(azul_css::props::style::StyleDirection::Rtl)
    );
    // The column the static position is in: the one whose box, with the
    // gap after it, holds it. (On paged media the columns of every row
    // stand at the same places across the container.)
    let rel_x = static_pos.x - content_left;
    let column = (0..geometry.count as usize).min_by(|&a, &b| {
        let distance = |k: usize| {
            let left = geometry.column_x(k, content_width, rtl);
            if rel_x < left {
                left - rel_x
            } else {
                (rel_x - (left + geometry.width)).max(0.0)
            }
        };
        distance(a).total_cmp(&distance(b))
    })?;
    let column_centre = geometry.column_x(column, content_width, rtl) + geometry.width / 2.0;
    let left = column_centre < content_width / 2.0 - 0.01;
    let width = tree.nodes[node_index].used_size.map_or(0.0, |s| s.width);
    let x = if left {
        pos.x - gap - width
    } else {
        pos.x + size.width + gap
    };
    Some(MarginNotePlace { container, left, x })
}

/// Sizes and lays out the footnote at `node_index` (`getters::is_footnote`)
/// and parks it at its anchor.
///
/// CSS Generated Content for Paged Media, "Footnotes": the footnote "is
/// removed from the flow" and goes to the footnote area, which by default
/// is "at the bottom of the page" and as wide as the page area. So its
/// containing block is the page's content area - `viewport`, the canvas a
/// paged layout is made on - and it is a block of it: its width is what the
/// containing block leaves its margins, borders and padding (CSS 2.1
/// 10.3.3), its height that of its content.
///
/// Which page that is the layout does not know: the pages are cut from the
/// finished canvas. The box is PARKED at the left edge of the page area, at
/// the block offset of its static position (CSS 2.1 10.6.4) - the line or
/// the place in the block flow it was taken out of, its ANCHOR. The page
/// break analysis and the page slicer (`solver3::footnotes`) take it from
/// there: the display items of the box are left out where it is parked and
/// drawn at the bottom of the page its anchor lands on.
fn place_footnote<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    text_cache: &mut TextLayoutCache,
    calculated_positions: &mut super::PositionVec,
    viewport: LogicalRect,
    node_index: usize,
    dom_id: NodeId,
) {
    let intrinsic = tree
        .warm(LayoutNodeId::new(node_index))
        .and_then(|w| w.intrinsic_sizes)
        .unwrap_or_default();
    let bp = tree.nodes[node_index].box_props.unpack();
    // The notes stand in the content box of the footnote area: the page's
    // content area less the area's own horizontal padding.
    let area = crate::solver3::footnotes::footnote_area(ctx.styled_dom, viewport.size).0;
    let viewport = LogicalRect::new(
        LogicalPosition::new(viewport.origin.x + area.padding_left, viewport.origin.y),
        LogicalSize::new(
            (viewport.size.width - area.padding_left - area.padding_right).max(0.0),
            viewport.size.height,
        ),
    );
    let Ok(mut size) = crate::solver3::sizing::calculate_used_size_for_node(
        ctx.styled_dom,
        Some(dom_id),
        &crate::solver3::geometry::ContainingBlock::definite(viewport.size),
        intrinsic,
        &bp,
        &ctx.viewport_size,
    ) else {
        return;
    };
    let anchor_y =
        super::pos_get(calculated_positions, node_index).map_or(viewport.origin.y, |p| p.y);
    let pos = LogicalPosition::new(viewport.origin.x + bp.margin.left, anchor_y);
    super::pos_set(calculated_positions, node_index, pos);
    if let Some(node) = tree.get_mut(LayoutNodeId::new(node_index)) {
        node.used_size = Some(size);
    }
    if tree.children(node_index).is_empty() {
        return;
    }
    // Its interior, at its final width (as for an absolute box in
    // `position_out_of_flow_elements`: the in-flow pass skips the subtree).
    let inner = tree.nodes[node_index]
        .box_props
        .inner_size(size, LayoutWritingMode::HorizontalTb);
    let constraints = LayoutConstraints {
        available_size: inner,
        writing_mode: LayoutWritingMode::HorizontalTb,
        writing_mode_ctx: super::geometry::WritingModeContext::default(),
        bfc_state: None,
        text_align: TextAlign::Start,
        containing_block_size: inner,
        available_width_type: crate::text3::cache::AvailableSpace::Definite(inner.width),
        fragmentainer: None,
        column_flow: None,
    };
    let mut float_cache: std::collections::HashMap<usize, FloatingContext> =
        std::collections::HashMap::new();
    let interior = layout_formatting_context(
        ctx,
        tree,
        text_cache,
        node_index,
        &constraints,
        &mut float_cache,
    );
    if let Ok(res) = &interior {
        for (child_idx, child_pos) in &res.output.positions {
            if let Some(warm) = tree.warm_mut(LayoutNodeId::new(*child_idx)) {
                warm.relative_position = Some(*child_pos);
            }
        }
        // `height: auto`: the height of its content (a specified height
        // stays, `calculate_used_size_for_node` resolved it).
        let node_state = &ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
        let height_is_auto =
            get_css_height(ctx.styled_dom, dom_id, node_state).is_auto();
        if height_is_auto {
            size.height =
                res.output.overflow_size.height + bp.padding.top + bp.padding.bottom
                    + bp.border.top
                    + bp.border.bottom;
        }
    }
    if let Some(node) = tree.get_mut(LayoutNodeId::new(node_index)) {
        node.used_size = Some(size);
    }
    let content_pos = LogicalPosition::new(
        pos.x + bp.border.left + bp.padding.left,
        pos.y + bp.border.top + bp.padding.top,
    );
    crate::solver3::cache::position_bfc_child_descendants(
        tree,
        node_index,
        content_pos,
        calculated_positions,
    );
}

/// The shift `position: relative` gives a box with the resolved insets
/// `offsets` in a containing block of `direction` (CSS 2.2 9.4.3). The one
/// rule: for boxes ([`adjust_relative_positions`]) and for the text of
/// inline boxes ([`inline_relative_offset`]).
// +spec:positioning:5eb813 - relative positioning offsets contents from normal flow
// position +spec:positioning:a2e5f1 - relative positioning shifts element from
// static position (vs absolute/float) top/bottom/left/right offsets are applied
// relative to the static position.
//
// +spec:positioning:218b50 - Relative positioning: top=-bottom, left=-right,
// direction-dependent resolution, top wins over bottom According to CSS 2.1 Section
// 9.4.3:
// - For `top` and `bottom`: if both are specified, `top` wins and `bottom` is ignored
// - For `left` and `right`: depends on direction (ltr/rtl)
//   - In LTR: if both specified, `left` wins and `right` is ignored
//   - In RTL: if both specified, `right` wins and `left` is ignored
//
// +spec:overflow:53dffd - both left/right auto → used values are 0, boxes stay in original
// position +spec:positioning:5a099e - negative offsets can cause overlapping (no
// clamping applied) +spec:positioning:d189de - bottom offset for relative
// positioning is with respect to the box's own bottom edge +spec:positioning:d80f47
// - opposing inset values are negations: top wins over bottom, left/right per direction
// +spec:positioning:ecc27c - relative positioning: left/right move box horizontally without
// changing size, left = -right +spec:positioning:50218d - relative: offset from
// static position (top edges of box itself) both auto → 0; one auto → negative of
// other; neither auto → bottom ignored (top wins) +spec:positioning:ac768b -
// relative positioning: both auto→0, one auto→neg of other, neither→top wins;
// direction-aware left/right +spec:positioning:e3727e - top/bottom: both auto→0,
// one auto→negative of other, neither auto→bottom ignored Vertical positioning:
// `top` takes precedence over `bottom`
pub(crate) fn relative_shift(
    offsets: &PositionOffsets,
    direction: azul_css::props::style::StyleDirection,
) -> LogicalPosition {
    use azul_css::props::style::StyleDirection;

    let dy = match (offsets.top, offsets.bottom) {
        (Some(top), _) => top,
        (None, Some(bottom)) => -bottom,
        (None, None) => 0.0,
    };
    // +spec:containing-block:6d4fb1 - over-constrained relative positioning: ltr→left wins,
    // rtl→right wins
    let dx = match direction {
        StyleDirection::Ltr => match (offsets.left, offsets.right) {
            (Some(left), _) => left,
            // +spec:overflow:fb426c - left auto: used value is minus the value of right
            (None, Some(right)) => -right,
            (None, None) => 0.0,
        },
        StyleDirection::Rtl => match (offsets.right, offsets.left) {
            (Some(right), _) => -right,
            (None, Some(left)) => left,
            (None, None) => 0.0,
        },
    };
    LogicalPosition::new(dx, dy)
}

/// How far `position: relative` moves the content of DOM node `node` that
/// the line layout of the inline formatting context rooted at `ifc_root`
/// paints - a text run, an inline box's background and border: the shifts
/// of every relatively positioned non-atomic INLINE box enclosing it (the
/// node itself included) added up, each box shifted from where its parent
/// box put it (CSS 2.2 9.4.3: "once a box has been laid out according to
/// the normal flow ... it may be shifted relative to this position", its
/// content with it, no other box with it).
///
/// The walk ends at `ifc_root` (the DOM node whose style the IFC root
/// resolves, `fc::ifc_root_style_dom_id`) or at the first ancestor that is
/// no inline box: the block container of the lines, the containing block
/// whose content box `cb_size` the percentages resolve against and whose
/// `direction` decides between `left` and `right`. Its own shift is not
/// added: it moves as a box ([`adjust_relative_positions`]) and its lines
/// with it. That pass moves BOXES and never reaches the text of an inline
/// box, which is painted from the lines - the display list adds this
/// (pdfocr engine issue 2). Zero, after a lookup or two, for text in no
/// relatively positioned inline box.
pub(crate) fn inline_relative_offset(
    styled_dom: &StyledDom,
    node: NodeId,
    ifc_root: NodeId,
    cb_size: LogicalSize,
    viewport_size: LogicalSize,
) -> LogicalPosition {
    use azul_css::props::{layout::LayoutDisplay, style::StyleDirection};

    let hierarchy = styled_dom.node_hierarchy.as_container();
    let node_data = styled_dom.node_data.as_container();
    let mut shifted: Vec<NodeId> = Vec::new();
    let mut block = None;
    let mut current = Some(node);
    while let Some(id) = current {
        if id == ifc_root {
            block = Some(id);
            break;
        }
        // A node the DOM does not have (a run of a text edit that outlived the DOM it was typed in
        // names one) shifts nothing: a checked lookup, never an index that can panic in the layout pass.
        let Some(data) = node_data.get(id) else {
            return LogicalPosition::zero();
        };
        if !matches!(data.get_node_type(), NodeType::Text(_)) {
            let display =
                get_display_property(styled_dom, Some(id)).unwrap_or(LayoutDisplay::Inline);
            if !super::getters::is_inline_box_display(display) {
                block = Some(id);
                break;
            }
            if get_position_type(styled_dom, Some(id)) == LayoutPosition::Relative {
                shifted.push(id);
            }
        }
        current = hierarchy.get(id).and_then(azul_core::styled_dom::NodeHierarchyItem::parent_id);
    }
    if shifted.is_empty() {
        return LogicalPosition::zero();
    }
    let direction = block
        .and_then(|b| {
            let nodes = styled_dom.styled_nodes.as_container();
            let state = &nodes.get(b)?.styled_node_state;
            match get_direction_property(styled_dom, b, state) {
                MultiValue::Exact(d) => Some(d),
                _ => None,
            }
        })
        .unwrap_or(StyleDirection::Ltr);
    shifted.iter().fold(LogicalPosition::zero(), |sum, &id| {
        let offsets = resolve_position_offsets(styled_dom, Some(id), cb_size, viewport_size);
        let shift = relative_shift(&offsets, direction);
        LogicalPosition::new(sum.x + shift.x, sum.y + shift.y)
    })
}

// +spec:positioning:5b0d7f - relative positioning: offset from normal flow position, siblings
// unaffected +spec:positioning:8afbe2 - Relative positioning preserves normal flow size and space;
// only visual offset applied after layout +spec:positioning:3502d5 - relative and absolute
// positioning supported for combined use +spec:positioning:b22222 - relative positioning: offset
// from static position, purely visual effect +spec:positioning:b814b6 - relative/absolute/fixed
// positioning scheme (CSS Positioned Layout Module Level 3)
/// Final pass to shift relatively positioned elements from their static flow position.
// +spec:block-formatting-context:60ccf9 - relative positioning shifts inline boxes as a unit after
// normal flow +spec:display-property:17239f - relative positioning offsets element after normal
// flow; abspos elements taken out of flow +spec:positioning:cbe066 - relative positioning
// implementation
///
/// Resolves percentage-based offsets for `top`, `left`, etc.
/// For relatively positioned elements, percentages are
/// relative to the dimensions of the parent element's content box.
// +spec:positioning:2d8e15 - relative positioning shifts elements as a unit after normal flow
// without affecting surrounding content
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
pub fn adjust_relative_positions<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &mut super::PositionVec,
    viewport: LogicalRect, // The viewport is needed if the root element is relative.
) {
    adjust_relative_positions_of(ctx, tree, calculated_positions, viewport, None);
}

/// [`adjust_relative_positions`] for the boxes this pass placed.
///
/// The shift is ADDED to the position a box has, so it may be added only to
/// a position the pass has just computed from the flow. An incremental pass
/// lays out the subtrees of its layout roots and takes every other position
/// - the roots' own included - from the pass before, where the shift is in
/// already. `placed_now[i]` says that the position of box `i` is one this
/// pass computed; `None`: all of them (a pass that lays everything out).
/// Shifting every relatively positioned box of the tree on every pass moved
/// the ones outside the re-laid subtrees by their offset again, each pass.
pub fn adjust_relative_positions_of<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &mut super::PositionVec,
    viewport: LogicalRect, // The viewport is needed if the root element is relative.
    placed_now: Option<&[bool]>,
) {
    // NOTE: returns `()` (not `Result<()>`). This fn is Ok-always — its only `?` are on `Option`
    // inside `.and_then` closures, never propagating to the fn body. The previous `Result<(),
    // LayoutError>` return forced the `?` at the call site to read an Ok-niche discriminant, which
    // the remill→wasm lift mis-lowers (per-build, ASLR-dependent) → a FALSE Err that aborted the
    // whole layout in the web backend (rect=0). Matches sibling reposition_* fns that return ().
    // Every box of the tree in ascending index, but (a position kept from
    // the pass before has its shift in it) the ones this pass did not place.
    let mut shifted = Vec::new();
    let mut walk = Vec::new();
    shift_relatively_positioned(
        ctx,
        tree,
        calculated_positions,
        viewport,
        (0..tree.nodes.len()).filter(|&node_index| {
            placed_now.is_none_or(|placed| placed.get(node_index).copied().unwrap_or(false))
        }),
        &mut shifted,
        &mut walk,
    );
}

/// How many positions the relative step wrote on this thread - a shifted
/// box's own and those of the boxes below it: what the size sweep of
/// `audit_tests::a3_solver` reads (A3-solver-27).
#[cfg(test)]
// Test instrumentation: a count kept per test thread, built only under cfg(test).
thread_local! {
    pub(crate) static RELATIVE_SHIFT_VISITS: core::cell::Cell<usize> =
        const { core::cell::Cell::new(0) };
}

/// A relatively positioned box that is shifted: its layout index, its
/// offset, and whether a walk has moved its subtree by it
/// ([`shift_relatively_positioned`]).
type ShiftedBox = (usize, LogicalPosition, bool);

/// The relative step for the boxes `candidates` (in ascending layout index):
/// each of them that is relatively positioned with an offset moves by it,
/// with everything below it (CSS 2.2 9.4.3: the box is shifted as a unit;
/// positions are absolute).
///
/// ONE walk per outermost shifted box. A box below several shifted boxes
/// takes their offsets one after the other on the way down, outermost
/// first - the additions the step always made, in the order it made them
/// (bit for bit: `(p + d1) + d2`, never `p + (d1 + d2)`) - where each
/// shifted box used to walk its whole subtree again: a box nested k
/// shifted boxes deep was visited k times, a chain of n of them n * n / 2
/// times. What is left per box is one addition per shifted box around it.
///
/// `shifted` and `walk` are scratch.
fn shift_relatively_positioned<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &mut super::PositionVec,
    viewport: LogicalRect,
    candidates: impl Iterator<Item = usize>,
    shifted: &mut Vec<ShiftedBox>,
    walk: &mut Vec<(usize, usize)>,
) {
    // The offsets depend on the boxes' styles and on their parents' sizes,
    // not on any position: all of them first.
    shifted.clear();
    for node_index in candidates {
        if let Some(offset) = relative_offset_of(ctx, tree, viewport, node_index) {
            // (A box without a slot moved nothing, and nothing below it.)
            if node_index < calculated_positions.len() {
                shifted.push((node_index, offset, false));
            }
        }
    }
    if shifted.is_empty() {
        return;
    }
    // The offsets of the shifted boxes around the box the walk stands on,
    // outermost first.
    let mut around: Vec<LogicalPosition> = Vec::new();
    for at in 0..shifted.len() {
        if shifted[at].2 {
            // Inside a shifted box before it: that box's walk moved it.
            continue;
        }
        around.clear();
        walk.clear();
        walk.push((shifted[at].0, 0));
        // An entry: a box, and how many offsets its parent stands under.
        while let Some((node_index, outer)) = walk.pop() {
            around.truncate(outer);
            // Its own offset, unless a walk of its own applied it already
            // (a shifted box that comes before the one around it).
            if let Ok(found) = shifted.binary_search_by_key(&node_index, |entry| entry.0) {
                if !shifted[found].2 {
                    shifted[found].2 = true;
                    around.push(shifted[found].1);
                }
            }
            #[cfg(test)]
            RELATIVE_SHIFT_VISITS.with(|n| n.set(n.get() + 1));
            if let Some(position) = calculated_positions.get_mut(node_index) {
                for offset in &around {
                    position.x += offset.x;
                    position.y += offset.y;
                }
            }
            if !around.is_empty() {
                let inner = around.len();
                walk.extend(tree.children(node_index).iter().map(|&child| (child, inner)));
            }
        }
    }
}

/// The offset the box at `node_index` is shifted by if it is relatively
/// positioned (`None`: it is not, or it is a table part `position` does not
/// apply to, or its offset is zero).
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
fn relative_offset_of<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    viewport: LogicalRect,
    node_index: usize,
) -> Option<LogicalPosition> {
    use azul_css::props::style::StyleDirection;
    let node = tree.nodes.get(node_index)?;
    let position_type = get_position_type(ctx.styled_dom, node.dom_node_id);

    // +spec:block-formatting-context:faa1cf - static boxes: top/right/bottom/left do not apply
    // Early continue for non-relative positioning
    // +spec:overflow:cfb09a - a sticky box's insets are no offset: they are the edges it
    // keeps from its scrollport (`adjust_sticky_positions`), so where normal flow already
    // put it inside them it stays. Shifted here too, a folder head with `top: 20px` under
    // a 20px column header sat 20px low in an unscrolled list.
    if position_type != LayoutPosition::Relative {
        return None;
    }

    // +spec:table-layout:6cb73b - position:relative effect on table elements is undefined; skip
    // them +spec:table-layout:718f91 - relative positioning on table-row/row-group
    // shifts all contents
    {
        use azul_css::props::layout::LayoutDisplay;
        let display = get_display_property(ctx.styled_dom, node.dom_node_id);
        if let MultiValue::Exact(d) = display {
            // +spec:positioning:4614dd - position does not apply to table-column-group or
            // table-column boxes Table-row and row-group elements DO support
            // relative positioning: the shift affects all contents including
            // cells originating in the row. Table-column, table-column-group,
            // table-cell, and table-caption do not.
            if matches!(
                d,
                LayoutDisplay::TableColumnGroup
                    | LayoutDisplay::TableColumn
                    | LayoutDisplay::TableCell
                    | LayoutDisplay::TableCaption
            ) {
                return None;
            }
        }
    }

    // Determine the containing block size for resolving percentages.
    // For `position: relative`, this is the parent's content box size.
    let containing_block_size = node
        .parent
        .and_then(|parent_idx| tree.get(LayoutNodeId::new(parent_idx)))
        .map_or(viewport.size, |parent_node| {
            // Get parent's writing mode to correctly calculate its inner (content) size.
            let parent_wm = parent_node
                .dom_node_id
                .map_or_default(|pid| {
                    let ps = &ctx.styled_dom.styled_nodes.as_container()[pid].styled_node_state;
                    get_writing_mode(ctx.styled_dom, pid, ps).unwrap_or_default()
                });
            let parent_used_size = parent_node.used_size.unwrap_or_default();
            parent_node
                .box_props
                .inner_size(parent_used_size, parent_wm)
        });

    // +spec:positioning:418c74 - inset percentages resolve against containing block size per
    // axis; auto is unconstrained
    let offsets = resolve_position_offsets(
        ctx.styled_dom,
        node.dom_node_id,
        containing_block_size,
        viewport.size,
    );

    // +spec:positioning:1732e8 - left/right for relatively positioned elements determined by
    // 9.4.3 rules Spec: "If the 'direction' property of the containing block is 'ltr',
    // the value of 'left' wins" Get the direction of the containing block (parent), not
    // the element itself
    let cb_direction = node
        .parent
        .and_then(|parent_idx| tree.get(LayoutNodeId::new(parent_idx)))
        .and_then(|parent_node| {
            let parent_dom_id = parent_node.dom_node_id?;
            let parent_state =
                &ctx.styled_dom.styled_nodes.as_container()[parent_dom_id].styled_node_state;
            match get_direction_property(ctx.styled_dom, parent_dom_id, parent_state) {
                MultiValue::Exact(v) => Some(v),
                _ => None,
            }
        })
        .unwrap_or(StyleDirection::Ltr);
    // The one rule for the shift, shared with the text of relatively
    // positioned INLINE boxes, which this pass does not reach
    // (`inline_relative_offset`).
    let LogicalPosition {
        x: delta_x,
        y: delta_y,
    } = relative_shift(&offsets, cb_direction);

    // +spec:overflow:f1e1ce - relative positioning may cause overflow:auto/scroll boxes to need
    // scrollbars Only apply the shift if there is a non-zero delta.
    if delta_x == 0.0 && delta_y == 0.0 {
        return None;
    }
    debug_log!(
        ctx,
        "Relative element #{} is shifted by ({}, {})",
        node_index,
        delta_x,
        delta_y
    );
    // The box is shifted AS A UNIT (CSS 2.2 9.4.3): its contents go with it
    // (`shift_relatively_positioned`).
    // +spec:table-layout:ec2600 - for table-row-group, table-header-group,
    // table-footer-group, or table-row, the relative shift affects all contents
    // of the box including table cells.
    // Only table rows used to drag their subtree: a relatively positioned block
    // moved and left its content behind (E2E-C, AzReader's page 2 repeated the
    // chapter's start: the column under `position: relative; top: -502px` stayed).
    Some(LogicalPosition::new(delta_x, delta_y))
}

/// The relative shifts of the boxes below the absolutely positioned box
/// `abs_index`, after the positioning pass placed that box: it derives every
/// position below the box from the flow again
/// (`cache::position_bfc_child_descendants`), and the shifts
/// [`adjust_relative_positions_of`] had added went with what it overwrote - a
/// relatively positioned box inside an absolutely positioned one stood
/// unshifted. In ascending layout index, the order of that pass (an outer
/// box's shift before an inner one's). `boxes` is scratch.
fn shift_relative_descendants<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &mut super::PositionVec,
    viewport: LogicalRect,
    abs_index: usize,
    boxes: &mut Vec<usize>,
) {
    boxes.clear();
    boxes.extend_from_slice(tree.children(abs_index));
    let mut next = 0;
    while let Some(&index) = boxes.get(next) {
        next += 1;
        boxes.extend_from_slice(tree.children(index));
    }
    boxes.sort_unstable();
    let mut shifted = Vec::new();
    let mut walk = Vec::new();
    shift_relatively_positioned(
        ctx,
        tree,
        calculated_positions,
        viewport,
        boxes.iter().copied(),
        &mut shifted,
        &mut walk,
    );
}

// +spec:overflow:bac4e5 - sticky view rectangle from inset properties relative to nearest
// scrollport

/// The scrollport the sticky box at `node_index` sticks to, how far that
/// box has scrolled, and the node whose offset that is (`None` where no
/// frame moves it): its NEAREST SCROLL CONTAINER by containing block - the
/// innermost CSS scroll container of its `ScrollChain` (`hidden | scroll |
/// auto`: a program scrolls an `overflow: hidden` box, so it is one) - as
/// the content box and the offset of that box. With none, the viewport, and
/// the page's offset (the root's entry) only when the box is painted in the
/// page: a `fixed` box is moved by no frame.
///
/// One walk for both answers. They were two walks up the LAYOUT parents
/// with two rules - the scrollport of the nearest `scroll | auto` box, the
/// offset of the nearest box with ANY entry - so a hidden box paired its
/// offset with the viewport, and a scroll box an `absolute` ancestor
/// escapes pulled the sticky box by an offset that does not move it.
///
/// Scroll ids do not exist yet at this step of layout. The chain is walked
/// with the root standing in for the viewport's frame (the id
/// `LayoutWindow::compute_scroll_ids` gives it when the page overflows):
/// that is all it takes to tell "painted in the page" from "fixed". Every
/// scroll container clips, so it is a link without an id.
///
/// `children_rect.origin` IS the offset (see
/// `ScrollManager::get_scroll_states_for_dom`), positive meaning "scrolled
/// down/right"; `parent_rect.origin` is an ABSOLUTE window coordinate and
/// is never subtracted from it (that reported a container's own y as a
/// scroll amount for every scroller below the top of the window).
fn nearest_scrollport(
    tree: &LayoutTree,
    node_index: usize,
    styled_dom: &StyledDom,
    calculated_positions: &super::PositionVec,
    viewport: LogicalRect,
    scroll_offsets: &BTreeMap<NodeId, ScrollPosition>,
) -> (LogicalRect, LogicalPosition, Option<NodeId>) {
    use azul_core::spaces::Inclusivity;

    use crate::solver3::scroll_chain::{is_css_scroll_container, ScrollChain};

    let offset_of = |node: NodeId| {
        scroll_offsets
            .get(&node)
            .map_or_else(LogicalPosition::zero, |p| p.children_rect.origin)
    };
    let root = LayoutNodeId::new(tree.root);
    let viewport_frame: std::collections::HashMap<LayoutNodeId, u64> =
        core::iter::once((root, 0)).collect();
    let chain = ScrollChain::of(
        tree,
        styled_dom,
        &viewport_frame,
        LayoutNodeId::new(node_index),
        Inclusivity::AncestorsOnly,
    );
    let Some(link) = chain
        .links
        .iter()
        .rev()
        .find(|link| link.layout_index == root || is_css_scroll_container(styled_dom, link.node))
    else {
        return (viewport, LogicalPosition::zero(), None);
    };
    let scroll_offset = offset_of(link.node);
    if !is_css_scroll_container(styled_dom, link.node) {
        // The root, standing in for the viewport.
        return (viewport, scroll_offset, Some(link.node));
    }
    let Some(scroller) = tree.get(link.layout_index) else {
        return (viewport, scroll_offset, Some(link.node));
    };
    let margin_box_pos = calculated_positions
        .get(link.layout_index.index())
        .copied()
        .unwrap_or_default();
    let border_box_size = scroller.used_size.unwrap_or_default();

    // Content-box = margin-box pos + border + padding, size - border - padding
    let pbp = scroller.box_props.unpack();
    let content_pos = LogicalPosition::new(
        margin_box_pos.x + pbp.border.left + pbp.padding.left,
        margin_box_pos.y + pbp.border.top + pbp.padding.top,
    );
    let content_size = LogicalSize::new(
        (border_box_size.width
            - pbp.border.left
            - pbp.border.right
            - pbp.padding.left
            - pbp.padding.right)
            .max(0.0),
        (border_box_size.height
            - pbp.border.top
            - pbp.border.bottom
            - pbp.padding.top
            - pbp.padding.bottom)
            .max(0.0),
    );
    (
        LogicalRect::new(content_pos, content_size),
        scroll_offset,
        Some(link.node),
    )
}

/// What `position: sticky` needs to place a box at ANY scroll offset of its
/// scroller: where normal flow put it, the insets it keeps from the
/// scrollport and the containing block it never leaves.
///
/// Layout places the box for the offsets of its pass ([`Self::baked`]); a
/// scroll after that moves no box, only the scroll frame, so the box would
/// go with the rows. The difference `shift_at(offset now) - baked` is what
/// the GPU value cache's sticky channel carries per frame
/// (`GpuStateManager::update_scrollbar_transforms`), the way a scrollbar
/// thumb follows its offset: the renderers and the hit tester read it, no
/// layout runs. Held in the box's `LayoutNodeWarm::sticky`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StickyConstraint {
    /// The node whose scroll offset moves the box (its nearest scroll
    /// container, or the root for the viewport); `None` where no frame
    /// moves it (a box under a `fixed` ancestor), so it never shifts later.
    pub scroller: Option<NodeId>,
    /// The scrollport the insets are measured from, unscrolled, in layout
    /// coordinates.
    pub scrollport: LogicalRect,
    /// The border box where normal flow put the box, before any shift.
    pub static_rect: LogicalRect,
    /// The box's margins (top, right, bottom, left): its margin box stays
    /// inside the containing block.
    pub margin: [f32; 4],
    /// The insets (top, right, bottom, left) it keeps from the scrollport;
    /// `None` for `auto`, a side it does not stick to.
    pub insets: [Option<f32>; 4],
    /// The containing block's content box, which the box never leaves.
    pub containing_block: LogicalRect,
    /// The shift layout applied, for the offsets of its pass.
    pub baked: LogicalPosition,
}

impl StickyConstraint {
    /// How far the box moves from where normal flow put it when its
    /// scroller is scrolled by `offset` (positive: down / right) - CSS
    /// Position 3 s3.4: each side with an inset keeps the border edge inside
    /// the scrollport inset by it, and the margin box stays inside the
    /// containing block.
    #[must_use]
    pub fn shift_at(&self, offset: LogicalPosition) -> LogicalPosition {
        let port = self.scrollport;
        let rect = self.static_rect;
        let [top, right, bottom, left] = self.insets;
        let [margin_top, margin_right, margin_bottom, margin_left] = self.margin;
        let mut shift_x = 0.0f32;
        let mut shift_y = 0.0f32;
        if let Some(inset) = top {
            let edge = port.origin.y + offset.y + inset;
            if rect.origin.y < edge {
                shift_y = shift_y.max(edge - rect.origin.y);
            }
        }
        if let Some(inset) = bottom {
            let edge = port.origin.y + offset.y + port.size.height - inset;
            let border_bottom = rect.origin.y + rect.size.height;
            if border_bottom > edge {
                shift_y = shift_y.min(edge - border_bottom);
            }
        }
        if let Some(inset) = left {
            let edge = port.origin.x + offset.x + inset;
            if rect.origin.x < edge {
                shift_x = shift_x.max(edge - rect.origin.x);
            }
        }
        if let Some(inset) = right {
            let edge = port.origin.x + offset.x + port.size.width - inset;
            let border_right = rect.origin.x + rect.size.width;
            if border_right > edge {
                shift_x = shift_x.min(edge - border_right);
            }
        }
        let cb = self.containing_block;
        if shift_y != 0.0 {
            let margin_box_top = rect.origin.y - margin_top + shift_y;
            let margin_box_bottom = rect.origin.y + rect.size.height + margin_bottom + shift_y;
            if margin_box_top < cb.origin.y {
                shift_y += cb.origin.y - margin_box_top;
            }
            let cb_bottom = cb.origin.y + cb.size.height;
            if margin_box_bottom > cb_bottom {
                shift_y -= margin_box_bottom - cb_bottom;
            }
        }
        if shift_x != 0.0 {
            let margin_box_left = rect.origin.x - margin_left + shift_x;
            let margin_box_right = rect.origin.x + rect.size.width + margin_right + shift_x;
            if margin_box_left < cb.origin.x {
                shift_x += cb.origin.x - margin_box_left;
            }
            let cb_right = cb.origin.x + cb.size.width;
            if margin_box_right > cb_right {
                shift_x -= margin_box_right - cb_right;
            }
        }
        LogicalPosition::new(shift_x, shift_y)
    }
}

impl StickyConstraint {
    /// The translation a scroll since the layout pass puts on the box: from where the pass placed
    /// it ([`Self::baked`]) to where it sticks with its scroller at `offset`. The identity while
    /// the scroller stands where the pass found it.
    ///
    /// The ONE definition of the value of the sticky channel of the GPU value cache. The channel is
    /// written from it per frame (`GpuStateManager::refresh_scroll_driven_transforms`) and the
    /// display list of a layout pass is built from it with the offsets of that pass, because the
    /// channel still holds the value of the pass before when the list is built. The two lists a
    /// patch is compared with then carry the same value.
    #[must_use]
    pub fn transform_at(&self, offset: LogicalPosition) -> azul_core::transform::ComputedTransform3D {
        let now = self.shift_at(offset);
        azul_core::transform::ComputedTransform3D::new_translation(
            now.x - self.baked.x,
            now.y - self.baked.y,
            0.0,
        )
    }
}

/// Adjusts positions of sticky-positioned elements based on scroll offset.
///
/// Sticky positioning works like relative positioning, but the element's position
/// is constrained by its inset properties (top/right/bottom/left) relative to the
/// nearest scrollport (scroll container ancestor). The margin box is further
/// constrained to remain within the containing block.
///
/// +spec:position-sticky:9449f1 - for sticky positioning, insets represent offsets from scrollport
/// edge +spec:position-sticky:75412d - multiple sticky boxes in same container offset independently
/// +spec:box-model:af9af8 - sticky positioning: shift element to stay within sticky view rectangle,
/// margin box constrained to containing block +spec:overflow:bac4e5 - compute sticky view
/// rectangle, clamp end-edge insets to border box size
///
/// Returns every sticky box's [`StickyConstraint`] (by layout node index),
/// which the caller keeps in the tree so a later scroll can move the box
/// without a relayout.
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
pub fn adjust_sticky_positions<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &mut super::PositionVec,
    scroll_offsets: &BTreeMap<NodeId, ScrollPosition>,
    viewport: LogicalRect,
) -> Vec<(usize, StickyConstraint)> {
    adjust_sticky_positions_of(ctx, tree, calculated_positions, scroll_offsets, viewport, None)
}

/// [`adjust_sticky_positions`] in a pass that placed only some boxes.
///
/// A sticky box is shifted from where normal flow put it, and that place is
/// kept for later scrolls ([`StickyConstraint::static_rect`]). The position
/// vector holds it only for a box the pass has just placed: an incremental
/// pass takes every other position from the pass before, shifted already.
/// `placed_now[i]` says that the position of box `i` is one this pass
/// computed from the flow (`None`: all of them); for any other box the place
/// normal flow gave it is the one its constraint of the pass before holds
/// (`LayoutNodeWarm::sticky`, still in the tree while this runs).
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
pub fn adjust_sticky_positions_of<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &mut super::PositionVec,
    scroll_offsets: &BTreeMap<NodeId, ScrollPosition>,
    viewport: LogicalRect,
    placed_now: Option<&[bool]>,
) -> Vec<(usize, StickyConstraint)> {
    // Returns no `Result`: Ok-always (its only `?` is Option-`?` in an `.and_then`
    // closure). Avoids the lift-fragile Result Ok-niche read at the call site.
    let mut constraints = Vec::new();
    for node_index in 0..tree.nodes.len() {
        let placed =
            placed_now.is_none_or(|placed| placed.get(node_index).copied().unwrap_or(false));
        if let Some(constraint) = shift_if_sticky(
            ctx,
            tree,
            calculated_positions,
            scroll_offsets,
            viewport,
            node_index,
            placed,
        ) {
            constraints.push((node_index, constraint));
        }
    }
    constraints
}

/// One step of [`adjust_sticky_positions_of`]: if the box at `node_index` is
/// sticky, it is shifted for the scroll offsets of this pass, and what a
/// later scroll needs to move it is returned. `placed_now`: the box's
/// position is one this pass computed from the flow (see there).
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
fn shift_if_sticky<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &mut super::PositionVec,
    scroll_offsets: &BTreeMap<NodeId, ScrollPosition>,
    viewport: LogicalRect,
    node_index: usize,
    placed_now: bool,
) -> Option<StickyConstraint> {
    let node = &tree.nodes[node_index];
    let position_type = get_position_type(ctx.styled_dom, node.dom_node_id);

    if position_type != LayoutPosition::Sticky {
        return None;
    }

    let dom_id = node.dom_node_id?;

    // The nearest scrollport for this sticky element, and how far it
    // has scrolled: one answer (`nearest_scrollport`).
    let (scrollport, scroll_offset, scroller) = nearest_scrollport(
        tree,
        node_index,
        ctx.styled_dom,
        calculated_positions,
        viewport,
        scroll_offsets,
    );

    // The containing block for percentage resolution is the parent's content box
    let containing_block = node
        .parent
        .and_then(|parent_idx| {
            let parent_node = tree.get(LayoutNodeId::new(parent_idx))?;
            let parent_pos = calculated_positions
                .get(parent_idx)
                .copied()
                .unwrap_or_default();
            let parent_size = parent_node.used_size.unwrap_or_default();
            let parent_wm = parent_node
                .dom_node_id
                .map_or_default(|pid| {
                    let ps = &ctx.styled_dom.styled_nodes.as_container()[pid].styled_node_state;
                    get_writing_mode(ctx.styled_dom, pid, ps).unwrap_or_default()
                });
            let pbp = parent_node.box_props.unpack();
            let content_size = pbp.inner_size(parent_size, parent_wm);
            let content_origin = LogicalPosition::new(
                parent_pos.x + pbp.border.left + pbp.padding.left,
                parent_pos.y + pbp.border.top + pbp.padding.top,
            );
            Some(LogicalRect::new(content_origin, content_size))
        })
        .unwrap_or(viewport);

    // Resolve inset properties (top, right, bottom, left)
    let offsets =
        resolve_position_offsets(ctx.styled_dom, Some(dom_id), scrollport.size, viewport.size);

    let current_pos = calculated_positions.get_mut(node_index)?;

    // Where normal flow put the box: its position, if this pass placed
    // it. Otherwise the position is the one the pass before SHIFTED, and
    // the flow's place is in that pass's constraint - exactly, while the
    // position is still that place plus that shift (bit for bit), and
    // moved along with the position when something moved the box's
    // subtree since (a sibling before it that grew).
    let kept = (!placed_now)
        .then(|| {
            tree.warm(LayoutNodeId::new(node_index))
                .and_then(|w| w.sticky.as_deref().copied())
        })
        .flatten();
    let static_pos = match kept {
        Some(before) => {
            let flow = before.static_rect.origin;
            let shifted = LogicalPosition::new(flow.x + before.baked.x, flow.y + before.baked.y);
            if shifted.x.to_bits() == current_pos.x.to_bits()
                && shifted.y.to_bits() == current_pos.y.to_bits()
            {
                flow
            } else {
                LogicalPosition::new(
                    current_pos.x - before.baked.x,
                    current_pos.y - before.baked.y,
                )
            }
        }
        None => *current_pos,
    };
    let element_size = node.used_size.unwrap_or_default();
    let nbp = node.box_props.unpack();
    let margin = &nbp.margin;
    let mut constraint = StickyConstraint {
        scroller,
        scrollport,
        static_rect: LogicalRect::new(static_pos, element_size),
        margin: [margin.top, margin.right, margin.bottom, margin.left],
        insets: [offsets.top, offsets.right, offsets.bottom, offsets.left],
        containing_block,
        baked: LogicalPosition::zero(),
    };
    let shift = constraint.shift_at(scroll_offset);
    constraint.baked = shift;
    let stood_at = *current_pos;
    if kept.is_some() || shift.x != 0.0 || shift.y != 0.0 {
        // (For a box this pass placed, `static_pos` is the position.)
        current_pos.x = static_pos.x + shift.x;
        current_pos.y = static_pos.y + shift.y;

        debug_log!(
            ctx,
            "Adjusted sticky element #{} from {:?} to {:?}",
            node_index,
            static_pos,
            *current_pos
        );
    }
    let stands_at = *current_pos;

    // The box is shifted AS A UNIT: what is inside it goes with it, as with
    // a relative shift (`shift_relatively_positioned`). Positions are
    // absolute, so every box below takes the distance the box moved in this
    // step: the whole shift for a box the pass has just placed (the boxes
    // below it stand where the flow put them), and for a box it did not
    // place the change of its shift since the pass before - nothing, while
    // its scroller stands where it stood (the boxes below it have that
    // pass's shift in their positions, or were laid out from the box's
    // shifted position in this one).
    let moved = if kept.is_some() {
        LogicalPosition::new(stands_at.x - stood_at.x, stands_at.y - stood_at.y)
    } else {
        shift
    };
    if moved.x != 0.0 || moved.y != 0.0 {
        let mut stack = tree.children(node_index).to_vec();
        while let Some(child_idx) = stack.pop() {
            if let Some(child_pos) = calculated_positions.get_mut(child_idx) {
                child_pos.x += moved.x;
                child_pos.y += moved.y;
            }
            stack.extend_from_slice(tree.children(child_idx));
        }
    }
    Some(constraint)
}

/// The sticky shifts of the boxes below an absolutely positioned box, after
/// the positioning pass placed that box and derived every position below it
/// from the flow again (`cache::position_bfc_child_descendants`): the shift
/// [`adjust_sticky_positions_of`] had applied went with what that overwrote,
/// and the constraint it kept was the one of the place the box had before
/// its parent was placed - as the relative shifts did
/// ([`shift_relative_descendants`], which runs first, as in the document's
/// passes, and leaves `boxes`: everything below the box in ascending layout
/// index). Each sticky box among them is shifted from the place the flow
/// has just given it, and its constraint is pushed onto `constraints` for
/// the caller to keep in the tree instead of the earlier one.
fn shift_sticky_descendants<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &mut super::PositionVec,
    scroll_offsets: &BTreeMap<NodeId, ScrollPosition>,
    viewport: LogicalRect,
    boxes: &[usize],
    constraints: &mut Vec<(usize, StickyConstraint)>,
) {
    for &index in boxes {
        if let Some(constraint) = shift_if_sticky(
            ctx,
            tree,
            calculated_positions,
            scroll_offsets,
            viewport,
            index,
            true,
        ) {
            constraints.push((index, constraint));
        }
    }
}

// +spec:positioning:22f165 - absolute/fixed containing block: nearest positioned ancestor's
// padding-box, or initial CB
/// Helper to find the containing block for an absolutely positioned element.
/// CSS 2.1 Section 10.1: The containing block for absolutely positioned elements
/// is the padding box of the nearest positioned ancestor.
// +spec:containing-block:10af51 - absolutely positioned element's CB is nearest positioned ancestor
// +spec:positioning:2d0dbb - containing block for abspos is padding-box of nearest positioned
// ancestor, or initial CB +spec:positioning:3ac06c - abspos positioned relative to containing block
// ignoring fragmentation breaks +spec:positioning:d7e4b4 - containing block of abspos element is
// always definite (returns concrete LogicalRect) +spec:positioning:fc9dba - containing block
// resolution for absolutely positioned boxes
///
/// Returns a `LogicalRect` representing the padding-box of the nearest
/// positioned ancestor, or the viewport (initial containing block) if none exists.
/// This is the unified entry point used by both sizing and positioning phases.
// +spec:containing-block:18ae8e - Absolute positioning: abs-pos box establishes new CB for normal
// flow and abs-pos (but not fixed) descendants +spec:containing-block:b6cb8b - containing block for
// abs-pos is nearest positioned ancestor +spec:display-property:5a39bc - containing block for
// abspos is nearest positioned ancestor or initial containing block +spec:positioning:09a0fa -
// Absolute positioning: CB is padding-box of nearest positioned ancestor +spec:positioning:467cb1 -
// Containing block for abs pos = nearest positioned ancestor or initial CB +spec:positioning:99d0bb
// - containing block for absolute elements is nearest positioned ancestor +spec:positioning:92e099
// - containing block for abs pos is nearest positioned ancestor or initial CB +spec:positioning:
// f57523 - containing block of abspos element is always definite (returns concrete LogicalRect)
// +spec:width-calculation:bf1aa6 - abspos CB is nearest positioned ancestor, else initial CB
// Containing block for absolutely positioned elements is established by
// nearest positioned ancestor (relative/absolute/fixed), or initial containing block if none.
// +spec:positioning:8f50de - relatively positioned parent serves as containing block for abspos
// descendants +spec:containing-block:6bcb0c - containing block is padding edge of nearest
// positioned ancestor, or initial containing block if none +spec:containing-block:bf17e5 -
// containing block for abspos is padding box of nearest positioned ancestor, or initial CB
// +spec:containing-block:d0f92d - containing block for positioned box is nearest positioned
// ancestor, or initial containing block +spec:containing-block:d7e013 - containing block for
// positioned box is nearest positioned ancestor or initial CB +spec:containing-block:05bc0d -
// positioning an element changes which ancestor establishes the CB for its descendants
// +spec:positioning:355ee4 - CB for abspos is padding edge of nearest positioned ancestor, or
// initial CB +spec:positioning:383794 - Containing block for abspos is nearest positioned ancestor,
// or initial containing block if none +spec:positioning:5b3e43 - Containing block for abs-pos is
// padding box of nearest positioned ancestor, or initial CB +spec:positioning:882e67 - containing
// block for abs pos is nearest positioned ancestor or initial CB +spec:positioning:292c5c -
// relative parent serves as containing block for absolute descendants +spec:positioning:00ce38 - CB
// for absolute is padding edge of nearest positioned ancestor
pub(crate) fn find_absolute_containing_block_rect(
    tree: &LayoutTree,
    node_index: usize,
    styled_dom: &StyledDom,
    calculated_positions: &super::PositionVec,
    viewport: LogicalRect,
) -> Result<LogicalRect> {
    // +spec:positioning:748d87 - walk up to nearest positioned ancestor for CB
    let mut current_parent_idx = tree
        .get(LayoutNodeId::new(node_index))
        .and_then(|n| n.parent);

    // +spec:positioning:aa361e - values other than static make a box positioned and establish an
    // abspos containing block
    while let Some(parent_index) = current_parent_idx {
        let parent_node = tree
            .get(LayoutNodeId::new(parent_index))
            .ok_or(LayoutError::InvalidTree)?;

        if get_position_type(styled_dom, parent_node.dom_node_id).is_positioned() {
            // calculated_positions stores margin-box positions
            let margin_box_pos = calculated_positions
                .get(parent_index)
                .copied()
                .unwrap_or_default();
            // used_size is the border-box size
            let border_box_size = parent_node.used_size.unwrap_or_default();

            // +spec:containing-block:6bcb0c - containing block formed by padding edge of nearest
            // positioned ancestor +spec:positioning:df1921 - abs-pos percentage widths
            // resolve against padding box of containing block Calculate padding-box
            // origin (margin-box + border)
            let pbp = parent_node.box_props.unpack();
            let padding_box_pos = LogicalPosition::new(
                margin_box_pos.x + pbp.border.left,
                margin_box_pos.y + pbp.border.top,
            );

            // Calculate padding-box size (border-box - borders)
            let padding_box_size = LogicalSize::new(
                (border_box_size.width - pbp.border.left - pbp.border.right).max(0.0),
                (border_box_size.height - pbp.border.top - pbp.border.bottom).max(0.0),
            );

            return Ok(LogicalRect::new(padding_box_pos, padding_box_size));
        }
        current_parent_idx = parent_node.parent;
    }

    // +spec:positioning:3d88c9 - abspos available space is always definite (viewport or positioned
    // ancestor padding box) No positioned ancestor found: fall back to initial containing block
    // (viewport) +spec:containing-block:141dcc - absolute element with no positioned ancestor
    // uses initial containing block +spec:containing-block:657f2f - containing block becomes
    // initial containing block when no positioned ancestors +spec:containing-block:7f5090 - if
    // no ancestor establishes one, absolute positioning CB is initial containing block
    // +spec:containing-block:7f5090 - fallback to initial containing block when no positioned
    // ancestor +spec:containing-block:ad5ebc - no positioned ancestor: containing block becomes
    // the initial containing block +spec:display-property:813192 - abspos containing block
    // falls back to initial containing block (viewport) when no positioned ancestor
    Ok(viewport)
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::too_many_lines)]
mod autotest_generated {
    use azul_core::dom::{Dom, FormattingContext, IdOrClass};

    use super::*;
    use crate::solver3::{
        geometry::{EdgeSizes, MarginAuto, PackedBoxProps, ResolvedBoxProps},
        layout_tree::{LayoutNodeCold, LayoutNodeHot, LayoutNodeWarm},
        pos_set, PositionVec, POSITION_UNSET,
    };

    // ==================================================================
    // Fixtures
    // ==================================================================

    fn close(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    fn viewport() -> LogicalRect {
        LogicalRect::new(
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(800.0, 600.0),
        )
    }

    fn styled(dom: Dom, css_str: &str) -> StyledDom {
        let mut dom = dom;
        let (css, _warnings) = azul_css::parser2::new_from_str(css_str);
        StyledDom::create(&mut dom, css)
    }

    fn div_class(class: &str) -> Dom {
        Dom::create_div().with_ids_and_classes(vec![IdOrClass::Class(class.into())].into())
    }

    fn body_class(class: &str) -> Dom {
        Dom::create_body().with_ids_and_classes(vec![IdOrClass::Class(class.into())].into())
    }

    /// Structural lookup — never hard-code `CompactDom` pre-order indices.
    fn node_by_class(sd: &StyledDom, class: &str) -> NodeId {
        let container = sd.node_data.as_container();
        for i in 0..sd.node_data.len() {
            let id = NodeId::new(i);
            let ids_and_classes = container[id].get_ids_and_classes();
            let hit = ids_and_classes
                .as_ref()
                .iter()
                .any(|ioc| matches!(ioc, IdOrClass::Class(c) if c.as_str() == class));
            if hit {
                return id;
            }
        }
        panic!("no node with class {class:?}");
    }

    fn edges(top: f32, right: f32, bottom: f32, left: f32) -> EdgeSizes {
        EdgeSizes {
            top,
            right,
            bottom,
            left,
        }
    }

    fn uniform(v: f32) -> EdgeSizes {
        edges(v, v, v, v)
    }

    fn bp(margin: EdgeSizes, padding: EdgeSizes, border: EdgeSizes) -> PackedBoxProps {
        PackedBoxProps::pack(&ResolvedBoxProps {
            margin,
            padding,
            border,
            margin_auto: MarginAuto::default(),
        })
    }

    fn bp_auto_margins(margin_auto: MarginAuto) -> PackedBoxProps {
        PackedBoxProps::pack(&ResolvedBoxProps {
            margin: uniform(0.0),
            padding: uniform(0.0),
            border: uniform(0.0),
            margin_auto,
        })
    }

    fn hot(parent: Option<usize>, dom_node_id: Option<NodeId>) -> LayoutNodeHot {
        LayoutNodeHot {
            box_props: PackedBoxProps::default(),
            dom_node_id,
            used_size: None,
            formatting_context: FormattingContext::Block {
                establishes_new_context: false,
            },
            parent,
        }
    }

    /// Hand-assembles a `LayoutTree` so the index / dangling-parent edge cases the
    /// real builder can never produce stay reachable.
    fn raw_tree(nodes: Vec<LayoutNodeHot>, child_lists: &[Vec<usize>]) -> LayoutTree {
        let n = nodes.len();
        let mut children_arena: Vec<usize> = Vec::new();
        let mut children_offsets: Vec<(u32, u32)> = Vec::with_capacity(n);
        for cl in child_lists {
            let start = u32::try_from(children_arena.len()).unwrap();
            children_arena.extend_from_slice(cl);
            children_offsets.push((start, u32::try_from(cl.len()).unwrap()));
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

    /// `body.root > div.child`, both mirrored 1:1 into a two-node layout tree.
    fn two_level(css: &str) -> (StyledDom, LayoutTree) {
        let sd = styled(body_class("root").with_child(div_class("child")), css);
        let root = node_by_class(&sd, "root");
        let child = node_by_class(&sd, "child");
        let tree = raw_tree(
            vec![hot(None, Some(root)), hot(Some(0), Some(child))],
            &[vec![1], vec![]],
        );
        (sd, tree)
    }

    /// `body.root > div.mid > div.child`.
    fn three_level(css: &str) -> (StyledDom, LayoutTree) {
        let sd = styled(
            body_class("root").with_child(div_class("mid").with_child(div_class("child"))),
            css,
        );
        let root = node_by_class(&sd, "root");
        let mid = node_by_class(&sd, "mid");
        let child = node_by_class(&sd, "child");
        let tree = raw_tree(
            vec![
                hot(None, Some(root)),
                hot(Some(0), Some(mid)),
                hot(Some(1), Some(child)),
            ],
            &[vec![1], vec![2], vec![]],
        );
        (sd, tree)
    }

    fn positions(list: &[(f32, f32)]) -> PositionVec {
        list.iter()
            .map(|&(x, y)| LogicalPosition::new(x, y))
            .collect()
    }

    // ==================================================================
    // get_position_type (other / no-panic smoke + invariants)
    // ==================================================================

    #[test]
    fn get_position_type_none_dom_id_is_static() {
        let (sd, _tree) = two_level("");
        assert_eq!(get_position_type(&sd, None), LayoutPosition::Static);
    }

    #[test]
    fn get_position_type_unstyled_node_is_static() {
        let (sd, _tree) = two_level("");
        let child = node_by_class(&sd, "child");
        assert_eq!(get_position_type(&sd, Some(child)), LayoutPosition::Static);
    }

    #[test]
    fn get_position_type_reads_every_keyword() {
        let sd = styled(
            body_class("root")
                .with_child(div_class("st"))
                .with_child(div_class("rel"))
                .with_child(div_class("abs"))
                .with_child(div_class("fix"))
                .with_child(div_class("sticky")),
            ".st { position: static; } .rel { position: relative; } .abs { position: absolute; } \
             .fix { position: fixed; } .sticky { position: sticky; }",
        );
        for (class, expected) in [
            ("st", LayoutPosition::Static),
            ("rel", LayoutPosition::Relative),
            ("abs", LayoutPosition::Absolute),
            ("fix", LayoutPosition::Fixed),
            ("sticky", LayoutPosition::Sticky),
        ] {
            let id = node_by_class(&sd, class);
            assert_eq!(get_position_type(&sd, Some(id)), expected, "class {class}");
        }
    }

    #[test]
    fn get_position_type_garbage_value_falls_back_to_static() {
        // An unparseable declaration must not leak a bogus enum — it is dropped
        // by the parser, so the cascade yields the initial value.
        let (sd, _tree) = two_level(".child { position: rubbish-42; }");
        let child = node_by_class(&sd, "child");
        assert_eq!(get_position_type(&sd, Some(child)), LayoutPosition::Static);
    }

    #[test]
    fn get_position_type_is_pure_and_stable_across_calls() {
        let (sd, _tree) = two_level(".child { position: sticky; }");
        let child = node_by_class(&sd, "child");
        let a = get_position_type(&sd, Some(child));
        let b = get_position_type(&sd, Some(child));
        assert_eq!(a, b);
        assert_eq!(a, LayoutPosition::Sticky);
        // The invariant the whole positioning pass leans on.
        assert!(a.is_positioned());
    }

    // ==================================================================
    // resolve_position_offsets (numeric)
    // ==================================================================

    #[test]
    fn resolve_position_offsets_none_dom_id_is_all_none() {
        let (sd, _tree) = two_level(".child { top: 10px; }");
        let o = resolve_position_offsets(
            &sd,
            None,
            LogicalSize::new(100.0, 100.0),
            LogicalSize::new(800.0, 600.0),
        );
        assert!(o.top.is_none() && o.right.is_none() && o.bottom.is_none() && o.left.is_none());
    }

    #[test]
    fn resolve_position_offsets_unset_insets_are_none_not_zero() {
        // `auto` must stay distinguishable from `0px` — the entire abspos
        // constraint solver branches on it.
        let (sd, _tree) = two_level("");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(100.0, 100.0),
            LogicalSize::new(800.0, 600.0),
        );
        assert!(o.top.is_none() && o.right.is_none() && o.bottom.is_none() && o.left.is_none());
    }

    #[test]
    fn resolve_position_offsets_zero_px_is_some_zero() {
        let (sd, _tree) = two_level(".child { top: 0px; left: 0px; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(0.0, 0.0),
            LogicalSize::new(0.0, 0.0),
        );
        assert_eq!(o.top, Some(0.0));
        assert_eq!(o.left, Some(0.0));
        assert!(o.right.is_none() && o.bottom.is_none());
    }

    #[test]
    fn resolve_position_offsets_px_values_round_trip() {
        let (sd, _tree) = two_level(".child { top: 11px; right: 22px; bottom: 33px; left: 44px; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(200.0, 100.0),
            LogicalSize::new(800.0, 600.0),
        );
        assert_eq!(o.top, Some(11.0));
        assert_eq!(o.right, Some(22.0));
        assert_eq!(o.bottom, Some(33.0));
        assert_eq!(o.left, Some(44.0));
    }

    #[test]
    fn resolve_position_offsets_percent_uses_the_correct_axis() {
        // +spec:containing-block:d4b3b9 — top/bottom resolve against CB height,
        // left/right against CB width. Swapping the axes is the classic bug here.
        let (sd, _tree) = two_level(".child { top: 50%; bottom: 25%; left: 50%; right: 10%; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(400.0, 200.0),
            LogicalSize::new(800.0, 600.0),
        );
        assert_eq!(o.top, Some(100.0), "50% of CB height 200");
        assert_eq!(o.bottom, Some(50.0), "25% of CB height 200");
        assert_eq!(o.left, Some(200.0), "50% of CB width 400");
        assert_eq!(o.right, Some(40.0), "10% of CB width 400");
    }

    #[test]
    fn resolve_position_offsets_percent_of_zero_containing_block_is_zero() {
        let (sd, _tree) = two_level(".child { top: 75%; left: 75%; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(0.0, 0.0),
            LogicalSize::new(800.0, 600.0),
        );
        assert_eq!(o.top, Some(0.0));
        assert_eq!(o.left, Some(0.0));
    }

    #[test]
    fn resolve_position_offsets_negative_values_stay_negative() {
        let (sd, _tree) = two_level(".child { top: -40px; left: -25%; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(400.0, 200.0),
            LogicalSize::new(800.0, 600.0),
        );
        assert_eq!(o.top, Some(-40.0));
        assert_eq!(o.left, Some(-100.0), "-25% of CB width 400");
    }

    #[test]
    fn resolve_position_offsets_em_uses_element_font_size_rem_uses_root() {
        let sd = styled(
            body_class("root").with_child(div_class("child")),
            ".root { font-size: 10px; } .child { font-size: 20px; top: 2em; left: 3rem; }",
        );
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(400.0, 200.0),
            LogicalSize::new(800.0, 600.0),
        );
        assert_eq!(o.top, Some(40.0), "2em of the element's own 20px font");
        assert_eq!(o.left, Some(30.0), "3rem of the 10px root font");
    }

    #[test]
    fn resolve_position_offsets_viewport_units_use_the_viewport_not_the_containing_block() {
        let (sd, _tree) = two_level(".child { top: 10vh; left: 10vw; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(50.0, 50.0), // deliberately not the viewport
            LogicalSize::new(800.0, 600.0),
        );
        assert_eq!(o.top, Some(60.0), "10vh of a 600px viewport");
        assert_eq!(o.left, Some(80.0), "10vw of an 800px viewport");
    }

    #[test]
    fn resolve_position_offsets_huge_px_bypasses_the_i16_compact_cache_intact() {
        // The compact cache encodes insets as i16 ×10 (±3276.7px) and emits a
        // sentinel outside that range. The sentinel MUST fall through to the slow
        // cascade path with the value intact — silently saturating to 3276.7px
        // (or wrapping to a negative!) would be the nasty failure here.
        let (sd, _tree) = two_level(".child { top: 100000px; left: -100000px; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(400.0, 200.0),
            LogicalSize::new(800.0, 600.0),
        );
        assert_eq!(o.top, Some(100_000.0));
        assert_eq!(o.left, Some(-100_000.0));
    }

    #[test]
    fn resolve_position_offsets_around_the_i16_cache_boundary_agree_within_a_tenth_px() {
        // 3276.3px is the largest encodable value; 3276.4px trips the sentinel and
        // takes the slow path. Both paths must land on the authored value.
        let (sd, _tree) = two_level(".child { top: 3276.3px; bottom: 3276.4px; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(400.0, 200.0),
            LogicalSize::new(800.0, 600.0),
        );
        let top = o.top.expect("top is set");
        let bottom = o.bottom.expect("bottom is set");
        assert!(close(top, 3276.3, 0.1), "top was {top}");
        assert!(close(bottom, 3276.4, 0.1), "bottom was {bottom}");
    }

    #[test]
    fn resolve_position_offsets_sub_tenth_px_precision_loss_is_bounded() {
        // The i16 ×10 cache quantises to 0.1px. That is allowed — but it must not
        // drift further than that.
        let (sd, _tree) = two_level(".child { top: 10.567px; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(400.0, 200.0),
            LogicalSize::new(800.0, 600.0),
        );
        let top = o.top.expect("top is set");
        assert!(close(top, 10.567, 0.05), "top was {top}");
    }

    #[test]
    fn resolve_position_offsets_nan_containing_block_yields_nan_not_a_panic() {
        let (sd, _tree) = two_level(".child { top: 50%; left: 50%; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(f32::NAN, f32::NAN),
            LogicalSize::new(800.0, 600.0),
        );
        assert!(o.top.expect("top is set").is_nan());
        assert!(o.left.expect("left is set").is_nan());
    }

    #[test]
    fn resolve_position_offsets_infinite_containing_block_yields_infinity_not_a_panic() {
        let (sd, _tree) = two_level(".child { top: 50%; left: 50%; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(f32::INFINITY, f32::INFINITY),
            LogicalSize::new(800.0, 600.0),
        );
        assert_eq!(o.top, Some(f32::INFINITY));
        assert_eq!(o.left, Some(f32::INFINITY));
    }

    #[test]
    fn resolve_position_offsets_at_f32_max_containing_block_does_not_panic() {
        let (sd, _tree) = two_level(".child { top: 100%; left: 100%; }");
        let child = node_by_class(&sd, "child");
        let o = resolve_position_offsets(
            &sd,
            Some(child),
            LogicalSize::new(f32::MAX, f32::MAX),
            LogicalSize::new(f32::MAX, f32::MAX),
        );
        // 100% of MAX is MAX (the normalized 1.0 multiply is exact).
        assert_eq!(o.top, Some(f32::MAX));
        assert_eq!(o.left, Some(f32::MAX));
    }

    // ==================================================================
    // find_absolute_containing_block_rect (numeric)
    // ==================================================================

    #[test]
    fn find_absolute_cb_rect_root_without_parent_is_the_viewport() {
        let (sd, tree) = two_level(".root { position: relative; }");
        let pos = positions(&[(0.0, 0.0), (0.0, 0.0)]);
        let got = find_absolute_containing_block_rect(&tree, 0, &sd, &pos, viewport())
            .expect("root resolves to the initial CB");
        assert_eq!(got, viewport());
    }

    #[test]
    fn find_absolute_cb_rect_out_of_range_index_is_the_viewport_not_a_panic() {
        let (sd, tree) = two_level(".root { position: relative; }");
        let pos = positions(&[(0.0, 0.0), (0.0, 0.0)]);
        let got = find_absolute_containing_block_rect(&tree, 9_999, &sd, &pos, viewport())
            .expect("an out-of-range index falls back to the initial CB");
        assert_eq!(got, viewport());
    }

    #[test]
    fn find_absolute_cb_rect_dangling_parent_index_is_an_error_not_a_panic() {
        let (sd, mut tree) = two_level(".root { position: relative; }");
        tree.nodes[1].parent = Some(9_999); // corrupt the tree
        let pos = positions(&[(0.0, 0.0), (0.0, 0.0)]);
        let got = find_absolute_containing_block_rect(&tree, 1, &sd, &pos, viewport());
        assert!(matches!(got, Err(LayoutError::InvalidTree)));
    }

    #[test]
    fn find_absolute_cb_rect_static_ancestors_fall_back_to_the_viewport() {
        let (sd, mut tree) = three_level("");
        tree.nodes[0].used_size = Some(LogicalSize::new(400.0, 300.0));
        tree.nodes[1].used_size = Some(LogicalSize::new(200.0, 100.0));
        let pos = positions(&[(0.0, 0.0), (10.0, 10.0), (20.0, 20.0)]);
        let got = find_absolute_containing_block_rect(&tree, 2, &sd, &pos, viewport())
            .expect("no positioned ancestor → initial CB");
        assert_eq!(got, viewport());
    }

    #[test]
    fn find_absolute_cb_rect_is_the_padding_box_of_the_positioned_ancestor() {
        // CSS 2.1 §10.1: padding box, i.e. margin-box origin + border, size - borders.
        let (sd, mut tree) = two_level(".root { position: relative; }");
        tree.nodes[0].used_size = Some(LogicalSize::new(400.0, 300.0));
        tree.nodes[0].box_props = bp(uniform(0.0), uniform(5.0), uniform(10.0));
        let pos = positions(&[(20.0, 30.0), (0.0, 0.0)]);
        let got = find_absolute_containing_block_rect(&tree, 1, &sd, &pos, viewport())
            .expect("relative parent is the CB");
        assert_eq!(got.origin, LogicalPosition::new(30.0, 40.0));
        assert_eq!(got.size, LogicalSize::new(380.0, 280.0));
    }

    #[test]
    fn find_absolute_cb_rect_accepts_every_positioned_ancestor_kind() {
        for keyword in ["relative", "absolute", "fixed", "sticky"] {
            let css = format!(".root {{ position: {keyword}; }}");
            let (sd, mut tree) = two_level(&css);
            tree.nodes[0].used_size = Some(LogicalSize::new(100.0, 100.0));
            let pos = positions(&[(5.0, 5.0), (0.0, 0.0)]);
            let got = find_absolute_containing_block_rect(&tree, 1, &sd, &pos, viewport())
                .expect("positioned ancestor resolves");
            assert_eq!(
                got,
                LogicalRect::new(
                    LogicalPosition::new(5.0, 5.0),
                    LogicalSize::new(100.0, 100.0)
                ),
                "position: {keyword}"
            );
        }
    }

    #[test]
    fn find_absolute_cb_rect_picks_the_nearest_positioned_ancestor() {
        let (sd, mut tree) =
            three_level(".root { position: relative; } .mid { position: absolute; }");
        tree.nodes[0].used_size = Some(LogicalSize::new(400.0, 300.0));
        tree.nodes[1].used_size = Some(LogicalSize::new(200.0, 100.0));
        let pos = positions(&[(0.0, 0.0), (50.0, 60.0), (0.0, 0.0)]);
        let got = find_absolute_containing_block_rect(&tree, 2, &sd, &pos, viewport())
            .expect("nearest positioned ancestor");
        assert_eq!(
            got.origin,
            LogicalPosition::new(50.0, 60.0),
            "mid, not root"
        );
        assert_eq!(got.size, LogicalSize::new(200.0, 100.0));
    }

    #[test]
    fn find_absolute_cb_rect_saturating_borders_clamp_the_padding_box_to_zero() {
        // PackedBoxProps saturates each edge at 3276.7px. Two of those exceed a
        // 100px border box — the padding box must clamp to 0, never go negative.
        let (sd, mut tree) = two_level(".root { position: relative; }");
        tree.nodes[0].used_size = Some(LogicalSize::new(100.0, 100.0));
        tree.nodes[0].box_props = bp(uniform(0.0), uniform(0.0), uniform(1e30));
        let pos = positions(&[(0.0, 0.0), (0.0, 0.0)]);
        let got = find_absolute_containing_block_rect(&tree, 1, &sd, &pos, viewport())
            .expect("saturated borders still resolve");
        assert_eq!(got.size, LogicalSize::new(0.0, 0.0));
        assert!(got.size.width >= 0.0 && got.size.height >= 0.0);
        assert!(got.origin.x.is_finite() && got.origin.y.is_finite());
    }

    #[test]
    fn find_absolute_cb_rect_unsized_ancestor_is_a_zero_sized_padding_box() {
        let (sd, tree) = two_level(".root { position: relative; }"); // used_size stays None
        let pos = positions(&[(7.0, 9.0), (0.0, 0.0)]);
        let got = find_absolute_containing_block_rect(&tree, 1, &sd, &pos, viewport())
            .expect("an unsized ancestor still resolves");
        assert_eq!(got.origin, LogicalPosition::new(7.0, 9.0));
        assert_eq!(got.size, LogicalSize::new(0.0, 0.0));
    }

    #[test]
    fn find_absolute_cb_rect_missing_position_entry_defaults_to_the_origin() {
        let (sd, mut tree) = two_level(".root { position: relative; }");
        tree.nodes[0].used_size = Some(LogicalSize::new(100.0, 100.0));
        let pos: PositionVec = Vec::new(); // nothing laid out yet
        let got = find_absolute_containing_block_rect(&tree, 1, &sd, &pos, viewport())
            .expect("an empty position vec still resolves");
        assert_eq!(got.origin, LogicalPosition::new(0.0, 0.0));
        assert_eq!(got.size, LogicalSize::new(100.0, 100.0));
    }

    // ==================================================================
    // nearest_scrollport (numeric): the scrollport half and the offset half
    // ==================================================================

    /// The scrollport [`nearest_scrollport`] finds, nothing scrolled.
    fn scrollport_of(tree: &LayoutTree, index: usize, sd: &StyledDom, pos: &PositionVec) -> LogicalRect {
        nearest_scrollport(tree, index, sd, pos, viewport(), &BTreeMap::new()).0
    }

    /// The offset [`nearest_scrollport`] finds.
    fn offset_of(
        tree: &LayoutTree,
        index: usize,
        sd: &StyledDom,
        offsets: &BTreeMap<NodeId, ScrollPosition>,
    ) -> LogicalPosition {
        nearest_scrollport(tree, index, sd, &Vec::new(), viewport(), offsets).1
    }

    #[test]
    fn nearest_scrollport_without_a_scroll_ancestor_is_the_viewport() {
        let (sd, tree) = two_level("");
        let pos = positions(&[(0.0, 0.0), (0.0, 0.0)]);
        assert_eq!(
            scrollport_of(&tree, 1, &sd, &pos),
            viewport()
        );
    }

    #[test]
    fn nearest_scrollport_out_of_range_index_is_the_viewport_not_a_panic() {
        let (sd, tree) = two_level(".root { overflow-y: scroll; }");
        let pos = positions(&[(0.0, 0.0), (0.0, 0.0)]);
        assert_eq!(
            scrollport_of(&tree, 9_999, &sd, &pos),
            viewport()
        );
    }

    #[test]
    fn nearest_scrollport_returns_the_ancestor_content_box() {
        for css in [
            ".root { overflow-x: scroll; }",
            ".root { overflow-y: scroll; }",
            ".root { overflow-x: auto; }",
            ".root { overflow-y: auto; }",
            // A lone `hidden` makes the other axis compute to `auto` (CSS
            // Overflow 3 §3.1): the box scrolls vertically.
            ".root { overflow-x: hidden; }",
        ] {
            let (sd, mut tree) = two_level(css);
            tree.nodes[0].used_size = Some(LogicalSize::new(200.0, 150.0));
            tree.nodes[0].box_props = bp(uniform(0.0), uniform(5.0), uniform(10.0));
            let pos = positions(&[(20.0, 30.0), (0.0, 0.0)]);
            let got = scrollport_of(&tree, 1, &sd, &pos);
            // content box = margin-box pos + border + padding, size - 2*(border+padding)
            assert_eq!(got.origin, LogicalPosition::new(35.0, 45.0), "{css}");
            assert_eq!(got.size, LogicalSize::new(170.0, 120.0), "{css}");
        }
    }

    #[test]
    fn nearest_scrollport_ignores_non_scrolling_overflow() {
        // `hidden` is NOT in this list: it makes a scroll container (CSS
        // Overflow 3 §3.1, a program scrolls it), so a sticky box sticks to
        // it - `nearest_scrollport_of_a_hidden_box_is_its_content_box`.
        for css in [".root { overflow-y: visible; }", ".root { overflow-x: clip; }"] {
            let (sd, mut tree) = two_level(css);
            tree.nodes[0].used_size = Some(LogicalSize::new(200.0, 150.0));
            let pos = positions(&[(0.0, 0.0), (0.0, 0.0)]);
            assert_eq!(
                scrollport_of(&tree, 1, &sd, &pos),
                viewport(),
                "{css}"
            );
        }
    }

    #[test]
    fn nearest_scrollport_of_a_hidden_box_is_its_content_box() {
        let (sd, mut tree) = two_level(".root { overflow: hidden; }");
        tree.nodes[0].used_size = Some(LogicalSize::new(200.0, 150.0));
        let pos = positions(&[(0.0, 0.0), (0.0, 0.0)]);
        assert_eq!(
            scrollport_of(&tree, 1, &sd, &pos),
            LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(200.0, 150.0))
        );
    }

    #[test]
    fn nearest_scrollport_picks_the_nearest_of_two_scroll_ancestors() {
        let (sd, mut tree) =
            three_level(".root { overflow-y: scroll; } .mid { overflow-y: scroll; }");
        tree.nodes[0].used_size = Some(LogicalSize::new(400.0, 300.0));
        tree.nodes[1].used_size = Some(LogicalSize::new(200.0, 100.0));
        let pos = positions(&[(0.0, 0.0), (11.0, 12.0), (0.0, 0.0)]);
        let got = scrollport_of(&tree, 2, &sd, &pos);
        assert_eq!(
            got.origin,
            LogicalPosition::new(11.0, 12.0),
            "mid, not root"
        );
        assert_eq!(got.size, LogicalSize::new(200.0, 100.0));
    }

    #[test]
    fn nearest_scrollport_walks_past_anonymous_boxes() {
        // An anonymous box (dom_node_id: None) has no style — it must be skipped,
        // not treated as the end of the ancestor chain.
        let (sd, mut tree) = three_level(".root { overflow-y: scroll; }");
        tree.nodes[1].dom_node_id = None; // .mid becomes anonymous
        tree.nodes[0].used_size = Some(LogicalSize::new(400.0, 300.0));
        let pos = positions(&[(1.0, 2.0), (0.0, 0.0), (0.0, 0.0)]);
        let got = scrollport_of(&tree, 2, &sd, &pos);
        assert_eq!(got.origin, LogicalPosition::new(1.0, 2.0));
        assert_eq!(got.size, LogicalSize::new(400.0, 300.0));
    }

    #[test]
    fn nearest_scrollport_clamps_the_content_box_to_zero_when_padding_exceeds_the_box() {
        let (sd, mut tree) = two_level(".root { overflow-y: scroll; }");
        tree.nodes[0].used_size = Some(LogicalSize::new(10.0, 10.0));
        tree.nodes[0].box_props = bp(uniform(0.0), uniform(1e30), uniform(1e30));
        let pos = positions(&[(0.0, 0.0), (0.0, 0.0)]);
        let got = scrollport_of(&tree, 1, &sd, &pos);
        assert_eq!(got.size, LogicalSize::new(0.0, 0.0));
        assert!(got.size.width >= 0.0 && got.size.height >= 0.0);
    }

    #[test]
    fn nearest_scrollport_unsized_scrollport_is_zero_sized() {
        let (sd, tree) = two_level(".root { overflow-y: scroll; }"); // used_size None
        let pos: PositionVec = Vec::new();
        let got = scrollport_of(&tree, 1, &sd, &pos);
        assert_eq!(got.origin, LogicalPosition::new(0.0, 0.0));
        assert_eq!(got.size, LogicalSize::new(0.0, 0.0));
    }

    // ==================================================================
    // the offset half of nearest_scrollport (numeric)
    // ==================================================================

    /// `container_origin` is the scroller's ABSOLUTE window position, `offset`
    /// is the scroll amount — the two are deliberately different everywhere
    /// below, because a fixture with a container at (0, 0) cannot tell the two
    /// `ScrollPosition` conventions apart.
    fn scroll_at(container_origin: (f32, f32), offset: (f32, f32)) -> ScrollPosition {
        ScrollPosition {
            parent_rect: LogicalRect::new(
                LogicalPosition::new(container_origin.0, container_origin.1),
                LogicalSize::new(100.0, 100.0),
            ),
            children_rect: LogicalRect::new(
                LogicalPosition::new(offset.0, offset.1),
                LogicalSize::new(100.0, 400.0),
            ),
        }
    }

    #[test]
    fn nearest_scroll_offset_empty_map_is_zero() {
        let (sd, tree) = two_level("");
        let offsets: BTreeMap<NodeId, ScrollPosition> = BTreeMap::new();
        assert_eq!(
            offset_of(&tree, 1, &sd, &offsets),
            LogicalPosition::zero()
        );
    }

    #[test]
    fn nearest_scroll_offset_out_of_range_index_is_zero_not_a_panic() {
        let (sd, tree) = two_level("");
        let mut offsets = BTreeMap::new();
        offsets.insert(
            node_by_class(&sd, "root"),
            scroll_at((0.0, 120.0), (0.0, 50.0)),
        );
        assert_eq!(
            offset_of(&tree, 9_999, &sd, &offsets),
            LogicalPosition::zero()
        );
    }

    #[test]
    fn nearest_scroll_offset_ignores_the_nodes_own_entry() {
        // The walk starts at the PARENT — a node's own scroll offset must not
        // shift the node itself.
        let (sd, tree) = two_level("");
        let mut offsets = BTreeMap::new();
        offsets.insert(
            node_by_class(&sd, "child"),
            scroll_at((0.0, 120.0), (0.0, 50.0)),
        );
        assert_eq!(
            offset_of(&tree, 1, &sd, &offsets),
            LogicalPosition::zero()
        );
    }

    #[test]
    fn nearest_scroll_offset_is_the_raw_offset_not_a_container_relative_one() {
        // CONVENTION PIN. `children_rect.origin` IS the scroll offset;
        // `parent_rect.origin` is an absolute window coordinate in a different
        // space. Subtracting the two (as this used to) reported the AzWriter
        // document view — a scroller at y = 120, unscrolled — as scrolled by
        // -120, which then shifted every sticky box inside it by a screenful.
        let (sd, tree) = two_level("");
        let mut offsets = BTreeMap::new();
        offsets.insert(
            node_by_class(&sd, "root"),
            scroll_at((10.0, 120.0), (0.0, 0.0)),
        );
        assert_eq!(
            offset_of(&tree, 1, &sd, &offsets),
            LogicalPosition::zero(),
            "an unscrolled container reports zero wherever it sits"
        );

        offsets.insert(
            node_by_class(&sd, "root"),
            scroll_at((10.0, 120.0), (5.0, 80.0)),
        );
        assert_eq!(
            offset_of(&tree, 1, &sd, &offsets),
            LogicalPosition::new(5.0, 80.0),
            "the offset is reported verbatim, not relative to the container"
        );
    }

    #[test]
    fn nearest_scroll_offset_picks_the_nearest_ancestor() {
        // The nearest SCROLL CONTAINER's offset: an entry on a box that is
        // none (a stray programmatic offset on a plain div) moves nothing,
        // and is not read.
        let (sd, tree) = three_level(".mid { overflow-y: scroll; }");
        let mut offsets = BTreeMap::new();
        offsets.insert(
            node_by_class(&sd, "root"),
            scroll_at((0.0, 40.0), (0.0, 999.0)),
        );
        offsets.insert(
            node_by_class(&sd, "mid"),
            scroll_at((0.0, 120.0), (0.0, 7.0)),
        );
        assert_eq!(
            offset_of(&tree, 2, &sd, &offsets),
            LogicalPosition::new(0.0, 7.0),
            "mid wins over root"
        );
    }

    #[test]
    fn nearest_scroll_offset_walks_past_anonymous_ancestors() {
        let (sd, mut tree) = three_level("");
        tree.nodes[1].dom_node_id = None;
        let mut offsets = BTreeMap::new();
        offsets.insert(
            node_by_class(&sd, "root"),
            scroll_at((0.0, 120.0), (0.0, 30.0)),
        );
        assert_eq!(
            offset_of(&tree, 2, &sd, &offsets),
            LogicalPosition::new(0.0, 30.0)
        );
    }

    #[test]
    fn nearest_scroll_offset_at_f32_extremes_stays_deterministic() {
        let (sd, tree) = two_level("");
        let mut offsets = BTreeMap::new();
        offsets.insert(
            node_by_class(&sd, "root"),
            scroll_at((f32::MAX, f32::MAX), (f32::MIN, f32::MIN)),
        );
        let got = offset_of(&tree, 1, &sd, &offsets);
        // No arithmetic is performed any more, so an extreme offset passes
        // through as-is instead of overflowing to -inf. It must never be NaN
        // (which would poison every downstream sticky comparison silently).
        assert!(!got.x.is_nan() && !got.y.is_nan());
        assert_eq!(got.x, f32::MIN);
        assert_eq!(got.y, f32::MIN);
    }

    // ==================================================================
    // The three passes that need a LayoutContext (and therefore a FontManager).
    // ==================================================================
    #[cfg(all(feature = "text_layout", feature = "font_loading"))]
    mod with_ctx {
        use std::collections::HashMap;

        use azul_core::{dom::DomId, selection::TextSelection};
        use azul_css::props::basic::FontRef;

        use super::*;
        use crate::{
            font_traits::{FontManager, TextLayoutCache},
            solver3::{cache, LayoutContext},
        };

        /// Owns everything a `LayoutContext` borrows.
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
                    font_manager: FontManager::new(rust_fontconfig::FcFontCache::default())
                        .expect("FontManager over an empty font cache"),
                    text_selections: BTreeMap::new(),
                    counters: HashMap::new(),
                    image_cache: azul_core::resources::ImageCache::default(),
                    debug_messages: None,
                }
            }

            fn ctx(&mut self) -> LayoutContext<'_, FontRef> {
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

        /// `.root` = relative, 400×300 border box, 10px border + 5px padding, at (20,30).
        /// Its padding box — the CB every abspos child below resolves against — is
        /// therefore origin (30,40), size 380×280.
        fn abs_fixture(css: &str) -> (Env, LayoutTree, PositionVec) {
            let (sd, mut tree) = two_level(css);
            tree.nodes[0].used_size = Some(LogicalSize::new(400.0, 300.0));
            tree.nodes[0].box_props = bp(uniform(0.0), uniform(5.0), uniform(10.0));
            tree.nodes[1].used_size = Some(LogicalSize::new(50.0, 50.0));
            let pos = positions(&[(20.0, 30.0), (0.0, 0.0)]);
            (Env::new(sd), tree, pos)
        }

        fn run_oof(env: &mut Env, tree: &mut LayoutTree, pos: &mut PositionVec, vp: LogicalRect) {
            let mut text_cache = TextLayoutCache::default();
            let mut ctx = env.ctx();
            position_out_of_flow_elements(&mut ctx, tree, &mut text_cache, pos, vp);
        }

        // --------------------------------------------------------------
        // position_out_of_flow_elements
        // --------------------------------------------------------------

        #[test]
        fn out_of_flow_top_left_offset_from_the_ancestor_padding_box() {
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; top: 25px; left: \
                 15px; }",
            );
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            assert_eq!(pos[1], LogicalPosition::new(45.0, 65.0));
        }

        #[test]
        fn out_of_flow_zero_insets_land_exactly_on_the_padding_box_origin() {
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; top: 0px; left: 0px; }",
            );
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            assert_eq!(pos[1], LogicalPosition::new(30.0, 40.0));
        }

        #[test]
        fn out_of_flow_all_auto_keeps_the_static_position() {
            // +spec:positioning:aab294 — both insets auto → static position.
            let (mut env, mut tree, mut pos) =
                abs_fixture(".root { position: relative; } .child { position: absolute; }");
            pos_set(&mut pos, 1, LogicalPosition::new(7.0, 9.0));
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            assert_eq!(pos[1], LogicalPosition::new(7.0, 9.0));
        }

        #[test]
        fn out_of_flow_fixed_resolves_against_the_viewport_not_the_ancestor() {
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: fixed; top: 25px; left: 15px; }",
            );
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            assert_eq!(pos[1], LogicalPosition::new(15.0, 25.0));
        }

        #[test]
        fn out_of_flow_over_constrained_ignores_the_end_insets_in_ltr() {
            // top/height/bottom and left/width/right all given: bottom/right lose.
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; top: 10px; bottom: \
                 10px; left: 10px; right: 10px; width: 50px; height: 50px; }",
            );
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            assert_eq!(pos[1], LogicalPosition::new(40.0, 50.0));
        }

        #[test]
        fn out_of_flow_auto_margins_center_the_box_in_both_axes() {
            // +spec:height-calculation:5112a4 — both auto margins solve to equal values.
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; top: 0px; bottom: \
                 0px; left: 0px; right: 0px; width: 100px; height: 100px; }",
            );
            tree.nodes[1].used_size = Some(LogicalSize::new(100.0, 100.0));
            tree.nodes[1].box_props = bp_auto_margins(MarginAuto {
                top: true,
                bottom: true,
                left: true,
                right: true,
            });
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            // CB 380×280 at (30,40): (380-100)/2 = 140, (280-100)/2 = 90.
            assert_eq!(pos[1], LogicalPosition::new(170.0, 130.0));
        }

        #[test]
        fn out_of_flow_negative_free_space_with_auto_margins_pins_to_the_start_edge_in_ltr() {
            // +spec:writing-modes:9c3b40 — negative remaining space: start margin is 0.
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; left: 0px; right: \
                 0px; width: 500px; }",
            );
            tree.nodes[1].used_size = Some(LogicalSize::new(500.0, 50.0));
            tree.nodes[1].box_props = bp_auto_margins(MarginAuto {
                left: true,
                right: true,
                top: false,
                bottom: false,
            });
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            // remaining = 380 - 0 - 500 - 0 = -120 → each margin < 0 → pin left.
            assert_eq!(pos[1].x, 30.0);
        }

        #[test]
        fn out_of_flow_over_constrained_ignores_the_left_inset_in_rtl() {
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; direction: rtl; } .child { position: absolute; left: \
                 10px; right: 10px; width: 50px; }",
            );
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            // RTL solves for left: 380 - 50 - 10 = 320 → 30 + 320.
            assert_eq!(pos[1].x, 350.0);
        }

        #[test]
        fn out_of_flow_auto_height_and_width_stretch_between_the_insets() {
            // +spec:intrinsic-sizing:566a43 — stretch-fit sizing on both axes.
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; top: 10px; bottom: \
                 20px; left: 30px; right: 40px; }",
            );
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            assert_eq!(pos[1], LogicalPosition::new(60.0, 50.0));
            let used = tree.nodes[1].used_size.expect("size was resolved");
            assert_eq!(used, LogicalSize::new(310.0, 250.0));
        }

        #[test]
        fn out_of_flow_insets_larger_than_the_containing_block_clamp_the_size_to_zero() {
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; top: 500px; bottom: \
                 500px; left: 500px; right: 500px; }",
            );
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            let used = tree.nodes[1].used_size.expect("size was resolved");
            assert_eq!(used, LogicalSize::new(0.0, 0.0), "never negative");
            assert!(pos[1].x.is_finite() && pos[1].y.is_finite());
        }

        #[test]
        fn out_of_flow_huge_insets_bypass_the_i16_cache_and_stay_finite() {
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; top: 3300px; left: \
                 100000px; }",
            );
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            assert_eq!(pos[1], LogicalPosition::new(100_030.0, 3340.0));
            assert!(pos[1].x.is_finite() && pos[1].y.is_finite());
        }

        #[test]
        fn out_of_flow_negative_insets_move_the_box_outside_the_containing_block() {
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; top: -100px; left: \
                 -200px; }",
            );
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            assert_eq!(pos[1], LogicalPosition::new(-170.0, -60.0));
        }

        #[test]
        fn out_of_flow_nan_viewport_clamps_the_stretch_height_to_zero_and_keeps_the_position_finite(
        ) {
            // f32::max(NaN, 0.0) == 0.0, so the stretch-fit height degrades to 0
            // rather than propagating NaN into the display list.
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: fixed; top: 10px; bottom: 20px; \
                 }",
            );
            let nan_vp = LogicalRect::new(
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(f32::NAN, f32::NAN),
            );
            run_oof(&mut env, &mut tree, &mut pos, nan_vp);
            let used = tree.nodes[1].used_size.expect("size was resolved");
            assert_eq!(used.height, 0.0);
            assert_eq!(pos[1].y, 10.0);
            assert!(pos[1].y.is_finite());
        }

        #[test]
        fn out_of_flow_infinite_viewport_keeps_the_position_finite() {
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: fixed; top: 10px; bottom: 20px; \
                 }",
            );
            let inf_vp = LogicalRect::new(
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(f32::INFINITY, f32::INFINITY),
            );
            run_oof(&mut env, &mut tree, &mut pos, inf_vp);
            assert_eq!(pos[1].y, 10.0);
            let used = tree.nodes[1].used_size.expect("size was resolved");
            assert!(used.height.is_infinite() && used.height > 0.0);
        }

        #[test]
        fn out_of_flow_every_auto_combination_of_top_height_bottom_is_panic_free() {
            // The rustdoc claims a panic when a resolved offset is None where both
            // edges are expected. Walk all 8 auto/non-auto combinations per axis and
            // prove every `unwrap()` in the constraint solver is actually guarded.
            for top in ["", "top: 10px;"] {
                for bottom in ["", "bottom: 20px;"] {
                    for height in ["", "height: 30px;"] {
                        for left in ["", "left: 10px;"] {
                            for right in ["", "right: 20px;"] {
                                for width in ["", "width: 30px;"] {
                                    let css = format!(
                                        ".root {{ position: relative; }} .child {{ position: \
                                         absolute; {top}{bottom}{height}{left}{right}{width} }}"
                                    );
                                    let (mut env, mut tree, mut pos) = abs_fixture(&css);
                                    run_oof(&mut env, &mut tree, &mut pos, viewport());
                                    assert!(
                                        pos[1].x.is_finite() && pos[1].y.is_finite(),
                                        "non-finite position for {css}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        #[test]
        fn out_of_flow_skips_children_of_flex_and_grid_parents() {
            // Taffy already placed those during flex/grid layout — re-positioning
            // here would double-apply the insets.
            for fc in [FormattingContext::Flex, FormattingContext::Grid] {
                let (mut env, mut tree, mut pos) = abs_fixture(
                    ".root { position: relative; } .child { position: absolute; top: 25px; left: \
                     15px; }",
                );
                tree.nodes[0].formatting_context = fc;
                pos_set(&mut pos, 1, LogicalPosition::new(3.0, 4.0));
                run_oof(&mut env, &mut tree, &mut pos, viewport());
                assert_eq!(pos[1], LogicalPosition::new(3.0, 4.0), "{fc:?}");
            }
        }

        #[test]
        fn out_of_flow_leaves_static_and_relative_nodes_alone() {
            for keyword in ["static", "relative", "sticky"] {
                let css = format!(
                    ".root {{ position: relative; }} .child {{ position: {keyword}; top: 25px; \
                     left: 15px; }}"
                );
                let (mut env, mut tree, mut pos) = abs_fixture(&css);
                pos_set(&mut pos, 1, LogicalPosition::new(3.0, 4.0));
                run_oof(&mut env, &mut tree, &mut pos, viewport());
                assert_eq!(pos[1], LogicalPosition::new(3.0, 4.0), "{keyword}");
            }
        }

        #[test]
        fn out_of_flow_short_position_vec_grows_instead_of_panicking() {
            let (mut env, mut tree, _pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; top: 25px; left: \
                 15px; }",
            );
            let mut pos: PositionVec = Vec::new(); // nothing laid out yet
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            assert_eq!(pos.len(), 2, "pos_set grew the vec");
            // The CB origin now comes from a default (0,0) ancestor position.
            assert_eq!(pos[1], LogicalPosition::new(25.0, 35.0));
        }

        #[test]
        fn out_of_flow_unsized_node_is_sized_on_the_fly_without_panicking() {
            let (mut env, mut tree, mut pos) = abs_fixture(
                ".root { position: relative; } .child { position: absolute; top: 10px; left: \
                 10px; }",
            );
            tree.nodes[1].used_size = None; // never sized by the main pass
            run_oof(&mut env, &mut tree, &mut pos, viewport());
            assert!(pos[1].x.is_finite() && pos[1].y.is_finite());
        }

        // --------------------------------------------------------------
        // adjust_relative_positions
        // --------------------------------------------------------------

        /// `.root` = 200×100 border box with 10px padding → 180×80 content box,
        /// which is the CB percentages resolve against for the relative child.
        fn rel_fixture(css: &str) -> (Env, LayoutTree, PositionVec) {
            let (sd, mut tree) = two_level(css);
            tree.nodes[0].used_size = Some(LogicalSize::new(200.0, 100.0));
            tree.nodes[0].box_props = bp(uniform(0.0), uniform(10.0), uniform(0.0));
            tree.nodes[1].used_size = Some(LogicalSize::new(50.0, 20.0));
            let pos = positions(&[(0.0, 0.0), (100.0, 100.0)]);
            (Env::new(sd), tree, pos)
        }

        fn run_rel(env: &mut Env, tree: &LayoutTree, pos: &mut PositionVec) {
            let mut ctx = env.ctx();
            adjust_relative_positions(&mut ctx, tree, pos, viewport());
        }

        #[test]
        fn relative_px_offsets_shift_from_the_static_position() {
            let (mut env, tree, mut pos) =
                rel_fixture(".child { position: relative; top: 10px; left: 5px; }");
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1], LogicalPosition::new(105.0, 110.0));
        }

        #[test]
        fn relative_percentages_resolve_against_the_parent_content_box() {
            let (mut env, tree, mut pos) =
                rel_fixture(".child { position: relative; top: 50%; left: 50%; }");
            run_rel(&mut env, &tree, &mut pos);
            // content box is 180×80 → +90 x, +40 y.
            assert_eq!(pos[1], LogicalPosition::new(190.0, 140.0));
        }

        #[test]
        fn relative_top_wins_over_bottom() {
            // +spec:positioning:e3727e — neither auto → bottom is ignored.
            let (mut env, tree, mut pos) =
                rel_fixture(".child { position: relative; top: 10px; bottom: 30px; }");
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1].y, 110.0);
        }

        #[test]
        fn relative_bottom_alone_is_the_negation_of_top() {
            let (mut env, tree, mut pos) =
                rel_fixture(".child { position: relative; bottom: 30px; }");
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1].y, 70.0);
        }

        #[test]
        fn relative_right_alone_is_the_negation_of_left() {
            // +spec:overflow:fb426c — left auto → used value is minus right.
            let (mut env, tree, mut pos) =
                rel_fixture(".child { position: relative; right: 20px; }");
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1].x, 80.0);
        }

        #[test]
        fn relative_left_wins_in_ltr_and_right_wins_in_rtl() {
            // +spec:containing-block:6d4fb1 — direction of the CONTAINING BLOCK decides.
            let (mut env, tree, mut pos) =
                rel_fixture(".child { position: relative; left: 5px; right: 20px; }");
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1].x, 105.0, "ltr: left wins");

            let (mut env, tree, mut pos) = rel_fixture(
                ".root { direction: rtl; } .child { position: relative; left: 5px; right: 20px; }",
            );
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1].x, 80.0, "rtl: right wins → -20");
        }

        #[test]
        fn relative_zero_offsets_are_a_no_op() {
            let (mut env, tree, mut pos) =
                rel_fixture(".child { position: relative; top: 0px; left: 0px; }");
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1], LogicalPosition::new(100.0, 100.0));
        }

        #[test]
        fn relative_leaves_static_absolute_and_fixed_nodes_untouched() {
            for keyword in ["static", "absolute", "fixed"] {
                let css = format!(".child {{ position: {keyword}; top: 10px; left: 5px; }}");
                let (mut env, tree, mut pos) = rel_fixture(&css);
                run_rel(&mut env, &tree, &mut pos);
                assert_eq!(pos[1], LogicalPosition::new(100.0, 100.0), "{keyword}");
            }
        }

        #[test]
        fn a_sticky_box_is_not_offset_by_its_insets() {
            // A sticky box's insets are the edges it keeps from its scrollport,
            // which `adjust_sticky_positions` applies; normal flow's place stands.
            let (mut env, tree, mut pos) = rel_fixture(".child { position: sticky; top: 10px; }");
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1], LogicalPosition::new(100.0, 100.0));
        }

        #[test]
        fn relative_is_undefined_for_table_cells_and_captions_so_they_are_skipped() {
            for display in ["table-cell", "table-caption", "table-column"] {
                let css = format!(
                    ".child {{ position: relative; display: {display}; top: 10px; left: 5px; }}"
                );
                let (mut env, tree, mut pos) = rel_fixture(&css);
                run_rel(&mut env, &tree, &mut pos);
                assert_eq!(pos[1], LogicalPosition::new(100.0, 100.0), "{display}");
            }
        }

        #[test]
        fn relative_table_rows_drag_their_whole_subtree() {
            // +spec:table-layout:ec2600 — the shift affects all contents of the row.
            let (sd, mut tree) = three_level(
                ".mid { position: relative; display: table-row; top: 10px; left: 5px; } .child { \
                 display: table-cell; }",
            );
            tree.nodes[0].used_size = Some(LogicalSize::new(200.0, 100.0));
            tree.nodes[1].used_size = Some(LogicalSize::new(200.0, 50.0));
            tree.nodes[2].used_size = Some(LogicalSize::new(100.0, 50.0));
            let mut pos = positions(&[(0.0, 0.0), (10.0, 20.0), (10.0, 20.0)]);
            let mut env = Env::new(sd);
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1], LogicalPosition::new(15.0, 30.0), "the row itself");
            assert_eq!(pos[2], LogicalPosition::new(15.0, 30.0), "the cell follows");
        }

        #[test]
        fn a_relatively_positioned_block_moves_its_contents_with_it() {
            // CSS 2.2 9.4.3: the box is shifted "as a unit" - its content goes with it.
            // AzReader shows page 2 of a chapter as the reading column shifted up by page 1's
            // height inside a clip (`position: relative; top: -502px`): the shifted box moved,
            // the column in it stayed, and page 2 showed the chapter's start again (E2E-C).
            let (sd, mut tree) = three_level(".mid { position: relative; top: -50px; left: 5px; }");
            tree.nodes[0].used_size = Some(LogicalSize::new(200.0, 100.0));
            tree.nodes[1].used_size = Some(LogicalSize::new(200.0, 300.0));
            tree.nodes[2].used_size = Some(LogicalSize::new(200.0, 300.0));
            let mut pos = positions(&[(0.0, 0.0), (10.0, 20.0), (10.0, 20.0)]);
            let mut env = Env::new(sd);
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1], LogicalPosition::new(15.0, -30.0), "the box itself");
            assert_eq!(
                pos[2],
                LogicalPosition::new(15.0, -30.0),
                "its content goes with it"
            );
        }

        #[test]
        fn nested_relative_offsets_add_up() {
            let (sd, mut tree) = three_level(
                ".mid { position: relative; top: 10px; } .child { position: relative; top: 5px; }",
            );
            tree.nodes[0].used_size = Some(LogicalSize::new(200.0, 100.0));
            tree.nodes[1].used_size = Some(LogicalSize::new(200.0, 50.0));
            tree.nodes[2].used_size = Some(LogicalSize::new(100.0, 50.0));
            let mut pos = positions(&[(0.0, 0.0), (10.0, 20.0), (10.0, 20.0)]);
            let mut env = Env::new(sd);
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1], LogicalPosition::new(10.0, 30.0), "the outer box");
            assert_eq!(
                pos[2],
                LogicalPosition::new(10.0, 35.0),
                "the inner box: both shifts"
            );
        }

        #[test]
        fn relative_short_position_vec_is_skipped_not_panicked_on() {
            let (mut env, tree, _pos) =
                rel_fixture(".child { position: relative; top: 10px; left: 5px; }");
            let mut pos: PositionVec = Vec::new();
            run_rel(&mut env, &tree, &mut pos);
            assert!(pos.is_empty(), "nothing to shift, nothing added");
        }

        #[test]
        fn relative_huge_and_negative_offsets_stay_finite() {
            let (mut env, tree, mut pos) =
                rel_fixture(".child { position: relative; top: 100000px; left: -100000px; }");
            run_rel(&mut env, &tree, &mut pos);
            assert_eq!(pos[1], LogicalPosition::new(-99_900.0, 100_100.0));
            assert!(pos[1].x.is_finite() && pos[1].y.is_finite());
        }

        #[test]
        fn relative_unset_sentinel_position_is_not_silently_shifted_into_a_real_one() {
            // POSITION_UNSET is f32::MIN. Adding a finite delta to it must stay
            // absurdly negative (it must NOT round into a plausible coordinate) —
            // a caller can still detect the node was never laid out.
            let (mut env, tree, mut pos) =
                rel_fixture(".child { position: relative; top: 10px; left: 5px; }");
            pos[1] = POSITION_UNSET;
            run_rel(&mut env, &tree, &mut pos);
            assert!(pos[1].x < -1e30 && pos[1].y < -1e30);
        }

        // --------------------------------------------------------------
        // adjust_sticky_positions
        // --------------------------------------------------------------

        /// `.root` = a 200×200 scrollport at (0,0); `.child` = 50×20 sticky box at (0,0).
        fn sticky_fixture(css: &str) -> (Env, LayoutTree, PositionVec) {
            let (sd, mut tree) = two_level(css);
            tree.nodes[0].used_size = Some(LogicalSize::new(200.0, 200.0));
            tree.nodes[1].used_size = Some(LogicalSize::new(50.0, 20.0));
            let pos = positions(&[(0.0, 0.0), (0.0, 0.0)]);
            (Env::new(sd), tree, pos)
        }

        fn run_sticky(
            env: &mut Env,
            tree: &LayoutTree,
            pos: &mut PositionVec,
            offsets: &BTreeMap<NodeId, ScrollPosition>,
        ) {
            let mut ctx = env.ctx();
            adjust_sticky_positions(&mut ctx, tree, pos, offsets, viewport());
        }

        #[test]
        fn sticky_top_inset_pins_the_box_to_the_scrollport_edge() {
            let (mut env, tree, mut pos) = sticky_fixture(
                ".root { overflow-y: scroll; } .child { position: sticky; top: 10px; }",
            );
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            assert_eq!(pos[1], LogicalPosition::new(0.0, 10.0));
        }

        #[test]
        fn sticky_without_insets_does_not_move() {
            let (mut env, tree, mut pos) =
                sticky_fixture(".root { overflow-y: scroll; } .child { position: sticky; }");
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            assert_eq!(pos[1], LogicalPosition::new(0.0, 0.0));
        }

        #[test]
        fn sticky_ignores_non_sticky_positions() {
            for keyword in ["static", "relative", "absolute", "fixed"] {
                let css = format!(
                    ".root {{ overflow-y: scroll; }} .child {{ position: {keyword}; top: 10px; }}"
                );
                let (mut env, tree, mut pos) = sticky_fixture(&css);
                run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
                assert_eq!(pos[1], LogicalPosition::new(0.0, 0.0), "{keyword}");
            }
        }

        #[test]
        fn sticky_edge_moves_with_the_scroll_offset_of_the_nearest_container() {
            let (mut env, tree, mut pos) = sticky_fixture(
                ".root { overflow-y: scroll; } .child { position: sticky; top: 10px; }",
            );
            let root = node_by_class(&env.styled_dom, "root");
            let mut offsets = BTreeMap::new();
            // The container sits 120px down the window (the AzWriter document
            // view under the ribbon) — its absolute origin must not leak into
            // the scroll amount. Scrolled by 50, it must behave exactly like a
            // container at the window origin scrolled by 50.
            offsets.insert(root, scroll_at((0.0, 120.0), (0.0, 50.0)));
            run_sticky(&mut env, &tree, &mut pos, &offsets);
            // sticky edge = scrollport.y (0) + scroll (50) + inset (10).
            assert_eq!(pos[1].y, 60.0);
        }

        #[test]
        fn sticky_does_not_move_when_a_low_container_is_unscrolled() {
            // REGRESSION: the sticky offset walk used to return
            // `children_rect.origin - parent_rect.origin`, so this container —
            // at y = 120 with the scroll offset still at zero — reported -120
            // and pushed the sticky box a screenful out of its scrollport.
            let (mut env, tree, mut pos) = sticky_fixture(
                ".root { overflow-y: scroll; } .child { position: sticky; top: 10px; }",
            );
            let root = node_by_class(&env.styled_dom, "root");
            let mut offsets = BTreeMap::new();
            offsets.insert(root, scroll_at((0.0, 120.0), (0.0, 0.0)));
            run_sticky(&mut env, &tree, &mut pos, &offsets);
            assert_eq!(pos[1].y, 10.0, "unscrolled: only the inset applies");
        }

        // The sticky box's scrollport is its nearest scroll container by
        // CONTAINING BLOCK (the `ScrollChain` paint follows), and the offset
        // it follows is that same box's. Two layout-parent walks with two
        // rules answered it: `scroll | auto` for the scrollport, "any
        // ancestor with an offset" for the offset.

        /// `body.root(0) > div.scroller(1) > div.abs(2) > div.sticky(3)`, a
        /// linear chain mirrored 1:1: a 200x100 scroller at the origin, a
        /// 100x200 box at (0,150), the 50x20 sticky box at its top.
        fn escaping_sticky_fixture(css: &str) -> (Env, LayoutTree, PositionVec) {
            let sd = styled(
                body_class("root").with_child(
                    div_class("scroller")
                        .with_child(div_class("abs").with_child(div_class("sticky"))),
                ),
                css,
            );
            let ids = ["root", "scroller", "abs", "sticky"].map(|c| node_by_class(&sd, c));
            let mut tree = raw_tree(
                vec![
                    hot(None, Some(ids[0])),
                    hot(Some(0), Some(ids[1])),
                    hot(Some(1), Some(ids[2])),
                    hot(Some(2), Some(ids[3])),
                ],
                &[vec![1], vec![2], vec![3], vec![]],
            );
            tree.nodes[0].used_size = Some(LogicalSize::new(800.0, 600.0));
            tree.nodes[1].used_size = Some(LogicalSize::new(200.0, 100.0));
            tree.nodes[2].used_size = Some(LogicalSize::new(100.0, 200.0));
            tree.nodes[3].used_size = Some(LogicalSize::new(50.0, 20.0));
            let pos = positions(&[(0.0, 0.0), (0.0, 0.0), (0.0, 150.0), (0.0, 150.0)]);
            (Env::new(sd), tree, pos)
        }

        /// The absolute box's containing block is the initial one: it and the
        /// sticky box in it are painted outside the (non-positioned)
        /// scroller's frame, and the scroller's offset does not move them.
        /// The page does not scroll, so nothing sticks.
        #[test]
        fn sticky_does_not_stick_to_a_scroll_box_its_containing_block_escapes() {
            let (mut env, tree, mut pos) = escaping_sticky_fixture(
                ".scroller { overflow-y: scroll; } .abs { position: absolute; } .sticky { \
                 position: sticky; top: 0px; }",
            );
            let scroller = node_by_class(&env.styled_dom, "scroller");
            let mut offsets = BTreeMap::new();
            offsets.insert(scroller, scroll_at((0.0, 0.0), (0.0, 200.0)));
            run_sticky(&mut env, &tree, &mut pos, &offsets);
            assert_eq!(
                pos[3].y, 150.0,
                "the scroller scrolled by 200 does not move the box, so it must not pull it down"
            );
        }

        /// `overflow: hidden` makes a scroll container (CSS Overflow 3 §3.1):
        /// a program scrolls it, and a sticky box in it sticks to it.
        /// `.mid` sits at y 100, scrolled by 30.
        #[test]
        fn sticky_sticks_to_an_overflow_hidden_scroll_box() {
            let (sd, mut tree) =
                three_level(".mid { overflow: hidden; } .child { position: sticky; top: 0px; }");
            tree.nodes[0].used_size = Some(LogicalSize::new(800.0, 600.0));
            tree.nodes[1].used_size = Some(LogicalSize::new(200.0, 100.0));
            tree.nodes[2].used_size = Some(LogicalSize::new(50.0, 20.0));
            let mut pos = positions(&[(0.0, 0.0), (0.0, 100.0), (0.0, 100.0)]);
            let mid = node_by_class(&sd, "mid");
            let mut env = Env::new(sd);
            let mut offsets = BTreeMap::new();
            offsets.insert(mid, scroll_at((0.0, 100.0), (0.0, 30.0)));
            run_sticky(&mut env, &tree, &mut pos, &offsets);
            assert_eq!(
                pos[2].y, 130.0,
                "sticky edge = the hidden box's content top (100) + its scroll (30)"
            );
        }

        /// A `fixed` box is moved by no scroll frame, the page's included: a
        /// sticky box in it does not follow the page's offset.
        #[test]
        fn sticky_in_a_fixed_box_does_not_follow_the_page() {
            let (sd, mut tree) =
                three_level(".mid { position: fixed; } .child { position: sticky; top: 0px; }");
            tree.nodes[0].used_size = Some(LogicalSize::new(800.0, 2000.0));
            tree.nodes[1].used_size = Some(LogicalSize::new(200.0, 100.0));
            tree.nodes[2].used_size = Some(LogicalSize::new(50.0, 20.0));
            let mut pos = positions(&[(0.0, 0.0), (0.0, 0.0), (0.0, 10.0)]);
            let root = node_by_class(&sd, "root");
            let mut env = Env::new(sd);
            let mut offsets = BTreeMap::new();
            offsets.insert(root, scroll_at((0.0, 0.0), (0.0, 500.0)));
            run_sticky(&mut env, &tree, &mut pos, &offsets);
            assert_eq!(pos[2].y, 10.0, "the page's 500px scroll does not move the fixed box");
        }

        #[test]
        fn sticky_percentage_inset_resolves_against_the_scrollport() {
            let (mut env, tree, mut pos) = sticky_fixture(
                ".root { overflow-y: scroll; } .child { position: sticky; top: 10%; }",
            );
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            assert_eq!(pos[1].y, 20.0, "10% of the 200px scrollport");
        }

        #[test]
        fn sticky_bottom_inset_pulls_the_box_back_up_into_the_scrollport() {
            let (mut env, tree, mut pos) = sticky_fixture(
                ".root { overflow-y: scroll; } .child { position: sticky; bottom: 10px; }",
            );
            pos_set(&mut pos, 1, LogicalPosition::new(0.0, 250.0));
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            // bottom edge must sit at 200 - 10 = 190 → top = 190 - 20.
            assert_eq!(pos[1].y, 170.0);
        }

        #[test]
        fn sticky_shift_is_clamped_by_the_containing_block() {
            // +spec:box-model:af9af8 — the margin box must stay inside the CB, even
            // when the scrollport would let the box travel further.
            let (sd, mut tree) = three_level(
                ".root { overflow-y: scroll; } .child { position: sticky; top: 10px; }",
            );
            tree.nodes[0].used_size = Some(LogicalSize::new(200.0, 200.0));
            tree.nodes[1].used_size = Some(LogicalSize::new(200.0, 25.0)); // short CB
            tree.nodes[2].used_size = Some(LogicalSize::new(50.0, 20.0));
            let mut pos = positions(&[(0.0, 0.0), (0.0, 0.0), (0.0, 0.0)]);
            let mut env = Env::new(sd);
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            // Unclamped the shift would be 10 (bottom = 30 > CB bottom 25) → 5.
            assert_eq!(pos[2].y, 5.0);
        }

        #[test]
        fn sticky_huge_inset_clamps_to_the_containing_block_instead_of_flying_away() {
            let (mut env, tree, mut pos) = sticky_fixture(
                ".root { overflow-y: scroll; } .child { position: sticky; top: 100000px; }",
            );
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            // The margin box is pushed back until its bottom sits on the CB bottom
            // (200) → top = 200 - 20 = 180.
            assert_eq!(pos[1].y, 180.0);
            assert!(pos[1].y.is_finite());
        }

        #[test]
        fn sticky_negative_inset_is_deterministic_and_finite() {
            let (mut env, tree, mut pos) = sticky_fixture(
                ".root { overflow-y: scroll; } .child { position: sticky; top: -50px; }",
            );
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            // sticky edge = -50, border top = 0, already past it → no shift.
            assert_eq!(pos[1], LogicalPosition::new(0.0, 0.0));
        }

        #[test]
        fn sticky_without_a_scroll_ancestor_falls_back_to_the_viewport() {
            let (mut env, tree, mut pos) =
                sticky_fixture(".child { position: sticky; top: 10px; }"); // .root does not scroll
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            // Scrollport = viewport (0,0,800×600); CB = the parent's 200×200 content
            // box, which comfortably contains the 10px shift.
            assert_eq!(pos[1].y, 10.0);
        }

        #[test]
        fn sticky_left_and_right_insets_shift_the_inline_axis() {
            let (mut env, tree, mut pos) = sticky_fixture(
                ".root { overflow-x: scroll; } .child { position: sticky; left: 15px; }",
            );
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            assert_eq!(pos[1].x, 15.0);

            let (mut env, tree, mut pos) = sticky_fixture(
                ".root { overflow-x: scroll; } .child { position: sticky; right: 10px; }",
            );
            pos_set(&mut pos, 1, LogicalPosition::new(300.0, 0.0));
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            // right edge pinned at 200 - 10 = 190 → x = 190 - 50.
            assert_eq!(pos[1].x, 140.0);
        }

        #[test]
        fn sticky_short_position_vec_is_skipped_not_panicked_on() {
            let (mut env, tree, _pos) = sticky_fixture(
                ".root { overflow-y: scroll; } .child { position: sticky; top: 10px; }",
            );
            let mut pos: PositionVec = Vec::new();
            run_sticky(&mut env, &tree, &mut pos, &BTreeMap::new());
            assert!(pos.is_empty());
        }

        #[test]
        fn sticky_nan_scroll_offset_never_panics() {
            let (mut env, tree, mut pos) = sticky_fixture(
                ".root { overflow-y: scroll; } .child { position: sticky; top: 10px; }",
            );
            let root = node_by_class(&env.styled_dom, "root");
            let mut offsets = BTreeMap::new();
            offsets.insert(root, scroll_at((f32::NAN, f32::NAN), (f32::NAN, f32::NAN)));
            run_sticky(&mut env, &tree, &mut pos, &offsets);
            // NaN comparisons are all false → no shift is ever applied.
            assert_eq!(pos[1], LogicalPosition::new(0.0, 0.0));
        }
    }
}

#[cfg(test)]
#[path = "positioning_test.rs"]
mod positioning_test;
