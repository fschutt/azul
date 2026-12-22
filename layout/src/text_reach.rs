//! How far a changed text reaches: whether another text in a paragraph can give any box of the page another
//! size or place.
//!
//! A typed letter changes the text of one box and, nearly always, nothing else: the box is as wide as what it
//! stands in and has as many lines as before. Then the paragraph is shaped, its part of the drawing list is made
//! again, and that is all. The page was laid out for every letter all the same: the width of the TEXT was held
//! against the width of the BOX, which are equal only when a line happens to be full. On a page of 4,000 nodes
//! that cost more than half of the letter (every node compared, the drawing list made a second time).
//!
//! The question is asked of the boxes above the text, from the text up. Each either takes its width from what
//! it stands in (then the next one is asked), has one of its own (then nothing above it can feel the text), or
//! takes it from its content (then the page is laid out). What is not known to be safe counts as the last.
//! With `AZ_PATCH_VERIFY` (the tests) each "no" is held against a layout of the whole page.

use azul_core::{
    dom::{FormattingContext, NodeId},
    geom::LogicalSize,
    styled_dom::StyledDom,
};
use azul_css::props::{
    basic::SizeMetric,
    layout::{
        LayoutAlignItems, LayoutAlignSelf, LayoutBoxSizing, LayoutFlexBasis, LayoutFlexDirection, LayoutFlexWrap, LayoutFloat,
        LayoutPosition, LayoutWidth, LayoutWritingMode,
    },
    property::{CssProperty, CssPropertyType},
};

use crate::solver3::{
    geometry::UnresolvedMargin,
    layout_tree::{ComputedLayoutStyle, LayoutNodeId, LayoutTree},
};

/// What the text of one paragraph takes up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextExtent {
    pub size: LogicalSize,
    /// The line the box is aligned by, where it has one.
    pub baseline: Option<f32>,
}

/// Lengths this close are the arithmetic of two layouts of one text.
const SAME: f32 = 0.05;

/// What the kept edges of one box can be off by: six of them, each kept in tenths of a pixel.
const ROUNDED_EDGES: f32 = 0.3;

fn same(a: f32, b: f32) -> bool {
    (a - b).abs() <= SAME
}

/// Whether the page has to be laid out because the text of the inline formatting context at `ifc` was `before`
/// and is `now`.
pub(crate) fn text_moves_a_box(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    ifc: usize,
    before: TextExtent,
    now: TextExtent,
) -> bool {
    let same_baseline = match (before.baseline, now.baseline) {
        (Some(a), Some(b)) => same(a, b),
        (None, None) => true,
        _ => false,
    };
    // (Not of the widest line alone: a letter in the last line of a paragraph makes its text longer too, and a box
    // that follows the content follows the whole of it.)
    !same_baseline
        || !same(before.size.height, now.size.height)
        || a_box_follows_the_lines(tree, ifc)
        || a_width_follows_the_text(styled_dom, tree, ifc, before.size.width, now.size.width)
}

/// Whether a box inside the paragraph stands where its lines put it although it is on none: a positioned box without
/// a place of its own.
fn a_box_follows_the_lines(tree: &LayoutTree, ifc: usize) -> bool {
    let mut open: Vec<usize> = tree.children(ifc).to_vec();
    let mut seen = 0usize;
    while let Some(index) = open.pop() {
        seen += 1;
        let out_of_flow = tree.warm(LayoutNodeId::new(index)).is_none_or(|warm| {
            matches!(warm.computed_style.position, LayoutPosition::Absolute | LayoutPosition::Fixed)
        });
        if out_of_flow || seen > tree.nodes.len() {
            return true;
        }
        open.extend_from_slice(tree.children(index));
    }
    false
}

