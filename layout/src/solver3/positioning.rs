//! solver3/positioning.rs
//! Pass 3: Final positioning of layout nodes

use std::collections::BTreeMap;

use azul_core::{
    dom::NodeId,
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
    font_traits::{FontLoaderTrait, ParsedFontTrait},
    solver3::{
        fc::{layout_formatting_context, LayoutConstraints, TextAlign},
        getters::{
            get_direction_property, get_writing_mode, get_position, MultiValue,
            get_css_top, get_css_bottom, get_css_left, get_css_right,
            get_css_height,
        },
        layout_tree::LayoutTree,
        LayoutContext, LayoutError, Result,
    },
};

#[derive(Debug, Default)]
struct PositionOffsets {
    top: Option<f32>,
    right: Option<f32>,
    bottom: Option<f32>,
    left: Option<f32>,
}

/// Looks up the `position` property using the compact-cache-aware getter.
pub fn get_position_type(styled_dom: &StyledDom, dom_id: Option<NodeId>) -> LayoutPosition {
    let Some(id) = dom_id else {
        return LayoutPosition::Static;
    };
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;
    get_position(styled_dom, id, node_state).unwrap_or_default()
}

/// Correctly looks up the `position` property from the styled DOM.
fn get_position_property(styled_dom: &StyledDom, node_id: NodeId) -> LayoutPosition {
    let node_state = &styled_dom.styled_nodes.as_container()[node_id].styled_node_state;
    get_position(styled_dom, node_id, node_state).unwrap_or(LayoutPosition::Static)
}

/// **NEW API:** Correctly reads and resolves `top`, `right`, `bottom`, `left` properties,
/// including percentages relative to the containing block's size, and em/rem units.
/// Uses the modern resolve_with_context() API.
fn resolve_position_offsets(
    styled_dom: &StyledDom,
    dom_id: Option<NodeId>,
    cb_size: LogicalSize,
) -> PositionOffsets {
    use azul_css::props::basic::pixel::{PhysicalSize, PropertyContext, ResolutionContext};

    use crate::solver3::getters::{
        get_element_font_size, get_parent_font_size, get_root_font_size,
    };

    let Some(id) = dom_id else {
        return PositionOffsets::default();
    };
    let node_state = &styled_dom.styled_nodes.as_container()[id].styled_node_state;

    // Create resolution context with font sizes and containing block size
    let element_font_size = get_element_font_size(styled_dom, id, node_state);
    let parent_font_size = get_parent_font_size(styled_dom, id, node_state);
    let root_font_size = get_root_font_size(styled_dom, node_state);

    let containing_block_size = PhysicalSize::new(cb_size.width, cb_size.height);

    let resolution_context = ResolutionContext {
        element_font_size,
        parent_font_size,
        root_font_size,
        containing_block_size,
        element_size: None, // Not needed for position offsets
        viewport_size: PhysicalSize::new(0.0, 0.0),
    };

    let mut offsets = PositionOffsets::default();

    // Resolve offsets using compact-cache-aware getters
    // top/bottom use Height context (% refers to containing block height)
    offsets.top = match get_css_top(styled_dom, id, node_state) {
        MultiValue::Exact(pv) => Some(pv.resolve_with_context(&resolution_context, PropertyContext::Height)),
        _ => None,
    };

    offsets.bottom = match get_css_bottom(styled_dom, id, node_state) {
        MultiValue::Exact(pv) => Some(pv.resolve_with_context(&resolution_context, PropertyContext::Height)),
        _ => None,
    };

    // left/right use Width context (% refers to containing block width)
    offsets.left = match get_css_left(styled_dom, id, node_state) {
        MultiValue::Exact(pv) => Some(pv.resolve_with_context(&resolution_context, PropertyContext::Width)),
        _ => None,
    };

    offsets.right = match get_css_right(styled_dom, id, node_state) {
        MultiValue::Exact(pv) => Some(pv.resolve_with_context(&resolution_context, PropertyContext::Width)),
        _ => None,
    };

    offsets
}

