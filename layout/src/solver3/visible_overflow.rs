//! What reaches out of the children of a box and is still its content.
//!
//! The scrollable overflow of a box holds the border boxes of ALL its descendants, as far as nothing
//! between them and the box clips them (CSS Overflow 3 §2.2). The flow reports the margin boxes of
//! the children alone: a paragraph of 200 px with a line of 500 px in it was 200 px of content, and
//! the scroll box around it had no bar and no way to the end of the line.
//!
//! Every box stores what its content spans ([`LayoutNodeWarm::overflow_content_size`]), with what
//! reaches out of its children, so one look at the children is enough on each level.
//!
//! It counts for the scroll bars and the scroll range, never for a size: a box of automatic height is
//! as tall as its flow (CSS 2.2 10.6.3).
//!
//! Not counted: the boxes a flex or grid container holds (taffy counts them, and asks the other boxes
//! for theirs), the parts of a table (the rows read a cell's extent as its size), an inline-block that
//! overflows inside a line, boxes out of the flow, and the offset of `position: relative`.
//!
//! [`LayoutNodeWarm::overflow_content_size`]: super::layout_tree::LayoutNodeWarm::overflow_content_size

use std::collections::BTreeMap;

use azul_core::{
    dom::{FormattingContext, NodeId},
    geom::{LogicalPosition, LogicalSize},
    spaces::Inclusivity,
    styled_dom::{StyledDom, StyledNodeState},
};
use azul_css::props::layout::LayoutOverflow;

use super::{
    geometry::BoxProps,
    getters::{get_overflow_x, get_overflow_y, MultiValue},
    layout_tree::{LayoutNodeId, LayoutTree},
    pos_get, PositionVec,
};

/// What the content of a box spans.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ContentSpan {
    /// All of it: what the box stores, and what its scroll range is made of.
    pub whole: LogicalSize,
    /// As the scroll bars ask for it, against the CONTENT box. What reaches out of a child has no
    /// end padding after it: it may lie over the padding without anything to scroll to.
    pub for_bars: LogicalSize,
}

impl ContentSpan {
    /// The span of a box whose flow spans `flow` and whose children reach to `reach`, both counted
    /// from its content box. The viewport's scroller (`is_viewport`) counts from the window's corner.
    pub(crate) fn of(flow: LogicalSize, reach: LogicalSize, props: &BoxProps, is_viewport: bool) -> Self {
        let larger = |width: f32, height: f32| LogicalSize::new(flow.width.max(width), flow.height.max(height));
        if is_viewport {
            let left = props.margin.left + props.border.left + props.padding.left;
            let top = props.margin.top + props.border.top + props.padding.top;
            let whole = larger(left + reach.width, top + reach.height);
            return Self { whole, for_bars: whole };
        }
        Self {
            whole: larger(reach.width, reach.height),
            for_bars: larger(
                reach.width - props.padding.right,
                reach.height - props.padding.bottom,
            ),
        }
    }
}

/// How far the children of `index` and what overflows out of them reach, counted from its content box.
/// `positions` are its children in the flow, as its layout placed them. Zero for a box that counts its
/// flow alone (see the module).
#[must_use]
pub(crate) fn reach_of_children(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    index: usize,
    positions: &BTreeMap<usize, LogicalPosition>,
) -> LogicalSize {
    let mut reach = LogicalSize::zero();
    if counts_its_flow_alone(tree, index) {
        return reach;
    }
    for (&child, &at) in positions {
        let content = tree
            .warm(LayoutNodeId::new(child))
            .and_then(|warm| warm.overflow_content_size)
            .unwrap_or_default();
        if let Some(far) = far_corner(styled_dom, tree, LayoutNodeId::new(child), at, content) {
            reach.width = reach.width.max(far.width);
            reach.height = reach.height.max(far.height);
        }
    }
    reach
}

/// How far `content` - what the content of `from` spans - reaches in the content box of `host`, a box
/// around it: the way of one paragraph that grew, without a layout. `origins` are the border boxes'
/// places in the window. `None` when a box on the way was not laid out, or `host` is not around `from`.
#[must_use]
pub(crate) fn reach_in_ancestor(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    origins: &PositionVec,
    from: LayoutNodeId,
    host: LayoutNodeId,
    content: LogicalSize,
) -> Option<LogicalSize> {
    let mut inner = from;
    let mut reach = content;
    for outer in tree.ancestor_chain(from, Inclusivity::AncestorsOnly) {
        let place = pos_get(origins, inner.index())?;
        let around = pos_get(origins, outer.index())?;
        let props = tree.get(outer)?.box_props.unpack();
        let at = LogicalPosition::new(
            place.x - around.x - props.border.left - props.padding.left,
            place.y - around.y - props.border.top - props.padding.top,
        );
        reach = far_corner(styled_dom, tree, inner, at, reach)?;
        if outer == host {
            return Some(reach);
        }
        inner = outer;
    }
    None
}

/// The far corner of the box `index` at `at`, with what overflows out of it. `content` is what its
/// content spans, from its content box. `None` for a box without a size.
fn far_corner(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    index: LayoutNodeId,
    at: LogicalPosition,
    content: LogicalSize,
) -> Option<LogicalSize> {
    let node = tree.get(index)?;
    let mut far = node.used_size?;
    let props = node.box_props.unpack();
    let right = props.border.left + props.padding.left + content.width;
    let bottom = props.border.top + props.padding.top + content.height;
    // The style is read only for a box whose content is larger than the box.
    if right > far.width && shows_its_overflow(styled_dom, node.dom_node_id, get_overflow_x) {
        far.width = right;
    }
    if bottom > far.height && shows_its_overflow(styled_dom, node.dom_node_id, get_overflow_y) {
        far.height = bottom;
    }
    Some(LogicalSize::new(at.x + far.width, at.y + far.height))
}

/// The computed `overflow` of one axis.
type OverflowOf = fn(&StyledDom, NodeId, &StyledNodeState) -> MultiValue<LayoutOverflow>;

/// Whether what overflows a box on this axis is seen outside of it. An anonymous box clips nothing.
fn shows_its_overflow(styled_dom: &StyledDom, node: Option<NodeId>, axis: OverflowOf) -> bool {
    let Some(id) = node else {
        return true;
    };
    let nodes = styled_dom.styled_nodes.as_container();
    nodes
        .get(id)
        .is_none_or(|node| !axis(styled_dom, id, &node.styled_node_state).is_clipped())
}

/// Whether the extent of this box is its flow and nothing else (the reasons are in the module's text).
fn counts_its_flow_alone(tree: &LayoutTree, index: usize) -> bool {
    let index = LayoutNodeId::new(index);
    let Some(node) = tree.get(index) else {
        return true;
    };
    match node.formatting_context {
        FormattingContext::Flex
        | FormattingContext::Grid
        | FormattingContext::Table
        | FormattingContext::TableRowGroup
        | FormattingContext::TableRow
        | FormattingContext::TableCell
        | FormattingContext::TableColumnGroup
        | FormattingContext::TableCaption => true,
        FormattingContext::Block { .. }
        | FormattingContext::Inline
        | FormattingContext::InlineBlock
        | FormattingContext::Float(_)
        | FormattingContext::OutOfFlow(_)
        | FormattingContext::Contents
        | FormattingContext::None => tree
            .warm(index)
            .is_some_and(|warm| warm.inline_layout_result.is_some()),
    }
}

#[cfg(test)]
#[path = "visible_overflow_test.rs"]
mod visible_overflow_test;
