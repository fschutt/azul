//! The inline shift of `position: relative` (`inline_relative_offset`) for the node a run of text came
//! from: a node the DOM does not have (the run of a text edit that outlived the DOM it was typed in names
//! one: E22, `node_data[260]` of a DOM of 260 nodes panicked the layout pass of the main thread) shifts
//! nothing, and the lookup never panics.

use azul_core::{
    dom::{Dom, NodeId},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    styled_dom::StyledDom,
};

use super::*;

/// body(0) > div(1) > [p(2) > text(3)]
fn page() -> StyledDom {
    let mut dom = Dom::create_body().with_child(Dom::create_div().with_child(
        Dom::create_p().with_child(Dom::create_text_do_not_use_without_block_level_wrapper("x")),
    ));
    let (css, _) = azul_css::parser2::new_from_str("p { display: block; }");
    StyledDom::create(&mut dom, css)
}

#[test]
fn a_node_of_the_dom_in_no_relative_box_shifts_nothing() {
    let styled_dom = page();
    let shift = inline_relative_offset(
        &styled_dom,
        NodeId::new(3),
        NodeId::new(2),
        LogicalSize::zero(),
        LogicalSize::zero(),
    );
    assert_eq!(shift, LogicalPosition::zero());
}

#[test]
fn a_node_the_dom_does_not_have_shifts_nothing_and_does_not_panic() {
    let styled_dom = page();
    let count = styled_dom.node_data.as_ref().len();
    assert_eq!(count, 4, "premise: the page has four nodes");
    for stale in [count, count + 1, 260, usize::MAX / 2] {
        let shift = inline_relative_offset(
            &styled_dom,
            NodeId::new(stale),
            NodeId::new(2),
            LogicalSize::zero(),
            LogicalSize::zero(),
        );
        assert_eq!(shift, LogicalPosition::zero(), "node {stale} of {count}");
    }
}

/// The header of the page of E157: a 30 high sticky box at the top of a 200 high scroller whose
/// containing block is the scroller, `top: 0`.
fn sticky_header(baked_at: LogicalPosition) -> StickyConstraint {
    let port = LogicalRect::new(LogicalPosition::new(8.0, 8.0), LogicalSize::new(288.0, 200.0));
    let mut constraint = StickyConstraint {
        scroller: Some(NodeId::new(1)),
        scrollport: port,
        static_rect: LogicalRect::new(LogicalPosition::new(8.0, 8.0), LogicalSize::new(288.0, 30.0)),
        margin: [0.0; 4],
        insets: [Some(0.0), None, None, None],
        containing_block: port,
        baked: LogicalPosition::zero(),
    };
    constraint.baked = constraint.shift_at(baked_at);
    constraint
}

/// A box stands where the layout pass put it while its scroller stands where the pass found it: the
/// transform of its sticky frame is the identity, whatever the offset was.
#[test]
fn a_sticky_box_has_no_transform_at_the_offset_it_was_laid_out_at() {
    for y in [0.0_f32, 5.0, 100.0, 830.0, 100_000.0] {
        let at = LogicalPosition::new(0.0, y);
        let header = sticky_header(at);
        assert_eq!(
            header.transform_at(at),
            azul_core::transform::ComputedTransform3D::new_translation(0.0, 0.0, 0.0),
            "laid out and read at {y}"
        );
    }
}

/// The scroll after the pass moves the box by the difference of the shifts: up to the foot of its
/// containing block, 170 = 200 - 30 here, and no further (an offset far past the end sticks it
/// there).
#[test]
fn a_sticky_box_follows_a_scroll_after_its_layout_pass_up_to_its_containing_block() {
    let header = sticky_header(LogicalPosition::zero());
    let at = |y: f32| header.transform_at(LogicalPosition::new(0.0, y));
    let moved = |y: f32| azul_core::transform::ComputedTransform3D::new_translation(0.0, y, 0.0);
    assert_eq!(at(0.0), moved(0.0));
    assert_eq!(at(10.0), moved(10.0));
    assert_eq!(at(830.0), moved(170.0));
    assert_eq!(at(100_000.0), moved(170.0));
    // The box a pass laid out at the end (shift 170) moves back by the scroll that undoes it.
    let laid_out_at_the_end = sticky_header(LogicalPosition::new(0.0, 830.0));
    assert_eq!(
        laid_out_at_the_end.transform_at(LogicalPosition::new(0.0, 100.0)),
        moved(-70.0)
    );
}
