//! The keyboard's cut of a container's viewport, and where a container's viewport starts on the window. No window.

use std::collections::{BTreeMap, HashMap};

use azul_core::{
    dom::{Dom, DomId, IdOrClass, NodeId},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    styled_dom::StyledDom,
    task::Instant,
};

use super::{
    apply_scroll_adjustment, find_scrollable_ancestors, scroll_rect_into_view, viewport_top_on_window, visible_rect_above_the_keyboard,
    ScrollAdjustment, ScrollIntoViewBehavior, ScrollIntoViewOptions, ScrollLogicalPosition, ScrollableAncestor,
};
use crate::{
    managers::scroll_state::ScrollManager,
    solver3::{display_list::DisplayList, layout_tree::LayoutTree, scrollbar::ScrollbarPresence},
    window::DomLayoutResult,
};

/// Equal to the pixel's thousandth: the arithmetic is on `f32`s.
fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.001
}

fn rect(y: f32, height: f32) -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(0.0, y), LogicalSize::new(400.0, height))
}

fn container(dom: usize, scrollport_top: f32, scrollport_height: f32, offset_y: f32) -> ScrollableAncestor {
    container_node(dom, 1, scrollport_top, scrollport_height, offset_y)
}

fn container_node(dom: usize, node: usize, scrollport_top: f32, scrollport_height: f32, offset_y: f32) -> ScrollableAncestor {
    ScrollableAncestor {
        dom_id: DomId { inner: dom },
        node_id: NodeId::new(node),
        target_lift: LogicalPosition::zero(),
        visible_rect: rect(scrollport_top + offset_y, scrollport_height),
        scrollport_top,
        scrollport_height,
        offset: LogicalPosition::new(0.0, offset_y),
        offset_in_lift: false,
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
    let ancestors = [container(0, 100.0, 80.0, 25.0), container(0, 0.0, 600.0, 50.0)];
    assert_eq!(viewport_top_on_window(&ancestors, 0, &no_view), Some(50.0), "100 less the page's 50; its own offset does not move its own box");
    assert_eq!(viewport_top_on_window(&ancestors, 1, &no_view), Some(0.0));
}

/// A box of a nested dom is lifted through the view it is mounted in: its place in that dom, the host's place and content offset, less the scroll of
/// the window's own boxes outside the host.
#[test]
fn a_box_in_a_view_is_lifted_through_the_host_and_the_scroll_outside_it() {
    let ancestors = [container(1, 20.0, 80.0, 30.0), container(0, 0.0, 600.0, 70.0)];
    let hop = |dom: DomId| (dom == DomId { inner: 1 }).then_some((DomId::ROOT_ID, NodeId::new(4), LogicalPosition::new(0.0, 200.0)));
    assert_eq!(viewport_top_on_window(&ancestors, 0, &hop), Some(150.0), "20 + 200 less the page's 70");
}

/// The host of a view scrolls its content (a document in a view): that scroll is in the hop's offset already (the content's place less the
/// host's scroll), so the host, which is a scroll container of the window too, is not subtracted a second time; the page outside it is.
///
/// Mutation: every container of the window's dom outside the view subtracted, the host included: 70 instead of 110.
#[test]
fn the_scroll_of_the_host_is_counted_once() {
    let host = 4;
    let mut the_host = container_node(0, host, 200.0, 300.0, 40.0);
    the_host.offset_in_lift = true;
    let ancestors = [container_node(1, 1, 20.0, 80.0, 0.0), the_host, container_node(0, 7, 0.0, 600.0, 70.0)];
    // the host stands at 200 and shows its content 40 up: the hop's offset is 200 - 40
    let hop = move |dom: DomId| (dom == DomId { inner: 1 }).then_some((DomId::ROOT_ID, NodeId::new(host), LogicalPosition::new(0.0, 160.0)));
    assert_eq!(viewport_top_on_window(&ancestors, 0, &hop), Some(110.0), "20 + 160 less the page's 70, not the host's 40 again");
}

/// A view inside a view is not lifted, nor is a dom no host mounts: the container is not cut.
#[test]
fn a_view_inside_a_view_and_an_unmounted_dom_are_not_lifted() {
    let ancestors = [container(2, 20.0, 80.0, 0.0)];
    let inner = |dom: DomId| (dom == DomId { inner: 2 }).then_some((DomId { inner: 1 }, NodeId::new(4), LogicalPosition::zero()));
    assert_eq!(viewport_top_on_window(&ancestors, 0, &inner), None);
    assert_eq!(viewport_top_on_window(&ancestors, 0, &no_view), None);
}

// ---------------------------------------------------------------------------------------------------------------------------------
// The whole walk: the keyboard's cut together with the scroll the containers already have (the fix of QA's iPhone SE finding, 2 Dec 2026:
// the target as the next container out sees it is shifted by the inner container's CURRENT offset as well as by the delta applied now).
// ---------------------------------------------------------------------------------------------------------------------------------

/// Flat node indices of the chain `body(0) > .outer(1) > .inner(2) > .target(3)`.
const OUTER: usize = 1;
const INNER: usize = 2;
const TARGET: usize = 3;
const SCROLL_CSS: &str = ".outer { overflow-x: scroll; overflow-y: scroll; } .inner { overflow-x: scroll; overflow-y: scroll; }";

fn div_with_class(class: &str) -> Dom {
    Dom::create_div().with_ids_and_classes(vec![IdOrClass::Class(class.into())].into())
}

/// A window of one dom: `body > .outer > .inner > .target`, both containers scrollable by their style, no geometry (the tests register the
/// containers with the scroll manager and name the target's rectangle themselves).
fn chain_window() -> BTreeMap<DomId, DomLayoutResult> {
    BTreeMap::from([(DomId::ROOT_ID, chain_result())])
}

/// The window's dom and a second one standing in for the content of a `VirtualView` hosted by `.inner` of the first.
fn window_with_a_view() -> BTreeMap<DomId, DomLayoutResult> {
    BTreeMap::from([(DomId::ROOT_ID, chain_result()), (DomId { inner: 1 }, chain_result())])
}

fn chain_result() -> DomLayoutResult {
    let mut dom = Dom::create_body().with_child(div_with_class("outer").with_child(div_with_class("inner").with_child(div_with_class("target"))));
    let (css, _warnings) = azul_css::parser2::new_from_str(SCROLL_CSS);
    let styled_dom = StyledDom::create(&mut dom, css);
    let layout_tree = LayoutTree::mirroring_dom(&styled_dom);
    DomLayoutResult {
        styled_dom,
        layout_tree: layout_tree.into(),
        calculated_positions: Vec::new(),
        viewport: LogicalRect::zero(),
        display_list: std::sync::Arc::new(DisplayList::default()),
        scroll_ids: HashMap::new(),
        scroll_id_to_node_id: HashMap::new(),
    }
}

fn now() -> Instant {
    Instant::now()
}

fn no_hop(_: DomId) -> Option<(DomId, NodeId, LogicalPosition)> {
    None
}

fn register(sm: &mut ScrollManager, node: usize, container: LogicalRect, content: LogicalSize) {
    sm.register_or_update_scroll_node(DomId::ROOT_ID, NodeId::new(node), container, content, now(), ScrollbarPresence::None, ScrollbarPresence::None);
}

fn scroll_by(sm: &mut ScrollManager, node: usize, x: f32, y: f32) {
    apply_scroll_adjustment(sm, DomId::ROOT_ID, NodeId::new(node), LogicalPosition::new(x, y), ScrollIntoViewBehavior::Instant, now());
}

fn offset_of(sm: &ScrollManager, node: usize) -> LogicalPosition {
    sm.get_current_offset(DomId::ROOT_ID, NodeId::new(node)).unwrap_or_default()
}

fn reveal(sm: &mut ScrollManager, target: LogicalRect, block: ScrollLogicalPosition, inline_axis: ScrollLogicalPosition) -> Vec<ScrollAdjustment> {
    let options = ScrollIntoViewOptions { block, inline_axis, behavior: ScrollIntoViewBehavior::Instant };
    scroll_rect_into_view(target, DomId::ROOT_ID, NodeId::new(TARGET), &chain_window(), sm, options, now(), &no_hop)
}

fn field() -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(10.0, 520.0), LogicalSize::new(100.0, 40.0))
}