/// The edges of the boxes on the lines (a padded piece of the text), all of them: how many stand on one line is not
/// asked.
fn edges_on_the_lines(tree: &LayoutTree, ifc: usize) -> f32 {
    let mut open: Vec<usize> = tree.children(ifc).to_vec();
    let mut around = 0.0;
    // (Each is seen once: `a_box_follows_the_lines` came before and went over all of them.)
    while let Some(index) = open.pop() {
        if let Some(node) = tree.get(LayoutNodeId::new(index)) {
            let edges = node.box_props.unpack();
            around += edges.padding.left + edges.padding.right + edges.border.left + edges.border.right;
            around += edges.margin.left.max(0.0) + edges.margin.right.max(0.0);
        }
        open.extend_from_slice(tree.children(index));
    }
    around
}

/// Whether the first line of the text at `ifc` starts further in than the others: its extent says nothing of that.
fn is_indented(styled_dom: &StyledDom, tree: &LayoutTree, ifc: usize) -> bool {
    // (The box made around a text has no node: what it stands in says the indent, and it is handed down.)
    let node = |index: usize| tree.get(LayoutNodeId::new(index));
    let id = node(ifc).and_then(|n| n.dom_node_id.or_else(|| node(n.parent?)?.dom_node_id));
    id.is_none_or(|id| match property_of(styled_dom, id, CssPropertyType::TextIndent) {
        Some(CssProperty::TextIndent(v)) => v.get_property().is_some_and(|indent| indent.inner.number.get() != 0.0),
        _ => false,
    })
}