// +spec:floats-p022 - §9.8.4: absolute positioning positions box w.r.t. its containing block (nearest positioned ancestor or initial CB)
// +spec:floats-p024 - §9.8.4: absolute positioning: CB established by nearest positioned ancestor or initial CB; position:relative makes box serve as CB
// +spec:box-model-p014 - §9.6/§9.6.1: absolute positioning removes box from normal flow,
// establishes new containing block; fixed positioning uses viewport as containing block
// +spec:floats-p007 - §9.6: absolutely positioned box removed from normal flow entirely, establishes new CB for normal flow children and absolutely (but not fixed) positioned descendants
// +spec:height-calculation-p017 - §9.6: absolutely positioned box removed from normal flow, establishes new CB; contents do not flow around other boxes
// +spec:height-calculation-p019 - §9.6: absolutely positioned box removed from normal flow entirely; establishes new CB for normal flow children and absolutely (but not fixed) positioned descendants
// +spec:floats-p007 - §9.6.1: fixed positioning is subcategory of absolute; CB established by the viewport
// +spec:height-calculation-p017 - §9.6.1: fixed positioning is subcategory of absolute; CB established by viewport; fixed boxes do not move when scrolled
// +spec:height-calculation-p019 - §9.6.1: fixed positioning is subcategory of absolute positioning; CB established by viewport
// +spec:containing-block-p027 - §9.6: absolutely positioned box removed from normal flow, establishes new CB for normal flow children and absolutely (but not fixed) positioned descendants
// +spec:containing-block-p027 - §9.6.1: fixed positioning CB is established by the viewport
/// After the main layout pass, this function iterates through the tree and correctly
/// calculates the final positions of out-of-flow elements (`absolute`, `fixed`).
pub fn position_out_of_flow_elements<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &mut LayoutTree,
    calculated_positions: &mut super::PositionVec,
    viewport: LogicalRect,
) -> Result<()> {
    for node_index in 0..tree.nodes.len() {
        let node = &tree.nodes[node_index];
        let dom_id = match node.dom_node_id {
            Some(id) => id,
            None => continue,
        };

        let position_type = get_position_type(ctx.styled_dom, Some(dom_id));

            // +spec:containing-block-p023 - §9.3: position:absolute/fixed boxes are out of normal flow, no impact on later siblings
        // +spec:containing-block-p013 - §9.6.1: fixed positioning is a subcategory of absolute positioning
        if position_type == LayoutPosition::Absolute || position_type == LayoutPosition::Fixed {
            // Get parent info before any mutable borrows
            let parent_info: Option<(usize, LogicalPosition, f32, f32, f32, f32)> = {
                let node = &tree.nodes[node_index];
                node.parent.and_then(|parent_idx| {
                    let parent_node = tree.get(parent_idx)?;
                    let parent_dom_id = parent_node.dom_node_id?;
                    let parent_position = get_position_type(ctx.styled_dom, Some(parent_dom_id));
                    if parent_position == LayoutPosition::Absolute
                        || parent_position == LayoutPosition::Fixed
                    {
                        calculated_positions.get(parent_idx).map(|parent_pos| {
                            (
                                parent_idx,
                                *parent_pos,
                                parent_node.box_props.border.left,
                                parent_node.box_props.border.top,
                                parent_node.box_props.padding.left,
                                parent_node.box_props.padding.top,
                            )
                        })
                    } else {
                        None
                    }
                })
            };

            // +spec:containing-block-p003 - §10.1: position:fixed CB = viewport (continuous media); position:absolute CB = padding edge of nearest positioned ancestor
            // +spec:box-model-p009 - §10.1: position:fixed CB = viewport; position:absolute CB = padding edge of nearest positioned ancestor
            // Determine containing block FIRST (before calculating size)
            // +spec:box-model-p011 - §10.1: position:fixed CB = viewport; position:absolute CB = padding edge of nearest positioned ancestor
            // +spec:box-model-p009 - §10.1: position:fixed CB = viewport (continuous media)
            // +spec:block-formatting-context-p009 - §10.1: fixed position CB = viewport
            // +spec:block-formatting-context-p010 - §10.1: position:fixed CB established by viewport (continuous media)
            // +spec:block-formatting-context-p049 - §10.1: position:fixed CB = viewport; position:absolute CB = padding edge of nearest positioned ancestor
            // +spec:block-formatting-context-p050 - §10.6.4: for fixed positioned elements, static position CB is initial CB (viewport)
            // +spec:containing-block-p026 - §10.6.4: for fixed positioned elements, static position CB is initial CB instead of viewport
            // +spec:height-calculation-p016 - §10.6.4: for fixed positioned elements, static position CB is the initial containing block
            // +spec:containing-block-p013 - §9.6.1: fixed positioning CB is established by the viewport
            // +spec:containing-block-p023 - §9.3: position:fixed is fixed with respect to viewport (does not move when scrolled)
            // +spec:containing-block-p027 - §9.6.1: for fixed positioned box, CB is established by the viewport
            // +spec:containing-block-p025 - §10.6.4: for fixed positioned elements, the containing block is the initial containing block
            // +spec:containing-block-p033 - §10.1: position:fixed CB = viewport (continuous media) or page area (paged media)
            // +spec:height-calculation-p049 - §10.1: position:fixed CB = viewport (continuous media) or page area (paged media)
            let containing_block_rect = if position_type == LayoutPosition::Fixed {
                // For paged media, use the page area instead of the viewport
                if let Some(ref frag_ctx) = ctx.fragmentation_context {
                    match frag_ctx {
                        crate::paged::FragmentationContext::Paged { page_size, .. } => {
                            LogicalRect::new(LogicalPosition::zero(), *page_size)
                        }
                        _ => viewport,
                    }
                } else {
                    viewport
                }
            } else {
                find_absolute_containing_block_rect(
                    tree,
                    node_index,
                    ctx.styled_dom,
                    calculated_positions,
                    viewport,
                )?
            };

            // Get node again after containing block calculation
            let node = &tree.nodes[node_index];

            // Calculate used size for out-of-flow elements (they don't get sized during normal
            // layout)
            let element_size = if let Some(size) = node.used_size {
                size
            } else {
                // Element hasn't been sized yet - calculate it now using containing block
                let intrinsic = node.intrinsic_sizes.unwrap_or_default();
                let size = crate::solver3::sizing::calculate_used_size_for_node(
                    ctx.styled_dom,
                    Some(dom_id),
                    containing_block_rect.size,
                    intrinsic,
                    &node.box_props,
                    ctx.viewport_size,
                )?;

                // Store the calculated size in the tree node
                if let Some(node_mut) = tree.get_mut(node_index) {
                    node_mut.used_size = Some(size);
                }

                size
            };

            // Resolve offsets using the now-known containing block size.
            let offsets =
                resolve_position_offsets(ctx.styled_dom, Some(dom_id), containing_block_rect.size);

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

            // +spec:height-calculation-p015 - §10.6.4: abs-pos non-replaced vertical constraint and 6-rule dispatch for top/height/bottom
            // +spec:height-calculation-p008 - §10.6: absolutely positioned non-replaced elements use §10.6.4 rules
            // +spec:height-calculation-p016 - §10.6.4: vertical constraint equation: top + margin-top + border-top + padding-top + height + padding-bottom + border-bottom + margin-bottom + bottom = CB height
            // +spec:height-calculation-p009 - §10.6.4: constraint equation for abs-pos non-replaced: top + margin-top + border-top-width + padding-top + height + padding-bottom + border-bottom-width + margin-bottom + bottom = CB height
            // +spec:containing-block-p026 - §10.6.4: vertical constraint for absolutely positioned non-replaced elements (top + margins + borders + padding + height + bottom = CB height)
            // +spec:block-formatting-context-p050 - §10.6.4: vertical constraint for absolutely positioned, non-replaced elements
            // +spec:box-model-p022 - §10.6.4 constraint: top + margin-top + border-top-width + padding-top + height + padding-bottom + border-bottom-width + margin-bottom + bottom = CB height
            // Constraint: top + margin_top + border_box_height + margin_bottom + bottom = CB_height
            // where border_box_height = element_size.height (already includes border + padding + content height)
            let node_for_margin = &tree.nodes[node_index];
            let margin_top = node_for_margin.box_props.margin.top;
            let margin_bottom = node_for_margin.box_props.margin.bottom;
            let margin_top_auto = node_for_margin.box_props.margin_auto.top;
            let margin_bottom_auto = node_for_margin.box_props.margin_auto.bottom;
            let cb_height = containing_block_rect.size.height;
            // +spec:height-calculation-p009 - §10.6.4: border_box_height combines border-top-width + padding-top + height + padding-bottom + border-bottom-width
            // +spec:box-model-p022 - border_box_height = border-top-width + padding-top + height + padding-bottom + border-bottom-width
            let border_box_height = element_size.height;

            // Check if CSS height property is auto
            let node_state = &ctx.styled_dom.styled_nodes.as_container()[dom_id].styled_node_state;
            let height_is_auto = get_css_height(ctx.styled_dom, dom_id, node_state).is_auto();

            let top_val = offsets.top;
            let bottom_val = offsets.bottom;
            let top_is_auto = top_val.is_none();
            let bottom_is_auto = bottom_val.is_none();

            // +spec:containing-block-p026 - §10.6.4: all three of top, height, bottom are auto - set top to static position and apply rule 3
            // +spec:block-formatting-context-p050 - §10.6.4: if all three of top, height, bottom are auto, set top to static position
            // +spec:box-model-p007 - CSS Flexbox: auto margins treated as zero when computing abspos static position
            // +spec:containing-block-p025 - §10.6.4: static position for top = distance from CB top to hypothetical box's top margin edge
            // +spec:floats-p044 - §9.8.4: top:auto positions element at current line (static position), as in change bars example
            // +spec:height-calculation-p014 - §10.6.4: static position for top = distance from CB top edge to top margin edge of hypothetical box in normal flow
            if top_is_auto && height_is_auto && bottom_is_auto {
                // +spec:height-calculation-p015 - §10.6.4: all three auto → set top to static, height from content per 10.6.7, solve for bottom
                // +spec:height-calculation-p016 - §10.6.4: all three of top/height/bottom auto - set top to static position, apply rule 3
                // +spec:height-calculation-p011 - §10.6.4: all three auto, top set to static, then height from content per 10.6.7, auto margins to 0, solve for bottom
                // +spec:height-calculation-p024 - §10.6.5: bottom is auto, so auto margin-top/margin-bottom are replaced with 0 (implicit: position uses static, margins unused)
                // Rule 3 (top and bottom auto, height not auto) applies after setting top to static,
                // but height is also auto here so height is content-based (already resolved).
                // Set top to static position, auto margins to 0, solve for bottom.
                final_pos.y = static_pos.y;
            } else if !top_is_auto && !bottom_is_auto && !height_is_auto {
                // +spec:height-calculation-p015 - §10.6.4/§10.6.5: none auto → solve auto margins or over-constrained; also handles replaced elements
                // +spec:height-calculation-p009 - §10.6.4: none of top/height/bottom are auto — solve for auto margins or handle over-constrained case
                // +spec:height-calculation-p010 - §10.6.5: abs-pos replaced elements also use this constraint; auto margin-top/margin-bottom resolved here
                // +spec:containing-block-p026 - §10.6.4: none of top/height/bottom are auto - handle auto margins or over-constrained
                // +spec:block-formatting-context-p050 - §10.6.4: none of top/height/bottom are auto (over-constrained or auto margins)
                let top = top_val.unwrap();
                let bottom = bottom_val.unwrap();
                let remaining = cb_height - top - border_box_height - bottom;

                if margin_top_auto && margin_bottom_auto {
                    // +spec:containing-block-p026 - §10.6.4: both margin-top and margin-bottom auto - solve with equal values
                    // +spec:height-calculation-p028 - §10.6.4: both margin-top and margin-bottom auto, solve with equal values
                    // +spec:height-calculation-p027 - §10.6.5: abs-pos replaced elements, both margin-top and margin-bottom auto, solve with equal values
                    let each_margin = remaining / 2.0;
                    final_pos.y = containing_block_rect.origin.y + top + each_margin;
                } else if margin_top_auto {
                    // +spec:containing-block-p026 - §10.6.4: one of margin-top/margin-bottom auto - solve for that value
                    // +spec:height-calculation-p028 - §10.6.4: margin-top auto, solve for margin-top value
                    let solved_margin_top = remaining - margin_bottom;
                    final_pos.y = containing_block_rect.origin.y + top + solved_margin_top;
                } else if margin_bottom_auto {
                    // +spec:containing-block-p026 - §10.6.4: margin-bottom auto - solve for it (position unaffected)
                    // +spec:height-calculation-p028 - §10.6.4: margin-bottom auto, solve for margin-bottom value
                    final_pos.y = containing_block_rect.origin.y + top + margin_top;
                } else {
                    // +spec:containing-block-p026 - §10.6.4: over-constrained - ignore bottom and solve for that value
                    // +spec:height-calculation-p028 - §10.6.4: over-constrained, ignore bottom and solve for bottom
                    final_pos.y = containing_block_rect.origin.y + top + margin_top;
                }
            } else if top_is_auto && height_is_auto && !bottom_is_auto {
                // +spec:height-calculation-p015 - §10.6.4 rule 1: top+height auto, bottom not auto → height from content, auto margins to 0, solve for top
                // +spec:containing-block-p026 - §10.6.4 rule 1: top+height auto, bottom not auto - height from content, auto margins to 0, solve for top
                // +spec:block-formatting-context-p050 - §10.6.4 rule 1: top and height auto, bottom not auto
                let bottom = bottom_val.unwrap();
                let m_top = if margin_top_auto { 0.0 } else { margin_top };
                let m_bottom = if margin_bottom_auto { 0.0 } else { margin_bottom };
                let solved_top = cb_height - m_top - border_box_height - m_bottom - bottom;
                final_pos.y = containing_block_rect.origin.y + solved_top + m_top;
            } else if top_is_auto && bottom_is_auto && !height_is_auto {
                // +spec:height-calculation-p015 - §10.6.4 rule 2: top+bottom auto, height not auto → set top to static, solve for bottom
                // +spec:containing-block-p026 - §10.6.4 rule 2: top+bottom auto, height not auto - set top to static position, solve for bottom
                // +spec:block-formatting-context-p050 - §10.6.4 rule 2: top and bottom auto, height not auto
                // +spec:height-calculation-p024 - §10.6.5: bottom is auto, so auto margin-top/margin-bottom are replaced with 0 (implicit in static position)
                final_pos.y = static_pos.y;
            } else if height_is_auto && bottom_is_auto && !top_is_auto {
                // +spec:height-calculation-p015 - §10.6.4 rule 3: height+bottom auto, top not auto → height from content per 10.6.7, auto margins to 0, solve for bottom
                // +spec:height-calculation-p011 - §10.6.4 rule 3: height+bottom auto, top not auto - height based on content per 10.6.7, auto margins to 0, solve for bottom
                // +spec:containing-block-p026 - §10.6.4 rule 3: height+bottom auto, top not auto - height from content, auto margins to 0, solve for bottom
                // +spec:block-formatting-context-p050 - §10.6.4 rule 3: height and bottom auto, top not auto
                let top = top_val.unwrap();
                // +spec:height-calculation-p024 - §10.6.5: bottom is auto, so auto margin-top is replaced with 0
                let m_top = if margin_top_auto { 0.0 } else { margin_top };
                final_pos.y = containing_block_rect.origin.y + top + m_top;
            } else if top_is_auto && !height_is_auto && !bottom_is_auto {
                // +spec:height-calculation-p016 - §10.6.4 rule 4: top auto, height+bottom not auto - auto margins to 0, solve for top
                // +spec:height-calculation-p015 - §10.6.4 rule 4: top auto, height+bottom not auto → auto margins to 0, solve for top
                // +spec:containing-block-p026 - §10.6.4 rule 4: top auto, height+bottom not auto - auto margins to 0, solve for top
                // +spec:block-formatting-context-p050 - §10.6.4 rule 4: top auto, height and bottom not auto
                // +spec:height-calculation-p007 - §10.6.4: top is auto, height and bottom not auto, set auto margins to 0, solve for top
                let bottom = bottom_val.unwrap();
                let m_top = if margin_top_auto { 0.0 } else { margin_top };
                let m_bottom = if margin_bottom_auto { 0.0 } else { margin_bottom };
                let solved_top = cb_height - m_top - border_box_height - m_bottom - bottom;
                final_pos.y = containing_block_rect.origin.y + solved_top + m_top;
            } else if height_is_auto && !top_is_auto && !bottom_is_auto {
                // +spec:height-calculation-p016 - §10.6.4 rule 5: height auto, top+bottom not auto - auto margins to 0, solve for height
                // +spec:height-calculation-p015 - §10.6.4 rule 5: height auto, top+bottom not auto → auto margins to 0, solve for height
                // +spec:containing-block-p026 - §10.6.4 rule 5: height auto, top+bottom not auto - auto margins to 0, solve for height
                // +spec:block-formatting-context-p050 - §10.6.4 rule 5: height auto, top and bottom not auto
                let top = top_val.unwrap();
                let m_top = if margin_top_auto { 0.0 } else { margin_top };
                final_pos.y = containing_block_rect.origin.y + top + m_top;
            } else if bottom_is_auto && !top_is_auto && !height_is_auto {
                // +spec:height-calculation-p016 - §10.6.4 rule 6: bottom auto, top+height not auto - auto margins to 0, solve for bottom
                // +spec:height-calculation-p015 - §10.6.4 rule 6: bottom auto, top+height not auto → auto margins to 0, solve for bottom
                // +spec:containing-block-p026 - §10.6.4 rule 6: bottom auto, top+height not auto - auto margins to 0, solve for bottom
                // +spec:block-formatting-context-p050 - §10.6.4 rule 6: bottom auto, top and height not auto
                // +spec:height-calculation-p024 - §10.6.5: bottom is auto, so auto margin-top/margin-bottom are replaced with 0
                // Auto margins to 0, solve for bottom (position from top)
                let top = top_val.unwrap();
                let m_top = if margin_top_auto { 0.0 } else { margin_top };
                final_pos.y = containing_block_rect.origin.y + top + m_top;
            } else {
                // Fallback (shouldn't be reached, all cases covered above)
                final_pos.y = static_pos.y;
            }

            // +spec:floats-p022 - §9.8.4: top side of outer box is 'top' below top of CB, left side is 'left' from left side of CB
            // +spec:floats-p044 - §9.8.4: left offset positions abs element relative to CB left edge (e.g. left:-1em for change bars)
            // +spec:containing-block-p012 - §9.8.4: top/left offsets position box relative to its containing block
            // +spec:containing-block-p022 - §9.8.4: top/left offsets position the box relative to its containing block (e.g. top:200px, left:200px from CB edges)
            // Horizontal Positioning
            if let Some(left) = offsets.left {
                final_pos.x = containing_block_rect.origin.x + left;
            } else if let Some(right) = offsets.right {
                final_pos.x = containing_block_rect.origin.x + containing_block_rect.size.width
                    - element_size.width
                    - right;
            } else {
                final_pos.x = static_pos.x;
            }

            calculated_positions.insert(node_index, final_pos);
        }
    }
    Ok(())
}