/// A page 600 px high that scrolls (content 1400, scrolled 100), a card in it 200 px high at y = 300 of the page's layout (content 800,
/// scrolled 150 inside itself), and a field in the card's content at y = 520..560: the card shows it (its window is 450..650 of its
/// content), the page shows the card, and on the window it is drawn at 520 - 150 - 100 = 270..310.
fn page_with_a_scrolled_card() -> ScrollManager {
    let mut sm = ScrollManager::new();
    register(&mut sm, OUTER, area(0.0, 0.0, 375.0, 600.0), extent(375.0, 1400.0));
    register(&mut sm, INNER, area(0.0, 300.0, 375.0, 200.0), extent(375.0, 800.0));
    scroll_by(&mut sm, OUTER, 0.0, 100.0);
    scroll_by(&mut sm, INNER, 0.0, 150.0);
    assert!(close(offset_of(&sm, OUTER).y, 100.0) && close(offset_of(&sm, INNER).y, 150.0), "harness: both containers are scrolled");
    sm
}

fn area(x: f32, y: f32, width: f32, height: f32) -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(width, height))
}

fn extent(width: f32, height: f32) -> LogicalSize {
    LogicalSize::new(width, height)
}

/// No keyboard: the card shows the field and the page shows the card, nothing moves. (The control of the next test, and of the one after it.)
#[test]
fn a_field_a_scrolled_card_shows_needs_no_scroll_without_a_keyboard() {
    let mut sm = page_with_a_scrolled_card();
    let adjustments = reveal(&mut sm, field(), ScrollLogicalPosition::Nearest, ScrollLogicalPosition::Nearest);
    assert!(adjustments.is_empty(), "{adjustments:?}");
}