/// Whether a box above the text (or its own) takes its width from it. `before`, `now`: the text's own widths.
fn a_width_follows_the_text(styled_dom: &StyledDom, tree: &LayoutTree, ifc: usize, before: f32, now: f32) -> bool {
    // What the wider of the two needs at most and the narrower one at least, with the edges around it.
    let (mut needed, mut fills) = (before.max(now) + edges_on_the_lines(tree, ifc), before.min(now));
    // Whether the box that is asked now is made of more than `needed`, and what its content comes to is not known
    // here: something stands beside the text, or its first line is indented.
    let mut with_others = is_indented(styled_dom, tree, ifc);
    let mut at = ifc;
    // A chain of parents is at most as long as the tree; the bound keeps a corrupt one from hanging the letter.
    for _ in 0..=tree.nodes.len() {
        let (Some(node), Some(warm)) = (tree.get(LayoutNodeId::new(at)), tree.warm(LayoutNodeId::new(at))) else {
            return true;
        };
        let style = &warm.computed_style;
        if style.writing_mode != LayoutWritingMode::HorizontalTb {
            return true;
        }
        // A box that floats is as wide as its content, and a part of a table as wide as its column, whatever it says.
        let table = matches!(
            node.formatting_context,
            FormattingContext::Table
                | FormattingContext::TableRowGroup
                | FormattingContext::TableRow
                | FormattingContext::TableCell
                | FormattingContext::TableColumnGroup
                | FormattingContext::TableCaption
        );
        if table || style.float != LayoutFloat::None {
            return true;
        }
        let Some(parent_index) = node.parent else {
            // The root is as wide as the window, or as it says.
            return style.width.as_ref().is_some_and(is_of_its_content);
        };
        let Some(parent) = tree.get(LayoutNodeId::new(parent_index)) else {
            return true;
        };
        let edges = node.box_props.unpack();
        let around = edges.padding.left + edges.padding.right + edges.border.left + edges.border.right;
        // (The gutter of a scrollbar counts for the most only: it may be there or not.)
        let gutter = warm.scrollbar_info.as_ref().map_or(0.0, |bars| bars.scrollbar_width);
        needed += around + gutter + edges.margin.left.max(0.0) + edges.margin.right.max(0.0) + ROUNDED_EDGES;
        fills += around + edges.margin.left + edges.margin.right - ROUNDED_EDGES;
        let used = node.used_size.map_or(0.0, |size| size.width);
        let in_a_flex_row = parent.formatting_context == FormattingContext::Flex
            && Flex::of(styled_dom, tree, parent_index).is_none_or(|flex| !flex.is_column);
        let width = match own_width(style) {
            // (The basis of an item of a row takes the place of its width.)
            Width::Definite if in_a_flex_row && Flex::of(styled_dom, tree, at).is_none_or(|flex| flex.has_definite_basis) => {
                Width::OfWhatItStandsIn
            }
            width => width,
        };
        match width {
            // As wide as it says, whatever is in it - unless it is an item of a row that has to give way: that far
            // and no further than its content. (It has the width it says and either text fills it: neither lets it
            // give way.)
            Width::Definite => {
                return (in_a_flex_row || parent.formatting_context == FormattingContext::Grid)
                    && !shrinks_below_its_content(style)
                    && (with_others || needed >= used)
                    && !(fills >= used && has_the_width_it_says(styled_dom, tree, at, used));
            }
            Width::OfItsContent => return true,
            Width::OfWhatItStandsIn | Width::AShare => {}
        }
        if matches!(style.position, LayoutPosition::Absolute | LayoutPosition::Fixed) {
            // Its own size may follow the text (shrink-to-fit); nothing around it does.
            return true;
        }
        let goes_on = match (&node.formatting_context, &parent.formatting_context) {
            // On a line: as wide as its content.
            (FormattingContext::InlineBlock, _) => false,
            // A block in a block, and the box the engine makes for a text in either.
            (_, FormattingContext::Block { .. }) => true,
            (_, FormattingContext::Inline | FormattingContext::InlineBlock) => fills_its_parent(tree, at),
            (_, FormattingContext::Flex) => {
                let beside = has_others_beside_it(styled_dom, tree, at, parent_index);
                let stays = item_is_as_wide_as_its_place(styled_dom, tree, at, parent_index, needed, with_others, used);
                with_others |= beside;
                stays
            }
            _ => false,
        };
        if !goes_on {
            return true;
        }
        at = parent_index;
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Width {
    Definite,
    /// None said.
    OfWhatItStandsIn,
    /// A percentage of what it stands in.
    AShare,
    OfItsContent,
}

const fn is_of_the_window(unit: SizeMetric) -> bool {
    matches!(unit, SizeMetric::Vw | SizeMetric::Vh | SizeMetric::Vmin | SizeMetric::Vmax)
}

const fn is_of_its_content(width: &LayoutWidth) -> bool {
    matches!(width, LayoutWidth::MinContent | LayoutWidth::MaxContent | LayoutWidth::FitContent(_) | LayoutWidth::Calc(_))
}

fn own_width(style: &ComputedLayoutStyle) -> Width {
    match &style.width {
        Some(width) if is_of_its_content(width) => Width::OfItsContent,
        Some(LayoutWidth::Px(width)) if width.to_percent().is_some() => Width::AShare,
        // (One in a unit of the window reaches a flex box as `auto`: `taffy_bridge`, no viewport there.)
        Some(LayoutWidth::Px(width)) if is_of_the_window(width.metric) => Width::OfItsContent,
        Some(LayoutWidth::Px(_)) => Width::Definite,
        _ => Width::OfWhatItStandsIn,
    }
}

/// Whether the box at `index`, `used` wide from edge to edge, has the width it says in pixels. (`false` for a width in
/// another unit: not known here.)
fn has_the_width_it_says(styled_dom: &StyledDom, tree: &LayoutTree, index: usize, used: f32) -> bool {
    let (Some(node), Some(warm)) = (tree.get(LayoutNodeId::new(index)), tree.warm(LayoutNodeId::new(index))) else {
        return false;
    };
    let Some(LayoutWidth::Px(says)) = &warm.computed_style.width else {
        return false;
    };
    if crate::solver3::getters::document_has_zoom(styled_dom) {
        // (What it says is then not what it gets.)
        return false;
    }
    let from_edge_to_edge = node.dom_node_id.is_some_and(|id| {
        matches!(
            property_of(styled_dom, id, CssPropertyType::BoxSizing),
            Some(CssProperty::BoxSizing(v)) if v.get_property() == Some(&LayoutBoxSizing::BorderBox)
        )
    });
    let edges = node.box_props.unpack();
    let around = if from_edge_to_edge {
        0.0
    } else {
        edges.padding.left + edges.padding.right + edges.border.left + edges.border.right
    };
    says.metric == SizeMetric::Px && used + SAME >= says.number.get() + around
}

/// What the styles say for `ty` on the node `id`.
fn property_of(styled_dom: &StyledDom, id: NodeId, ty: CssPropertyType) -> Option<&CssProperty> {
    let data = styled_dom.node_data.as_ref().get(id.index())?;
    let state = styled_dom.styled_nodes.as_container().get(id)?.styled_node_state;
    styled_dom.get_css_property_cache().get_property(data, &id, &state, &ty)
}

/// An item of a row gets no narrower than its content, unless it scrolls or cuts it, or says a least width itself.
fn shrinks_below_its_content(style: &ComputedLayoutStyle) -> bool {
    style.min_width.is_some() || style.overflow_x.is_scroll_container()
}

/// The box the layout tree made around a text: no width and no edges of its own.
fn fills_its_parent(tree: &LayoutTree, index: usize) -> bool {
    use crate::solver3::layout_tree::AnonymousBoxType;
    let anonymous = tree.cold(LayoutNodeId::new(index)).and_then(|cold| cold.anonymous_type);
    matches!(anonymous, Some(AnonymousBoxType::InlineWrapper))
}

/// Whether another box stands beside the item `at` in the flex box `parent`. (Of a column's items the widest counts,
/// and the ones without the text do not change.)
fn has_others_beside_it(styled_dom: &StyledDom, tree: &LayoutTree, at: usize, parent: usize) -> bool {
    let in_a_row = Flex::of(styled_dom, tree, parent).is_none_or(|flex| !flex.is_column || flex.wraps);
    in_a_row
        && tree.children(parent).iter().any(|other| {
            let in_flow = tree.warm(LayoutNodeId::new(*other)).is_none_or(|warm| {
                !matches!(warm.computed_style.position, LayoutPosition::Absolute | LayoutPosition::Fixed)
            });
            *other != at && in_flow
        })
}

/// Whether the item `at` of the flex box `parent` is as wide as the box leaves it, whatever its text is. `needed`:
/// what the text and the edges around it take at most, `with_others`: what is in it takes more than that, `used`: the width it
/// has.
fn item_is_as_wide_as_its_place(
    styled_dom: &StyledDom,
    tree: &LayoutTree,
    at: usize,
    parent: usize,
    needed: f32,
    with_others: bool,
    used: f32,
) -> bool {
    let (Some(item), Some(container)) = (Flex::of(styled_dom, tree, at), Flex::of(styled_dom, tree, parent)) else {
        return false;
    };
    let Some(style) = tree.warm(LayoutNodeId::new(at)).map(|warm| &warm.computed_style) else {
        return false;
    };
    let a_share = own_width(style) == Width::AShare;
    // The width it starts from in a row: its basis, or its width where it has none.
    let has_a_start = item.has_definite_basis || a_share;
    // Which items stand on one line follows from the widths they start from: this one's is the same whatever is in it,
    // when it may be narrower than its content. (A column that wraps places its items by their heights.)
    if container.wraps && (container.is_column || !has_a_start || !shrinks_below_its_content(style)) {
        return false;
    }
    if container.is_column {
        if a_share {
            return true;
        }
        // Stretched from edge to edge.
        let margins = tree.cold(LayoutNodeId::new(at)).map(|cold| &cold.unresolved_box_props.margin);
        let auto_margins = margins.is_none_or(|m| {
            matches!(m.left, UnresolvedMargin::Auto) || matches!(m.right, UnresolvedMargin::Auto)
        });
        let stretched = match item.align_self {
            LayoutAlignSelf::Auto => container.align_items == LayoutAlignItems::Stretch,
            LayoutAlignSelf::Stretch => true,
            _ => false,
        };
        return stretched && !auto_margins;
    }
    // A row. The least width: what is in it, unless it may be narrower.
    if !shrinks_below_its_content(style) && (with_others || needed >= used) {
        return false;
    }
    if has_a_start {
        return true;
    }
    // It starts from the width of its content. It ends as wide as the others leave it when it alone gives way: it
    // grows and they do not, and either there is room (it grew) or they do not shrink. (By less than 1 it takes only
    // that part of the room.)
    let alone = |of: fn(&Flex) -> f32| {
        tree.children(parent).iter().filter(|other| **other != at).all(|other| {
            let out_of_flow = tree.warm(LayoutNodeId::new(*other)).is_some_and(|warm| {
                matches!(warm.computed_style.position, LayoutPosition::Absolute | LayoutPosition::Fixed)
            });
            out_of_flow || Flex::of(styled_dom, tree, *other).is_some_and(|flex| of(&flex) <= 0.0)
        })
    };
    let edges = tree.get(LayoutNodeId::new(at)).map(|node| node.box_props.unpack());
    let around = edges.map_or(0.0, |e| e.padding.left + e.padding.right + e.border.left + e.border.right + ROUNDED_EDGES);
    let widest_content = tree
        .warm(LayoutNodeId::new(at))
        .and_then(|warm| warm.intrinsic_sizes)
        .map_or(f32::INFINITY, |sizes| sizes.max_content_width + around);
    let there_is_room = !with_others && widest_content.max(needed) < used;
    item.grow >= 1.0
        && alone(|flex| flex.grow)
        && (there_is_room || (item.shrink >= 1.0 && alone(|flex| flex.shrink) && shrinks_below_its_content(style)))
}

/// What a box says as an item of a flex box and as one.
struct Flex {
    is_column: bool,
    wraps: bool,
    align_items: LayoutAlignItems,
    align_self: LayoutAlignSelf,
    grow: f32,
    shrink: f32,
    has_definite_basis: bool,
}

impl Flex {
    fn of(styled_dom: &StyledDom, tree: &LayoutTree, index: usize) -> Option<Self> {
        let id: NodeId = tree.get(LayoutNodeId::new(index))?.dom_node_id?;
        let says = |ty: CssPropertyType| property_of(styled_dom, id, ty);
        let direction = match says(CssPropertyType::FlexDirection) {
            Some(CssProperty::FlexDirection(v)) => v.get_property().copied().unwrap_or_default(),
            _ => LayoutFlexDirection::default(),
        };
        let wrap = match says(CssPropertyType::FlexWrap) {
            Some(CssProperty::FlexWrap(v)) => v.get_property().copied().unwrap_or_default(),
            _ => LayoutFlexWrap::default(),
        };
        Some(Self {
            is_column: matches!(direction, LayoutFlexDirection::Column | LayoutFlexDirection::ColumnReverse),
            wraps: wrap != LayoutFlexWrap::NoWrap,
            align_items: match says(CssPropertyType::AlignItems) {
                Some(CssProperty::AlignItems(v)) => v.get_property().copied().unwrap_or_default(),
                _ => LayoutAlignItems::default(),
            },
            align_self: match says(CssPropertyType::AlignSelf) {
                Some(CssProperty::AlignSelf(v)) => v.get_property().copied().unwrap_or_default(),
                _ => LayoutAlignSelf::default(),
            },
            grow: match says(CssPropertyType::FlexGrow) {
                Some(CssProperty::FlexGrow(v)) => v.get_property().map_or(0.0, |grow| grow.inner.get()),
                _ => 0.0,
            },
            shrink: match says(CssPropertyType::FlexShrink) {
                Some(CssProperty::FlexShrink(v)) => v.get_property().map_or(1.0, |shrink| shrink.inner.get()),
                _ => 1.0,
            },
            has_definite_basis: match says(CssPropertyType::FlexBasis) {
                // (One in a unit of the window reaches the layout as `auto`: `taffy_bridge`, no viewport there.)
                Some(CssProperty::FlexBasis(v)) => matches!(
                    v.get_property(),
                    Some(LayoutFlexBasis::Exact(basis)) if !is_of_the_window(basis.metric)
                ),
                _ => false,
            },
        })
    }
}

#[cfg(test)]
#[path = "text_reach_test.rs"]
mod text_reach_test;