/// Final pass to shift relatively positioned elements from their static flow position.
///
/// This function now correctly resolves percentage-based offsets for `top`, `left`, etc.
/// According to the CSS spec, for relatively positioned elements, these percentages are
/// relative to the dimensions of the parent element's content box.
pub fn adjust_relative_positions<T: ParsedFontTrait>(
    ctx: &mut LayoutContext<'_, T>,
    tree: &LayoutTree,
    calculated_positions: &mut super::PositionVec,
    viewport: LogicalRect, // The viewport is needed if the root element is relative.
) -> Result<()> {
    // Iterate through all nodes. We need the index to modify the position map.
    for node_index in 0..tree.nodes.len() {
        let node = &tree.nodes[node_index];
        let position_type = get_position_type(ctx.styled_dom, node.dom_node_id);

        // +spec:floats-p022 - §9.8.4: relative positioning shifts box from normal flow position (used with absolute for change bars example)
        // +spec:floats-p044 - §9.8.4: relative positioning offsets paragraph from left edge of CB (e.g. left:10px shifts it right, reserving margin)
        // +spec:containing-block-p023 - §9.3: position:static is normal flow, top/right/bottom/left do not apply (skipped here)
        // Early continue for non-relative positioning
        if position_type != LayoutPosition::Relative {
            continue;
        }

        // +spec:containing-block-p003 - §10.1: for relative/static, CB is content edge of nearest block container or formatting context ancestor
        // +spec:box-model-p009 - §10.1: for relative/static, CB is content edge of nearest block container
        // +spec:block-formatting-context-p009 - §10.1: for relative/static, CB is content edge of nearest block container
        // For `position: relative`, this is the parent's content box size.
        let containing_block_size = node.parent
            .and_then(|parent_idx| tree.get(parent_idx))
            .map(|parent_node| {
                // Get parent's writing mode to correctly calculate its inner (content) size.
                let parent_dom_id = parent_node.dom_node_id.unwrap_or(NodeId::ZERO);
                let parent_node_state =
                    &ctx.styled_dom.styled_nodes.as_container()[parent_dom_id].styled_node_state;
                let parent_wm =
                    get_writing_mode(ctx.styled_dom, parent_dom_id, parent_node_state)
                    .unwrap_or_default();
                let parent_used_size = parent_node.used_size.unwrap_or_default();
                parent_node.box_props.inner_size(parent_used_size, parent_wm)
            })
            // The root element is relatively positioned. Its containing block is the viewport.
            .unwrap_or(viewport.size);

        // Resolve offsets using the calculated containing block size.
        let offsets =
            resolve_position_offsets(ctx.styled_dom, node.dom_node_id, containing_block_size);

        // Get a mutable reference to the position and apply the offsets.
        let Some(current_pos) = calculated_positions.get_mut(node_index) else {
            continue;
        };

        let initial_pos = *current_pos;

        // +spec:containing-block-p023 - §9.3: position:relative offsets box from normal flow position; following boxes calculated as if B were not offset
        // top/bottom/left/right offsets are applied relative to the static position.
        let mut delta_x = 0.0;
        let mut delta_y = 0.0;

        // According to CSS 2.1 Section 9.3.2:
        // - For `top` and `bottom`: if both are specified, `top` wins and `bottom` is ignored
        // - For `left` and `right`: depends on direction (ltr/rtl)
        //   - In LTR: if both specified, `left` wins and `right` is ignored
        //   - In RTL: if both specified, `right` wins and `left` is ignored

        // +spec:block-formatting-context-p016 - §9.4.3: top moves boxes down, bottom moves up;
        // both auto → 0; one auto → negative of other; neither auto → bottom ignored (top wins)
        // Vertical positioning: `top` takes precedence over `bottom`
        if let Some(top) = offsets.top {
            delta_y = top;
        } else if let Some(bottom) = offsets.bottom {
            delta_y = -bottom;
        }

        // Horizontal positioning: depends on direction
        // Get the direction for this element
        let node_dom_id = node.dom_node_id.unwrap_or(NodeId::ZERO);
        let node_state = &ctx.styled_dom.styled_nodes.as_container()[node_dom_id].styled_node_state;

        use azul_css::props::style::StyleDirection;
        let direction = match get_direction_property(ctx.styled_dom, node_dom_id, node_state) {
            MultiValue::Exact(v) => v,
            _ => StyleDirection::Ltr,
        };
        match direction {
            StyleDirection::Ltr => {
                // In LTR mode: `left` takes precedence over `right`
                if let Some(left) = offsets.left {
                    delta_x = left;
                } else if let Some(right) = offsets.right {
                    delta_x = -right;
                }
            }
            StyleDirection::Rtl => {
                // In RTL mode: `right` takes precedence over `left`
                if let Some(right) = offsets.right {
                    delta_x = -right;
                } else if let Some(left) = offsets.left {
                    delta_x = left;
                }
            }
        }

        // Only apply the shift if there is a non-zero delta.
        if delta_x != 0.0 || delta_y != 0.0 {
            current_pos.x += delta_x;
            current_pos.y += delta_y;

            ctx.debug_log(&format!(
                "Adjusted relative element #{} from {:?} to {:?} (delta: {}, {})",
                node_index, initial_pos, *current_pos, delta_x, delta_y
            ));
        }
    }
    Ok(())
}