/// A keyboard from y = 400 covers nothing of the field (drawn at 270..310) and nothing of the card's viewport (200..400): the page must
/// not move either. Before the inner container's current offset was counted, the page saw the field at its unscrolled 520..560 against
/// its own visible 100..500 and scrolled 60 px for a field the card already showed.
#[test]
fn a_keyboard_below_the_field_of_a_scrolled_card_scrolls_nothing() {
    let mut sm = page_with_a_scrolled_card();
    sm.set_covered_below(Some(400.0));
    let adjustments = reveal(&mut sm, field(), ScrollLogicalPosition::Nearest, ScrollLogicalPosition::Nearest);
    assert!(adjustments.is_empty(), "{adjustments:?}");
    assert!(close(offset_of(&sm, OUTER).y, 100.0), "the page stays: {:?}", offset_of(&sm, OUTER));
}

/// A keyboard from y = 280 covers the lower 120 px of the card's viewport (200..400) and the field's lower part (drawn 270..310): the card
/// scrolls 30 px further, so that the field ends at 280, and the page, which then shows the field inside its own part above the keyboard
/// (100..380 of its layout), stays where it is.
#[test]
fn a_keyboard_over_a_scrolled_card_scrolls_the_card_by_what_it_covers_and_the_page_stays() {
    let mut sm = page_with_a_scrolled_card();
    sm.set_covered_below(Some(280.0));
    let adjustments = reveal(&mut sm, field(), ScrollLogicalPosition::Nearest, ScrollLogicalPosition::Nearest);
    assert_eq!(adjustments.len(), 1, "{adjustments:?}");
    assert_eq!(adjustments[0].scroll_container_node_id, NodeId::new(INNER), "the card");
    assert!(close(adjustments[0].delta.y, 30.0), "{:?}", adjustments[0]);
    assert!(close(offset_of(&sm, OUTER).y, 100.0), "the page stays: {:?}", offset_of(&sm, OUTER));
    let drawn_bottom = 520.0 + 40.0 - offset_of(&sm, INNER).y - offset_of(&sm, OUTER).y;
    assert!(close(drawn_bottom, 280.0), "the field ends on the keyboard's top edge, got {drawn_bottom}");
}

/// The iPhone SE of QA's finding with a keyboard up: a strip of twelve pills in a 291 pt row, scrolled so that the pill at 927..979 is on show,
/// inside a page 375 wide that scrolls sideways. The keyboard (from y = 400) covers neither the strip (y 0..48) nor the pill: nothing moves,
/// and the page does not go to its end.
#[test]
fn a_pill_the_scrolled_strip_shows_leaves_the_page_alone_with_a_keyboard_up() {
    let mut sm = ScrollManager::new();
    register(&mut sm, INNER, area(42.0, 0.0, 291.0, 48.0), extent(1149.0, 48.0));
    register(&mut sm, OUTER, area(0.0, 0.0, 375.0, 600.0), extent(590.0, 600.0));
    scroll_by(&mut sm, INNER, 650.0, 0.0);
    sm.set_covered_below(Some(400.0));
    let pill = area(927.0, 10.0, 52.0, 30.0);
    let adjustments = reveal(&mut sm, pill, ScrollLogicalPosition::Nearest, ScrollLogicalPosition::Nearest);
    assert!(adjustments.is_empty(), "{adjustments:?}");
    assert!(close(offset_of(&sm, OUTER).x, 0.0), "the page stays: {:?}", offset_of(&sm, OUTER));
}

