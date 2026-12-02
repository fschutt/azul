//! The keyboard's cut of a container's viewport, and where a container's viewport starts on the window. No window.

use azul_core::{
    dom::{DomId, NodeId},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
};

use super::{viewport_top_on_window, visible_rect_above_the_keyboard, ScrollableAncestor};

/// Equal to the pixel's thousandth: the arithmetic is on `f32`s.
fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.001
}

fn rect(y: f32, height: f32) -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(0.0, y), LogicalSize::new(400.0, height))
}

fn container(dom: usize, scrollport_top: f32, scrollport_height: f32, offset_y: f32) -> ScrollableAncestor {
    ScrollableAncestor {
        dom_id: DomId { inner: dom },
        node_id: NodeId::new(1),
        target_lift: LogicalPosition::zero(),
        visible_rect: rect(scrollport_top + offset_y, scrollport_height),
        scrollport_top,
        scrollport_height,
        offset_y,
        scroll_x: false,
        scroll_y: true,
    }
}

/// A viewport 0..300 with the keyboard from y = 180: 120 px of it are covered, and the rect keeps its place (the scroll offset) and loses them.
///
/// Mutation: the cut taken from the top of the rect, or not taken at all.
#[test]
fn a_keyboard_cuts_the_part_of_the_viewport_it_covers() {
    let cut = visible_rect_above_the_keyboard(rect(60.0, 300.0), 0.0, 300.0, Some(180.0));
    assert!(close(cut.size.height, 180.0), "{cut:?}");
    assert!(close(cut.origin.y, 60.0), "the rect stays where the scroll offset put it: {cut:?}");
}

/// No keyboard, or one that starts at or below the viewport's bottom edge, cuts nothing.
#[test]
fn no_keyboard_and_a_keyboard_below_the_viewport_cut_nothing() {
    for keyboard_top in [None, Some(300.0), Some(500.0)] {
        let cut = visible_rect_above_the_keyboard(rect(60.0, 300.0), 0.0, 300.0, keyboard_top);
        assert_eq!(cut, rect(60.0, 300.0), "{keyboard_top:?}");
    }
}

/// A keyboard that starts above the viewport covers all of it: a pixel is left to aim at, so the reveal has something to work with.
#[test]
fn a_keyboard_above_the_viewport_leaves_a_pixel() {
    let cut = visible_rect_above_the_keyboard(rect(0.0, 300.0), 200.0, 300.0, Some(100.0));
    assert!(close(cut.size.height, 1.0), "{cut:?}");
}

/// A viewport that starts lower on the window loses only what lies below the keyboard's top edge: 200..500 with the keyboard from 400 loses 100.
#[test]
fn a_viewport_that_starts_lower_loses_only_what_lies_below_the_keyboard() {
    let cut = visible_rect_above_the_keyboard(rect(0.0, 300.0), 200.0, 300.0, Some(400.0));
    assert!(close(cut.size.height, 200.0), "{cut:?}");
}

fn no_view(_: DomId) -> Option<(DomId, NodeId, LogicalPosition)> {
    None
}

/// In the window's own dom a viewport starts where its scrollport is, less the scroll of the boxes outside it: the inner box moves up as the page does.
#[test]
fn a_box_in_the_window_starts_where_its_scrollport_is_less_the_scroll_of_the_page_under_it() {
    let ancestors: Vec<ScrollableAncestor> = vec![container(0, 100.0, 80.0, 25.0), container(0, 0.0, 600.0, 50.0)];
    assert_eq!(viewport_top_on_window(&ancestors, 0, &no_view), Some(50.0), "100 less the page's 50; its own offset does not move its own box");
    assert_eq!(viewport_top_on_window(&ancestors, 1, &no_view), Some(0.0));
}

/// A box of a nested dom is lifted through the view it is mounted in: its place in that dom, the host's place and content offset, less the scroll of
/// the window's own boxes outside the host.
#[test]
fn a_box_in_a_view_is_lifted_through_the_host_and_the_scroll_outside_it() {
    let ancestors: Vec<ScrollableAncestor> = vec![container(1, 20.0, 80.0, 30.0), container(0, 0.0, 600.0, 70.0)];
    let hop = |dom: DomId| (dom == DomId { inner: 1 }).then(|| (DomId::ROOT_ID, NodeId::new(4), LogicalPosition::new(0.0, 200.0)));
    assert_eq!(viewport_top_on_window(&ancestors, 0, &hop), Some(150.0), "20 + 200 less the page's 70");
}

/// A view inside a view is not lifted, nor is a dom no host mounts: the container is not cut.
#[test]
fn a_view_inside_a_view_and_an_unmounted_dom_are_not_lifted() {
    let ancestors: Vec<ScrollableAncestor> = vec![container(2, 20.0, 80.0, 0.0)];
    let inner = |dom: DomId| (dom == DomId { inner: 2 }).then(|| (DomId { inner: 1 }, NodeId::new(4), LogicalPosition::zero()));
    assert_eq!(viewport_top_on_window(&ancestors, 0, &inner), None);
    assert_eq!(viewport_top_on_window(&ancestors, 0, &no_view), None);
}