// +spec:box-model-p009 - §10.1: absolute CB = padding edge of nearest positioned ancestor; fallback to initial CB
/// Helper to find the containing block for an absolutely positioned element.
/// CSS 2.1 Section 10.1: The containing block for absolutely positioned elements
/// is the padding box of the nearest positioned ancestor.
// +spec:box-model-p011 - §10.1: absolute CB = padding edge of nearest positioned ancestor; if none, initial CB
// +spec:box-model-p009 - §10.1: absolute CB = padding edge of nearest ancestor with position absolute/relative/fixed; fallback to initial CB
// +spec:block-formatting-context-p009 - §10.1: absolute CB = padding edge of nearest ancestor with position absolute/relative/fixed; fallback to initial CB
// +spec:block-formatting-context-p010 - §10.1: position:absolute CB is padding edge of nearest positioned ancestor; falls back to initial CB
// +spec:block-formatting-context-p049 - §10.1: position:absolute CB = padding edge of nearest ancestor with position absolute/relative/fixed; if none, initial CB
// +spec:containing-block-p004 - §10.1: for position:absolute, CB = nearest ancestor with position absolute/relative/fixed
// +spec:containing-block-p003 - §10.1: position:absolute CB = padding edge of nearest ancestor with position absolute/relative/fixed; if none, initial CB
// +spec:containing-block-p007 - §10.1: containing block for abspos is formed by the padding edge of the ancestor
// +spec:containing-block-p005 - absolutely positioned element CB = padding edges of closest positioned ancestor (not necessarily parent)
// +spec:containing-block-p006 - glossary: containing block chain = sequence of successive CBs forming ancestor-descendant chain; abspos CB = padding edges of closest positioned ancestor
// +spec:height-calculation-p049 - §10.1: position:absolute CB = padding edge of nearest ancestor with position absolute/relative/fixed; if none, initial CB
// +spec:containing-block-p009 - §10.1: walks ancestors to find positioned box; if none found, falls back to initial containing block
// +spec:containing-block-p012 - §9.8.4: containing block for positioned box = nearest positioned ancestor; if none, initial containing block
// +spec:containing-block-p017 - §9.8.4: containing block for a positioned box is established by the nearest positioned ancestor (or initial CB)
// +spec:containing-block-p021 - §10.1 example: abspos CB = nearest positioned ancestor; if none, initial CB
// +spec:containing-block-p022 - §9.8.4: containing block for a positioned box is established by the nearest positioned ancestor (or, if none exists, the initial containing block)
// +spec:containing-block-p030 - §10.1 example: positioning an element makes its CB the nearest positioned ancestor (e.g., positioning "em1" makes its CB "div1")
// +spec:containing-block-p041 - css-sizing-3 §2: the size of the containing block of an absolutely positioned element is always definite with respect to that element
// +spec:floats-p022 - §9.8.4: CB for absolutely positioned box = nearest positioned ancestor; if none, initial CB
fn find_absolute_containing_block_rect(
    tree: &LayoutTree,
    node_index: usize,
    styled_dom: &StyledDom,
    calculated_positions: &super::PositionVec,
    viewport: LogicalRect,
) -> Result<LogicalRect> {
    let mut current_parent_idx = tree.get(node_index).and_then(|n| n.parent);

    while let Some(parent_index) = current_parent_idx {
        let parent_node = tree.get(parent_index).ok_or(LayoutError::InvalidTree)?;

        // +spec:floats-p021 - §9.8.4: containing block for positioned box is nearest positioned ancestor (or initial CB if none exists)
        // +spec:floats-p044 - §9.8.4: CB for abs-pos change bars is established by the relatively positioned P (in its final position after offset)
        // +spec:containing-block-p030 - §10.1 example: nearest positioned ancestor becomes CB for positioned descendant
        if get_position_type(styled_dom, parent_node.dom_node_id) != LayoutPosition::Static {
            // +spec:floats-p022 - §9.8.4: setting position:relative means the box may serve as CB for positioned descendants
            // +spec:floats-p021 - §9.8.4: setting position:relative means the box may serve as CB for positioned descendants; if not positioned, CB is initial CB
            // +spec:containing-block-p017 - §9.8.4: position:relative makes a box serve as CB for positioned descendants
            // +spec:containing-block-p022 - §9.8.4: setting position:relative means the box may serve as the containing block for positioned descendants
            // +spec:containing-block-p004 - §10.1: if ancestor is inline, CB is bounding box of
            // padding boxes of first and last inline boxes (undefined if split across lines in
            // CSS 2.2). TODO: inline ancestor CB is not yet implemented; we currently treat
            // inline ancestors the same as block ancestors (using padding edge).
            // +spec:containing-block-p038 - §10.1: if ancestor is inline, CB = bounding box of padding boxes of first and last inline boxes; undefined if split across multiple lines in CSS 2.2 (TODO: not yet implemented, treating inline ancestors same as block ancestors)
            // +spec:containing-block-p017 - §9.8.4: for inline box split across lines, first inline box's top/left edges serve as 'top'/'left' offset references (TODO: not yet implemented)

            // +spec:containing-block-p018 - §10.1: abs-pos CB based on block container uses padding box for percentage width resolution
            // +spec:containing-block-p004 - §10.1: for block-level ancestors, CB = padding edge
            // calculated_positions stores margin-box positions
            let margin_box_pos = calculated_positions
                .get(parent_index)
                .copied()
                .unwrap_or_default();
            // used_size is the border-box size
            let border_box_size = parent_node.used_size.unwrap_or_default();

            // +spec:containing-block-p007 - §10.1: CB formed by padding edge of ancestor (padding-box origin = margin-box + border)
            // Calculate padding-box origin (margin-box + border)
            let padding_box_pos = LogicalPosition::new(
                margin_box_pos.x + parent_node.box_props.border.left,
                margin_box_pos.y + parent_node.box_props.border.top,
            );

            // +spec:containing-block-p007 - §10.1: CB size = padding-box size (border-box minus borders)
            // +spec:height-calculation-p033 - §10.5: for abs-pos elements whose CB is based on a
            // block-level element, percentage height is calculated w.r.t. padding box (change from CSS1)
            let padding_box_size = LogicalSize::new(
                border_box_size.width
                    - parent_node.box_props.border.left
                    - parent_node.box_props.border.right,
                border_box_size.height
                    - parent_node.box_props.border.top
                    - parent_node.box_props.border.bottom,
            );

            return Ok(LogicalRect::new(padding_box_pos, padding_box_size));
        }
        current_parent_idx = parent_node.parent;
    }

    // +spec:floats-p022 - §9.8.4: if we do not position the outer box, the CB for inner becomes the initial containing block
    // +spec:floats-p021 - §9.8.4: if outer box is not positioned, CB for inner becomes the initial containing block
    // +spec:containing-block-p018 - §10.1: no positioned ancestor means abs-pos CB = initial containing block
    // +spec:containing-block-p004 - §10.1: if no positioned ancestor, CB = initial containing block
    // +spec:containing-block-p008 - §10.1: if there is no positioned ancestor, the containing block is the initial containing block
    // +spec:containing-block-p009 - §10.1: when no positioned ancestor boxes exist, CB becomes the initial containing block
    // +spec:containing-block-p012 - §9.8.4: if no positioned ancestor exists, use initial containing block
    // +spec:containing-block-p017 - §9.8.4: if no positioned ancestor, CB becomes the initial containing block
    // +spec:containing-block-p022 - §9.8.4: if outer box is not positioned, CB for inner becomes the initial containing block
    // +spec:height-calculation-p049 - §10.1: no positioned ancestor found, abs-pos CB falls back to initial containing block (viewport)
    Ok(viewport)
}