/// The same strip not yet scrolled, with the keyboard up: the strip moves to show the pill (765.5, centred), and only the strip.
#[test]
fn a_pill_far_along_an_unscrolled_strip_scrolls_only_the_strip_with_a_keyboard_up() {
    let mut sm = ScrollManager::new();
    register(&mut sm, INNER, area(42.0, 0.0, 291.0, 48.0), extent(1149.0, 48.0));
    register(&mut sm, OUTER, area(0.0, 0.0, 375.0, 600.0), extent(590.0, 600.0));
    sm.set_covered_below(Some(400.0));
    let pill = area(927.0, 10.0, 52.0, 30.0);
    let adjustments = reveal(&mut sm, pill, ScrollLogicalPosition::Center, ScrollLogicalPosition::Center);
    assert_eq!(adjustments.len(), 1, "{adjustments:?}");
    assert_eq!(adjustments[0].scroll_container_node_id, NodeId::new(INNER));
    assert!(close(adjustments[0].delta.x, 765.5), "{:?}", adjustments[0]);
}

/// A reveal from inside a view (a document, a code editor): the host of the view scrolls its content by 40, and the lift of the walk, the place the
/// view's content is drawn at in the host (the host's place 300 plus the content's offset 80 - 40), has that scroll in it already. The page outside
/// the host shows exactly the 40 px where the target is drawn (440..480 of the layout): it needs nothing. Counting the host's scroll a second time
/// put the target at 400..440 for the page and scrolled the page by 40 for a target it showed.
#[test]
fn the_scroll_of_a_views_host_takes_the_target_out_of_place_once_for_the_containers_outside_it() {
    let mut sm = ScrollManager::new();
    register(&mut sm, OUTER, area(0.0, 440.0, 375.0, 40.0), extent(375.0, 1400.0));
    register(&mut sm, INNER, area(0.0, 300.0, 375.0, 200.0), extent(375.0, 5000.0));
    scroll_by(&mut sm, INNER, 0.0, 40.0);
    assert!(close(offset_of(&sm, INNER).y, 40.0), "harness: the host is scrolled");
    let hop = |dom: DomId| (dom == DomId { inner: 1 }).then_some((DomId::ROOT_ID, NodeId::new(INNER), LogicalPosition::new(0.0, 340.0)));
    let options = ScrollIntoViewOptions {
        block: ScrollLogicalPosition::Nearest,
        inline_axis: ScrollLogicalPosition::Nearest,
        behavior: ScrollIntoViewBehavior::Instant,
    };
    let adjustments = scroll_rect_into_view(
        area(10.0, 100.0, 100.0, 40.0),
        DomId { inner: 1 },
        NodeId::new(TARGET),
        &window_with_a_view(),
        &mut sm,
        options,
        now(),
        &hop,
    );
    assert!(adjustments.is_empty(), "{adjustments:?}");
}

/// QA's iOS run at the largest system text size (AX5): the PAGE itself, the viewport, is wider than the window by 100 px and scrolls sideways, and
/// a strip of pills in it is scrolled so that a pill that stands at 960..1020 of its content is on show (drawn at 260..320 of a 390 px window). A click
/// reveals that pill first: the strip needs nothing and neither does the page. The page was scrolled to its end, the 100 px, for a pill the strip showed.
#[test]
fn a_pill_the_scrolled_strip_shows_leaves_a_page_that_scrolls_sideways_alone() {
    let mut sm = ScrollManager::new();
    // node 0 is the body: the root, whose scroller is the viewport
    register(&mut sm, 0, area(0.0, 0.0, 390.0, 844.0), extent(490.0, 844.0));
    register(&mut sm, INNER, area(24.0, 0.0, 300.0, 56.0), extent(1400.0, 56.0));
    scroll_by(&mut sm, INNER, 700.0, 0.0);
    assert!(close(offset_of(&sm, INNER).x, 700.0), "harness: the strip is scrolled");
    let ancestors = find_scrollable_ancestors(DomId::ROOT_ID, NodeId::new(TARGET), &chain_window(), &sm, &no_hop);
    assert!(
        ancestors.iter().any(|a| a.node_id == NodeId::new(0)),
        "harness: the viewport is one of the scroll containers the reveal walks through, else this test proves nothing"
    );
    let adjustments = reveal(&mut sm, area(960.0, 8.0, 60.0, 40.0), ScrollLogicalPosition::Nearest, ScrollLogicalPosition::Nearest);
    assert!(adjustments.is_empty(), "{adjustments:?}");
    assert!(close(offset_of(&sm, 0).x, 0.0), "the page stays: {:?}", offset_of(&sm, 0));
}
