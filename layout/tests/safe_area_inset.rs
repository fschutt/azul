//! 10c-v: the ROOT layout is inset by the platform's safe area by default
//! (the browser's `viewport-fit=auto`), and `extend_into_safe_area` opts a
//! window out of it (`viewport-fit=cover`).

use azul_core::{
    dom::{Dom, DomId, NodeId},
    geom::{LogicalRect, LogicalSize},
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_css::{
    props::basic::pixel::{OptionPixelValue, PixelValue},
    system::SafeAreaInsets,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

fn layout_with(insets: SafeAreaInsets, extend: bool) -> LayoutWindow {
    let (css, _) =
        azul_css::parser2::new_from_str("body { margin: 0; width: 100%; height: 100%; }");
    let mut dom = Dom::create_body().with_child(Dom::create_div());
    let styled_dom = StyledDom::create(&mut dom, css);
    let mut layout_window = LayoutWindow::new(FcFontCache::build()).unwrap();
    layout_window.safe_area_insets = insets;
    let mut window_state = FullWindowState::default();
    window_state.size.dimensions = LogicalSize::new(1280.0, 800.0);
    window_state.flags.extend_into_safe_area = extend;
    let renderer_resources = RendererResources::default();
    let system_callbacks = ExternalSystemCallbacks::rust_internal();
    let mut debug_messages = Some(Vec::new());
    layout_window
        .layout_and_generate_display_list(
            styled_dom,
            &window_state,
            &renderer_resources,
            &system_callbacks,
            &mut debug_messages,
        )
        .unwrap();
    layout_window
}

/// The laid-out rect of the ROOT node, in window coordinates. The body's
/// UA margin is zeroed by the test stylesheet so the rect IS the viewport.
fn root_rect(w: &LayoutWindow) -> LogicalRect {
    let lr = w.layout_results.get(&DomId::ROOT_ID).expect("root layout");
    let idx = *lr
        .layout_tree
        .dom_to_layout
        .get(&NodeId::new(0))
        .and_then(|v| v.first())
        .expect("root has a layout node");
    let hot = lr.layout_tree.get(idx).expect("layout node");
    LogicalRect {
        origin: lr.calculated_positions[idx.index()],
        size: hot.used_size.expect("root sized"),
    }
}

fn phone_insets() -> SafeAreaInsets {
    SafeAreaInsets {
        top: OptionPixelValue::Some(PixelValue::px(44.0)),
        bottom: OptionPixelValue::Some(PixelValue::px(34.0)),
        ..SafeAreaInsets::default()
    }
}

#[test]
fn the_root_is_inset_by_the_safe_area_by_default() {
    let w = layout_with(phone_insets(), false);
    let r = root_rect(&w);
    assert_eq!(r.origin.y, 44.0, "pushed below the status bar / notch");
    assert_eq!(r.origin.x, 0.0);
    assert_eq!(
        r.size.height,
        800.0 - 44.0 - 34.0,
        "and shortened above the home indicator"
    );
    assert_eq!(r.size.width, 1280.0);
}

#[test]
fn extend_into_safe_area_fills_the_whole_surface() {
    let w = layout_with(phone_insets(), true);
    let r = root_rect(&w);
    assert_eq!(r.origin.y, 0.0);
    assert_eq!(r.size.height, 800.0);
}

#[test]
fn no_insets_is_the_desktop_no_op() {
    let w = layout_with(SafeAreaInsets::default(), false);
    let r = root_rect(&w);
    assert_eq!(r.origin.y, 0.0);
    assert_eq!(r.size.height, 800.0);
}

/// The pure arithmetic: a window smaller than its insets collapses to zero
/// rather than going negative.
#[test]
fn inset_arithmetic_clamps_at_zero() {
    let full = LogicalRect {
        origin: azul_core::geom::LogicalPosition::zero(),
        size: LogicalSize::new(50.0, 60.0),
    };
    let r = LayoutWindow::inset_by_safe_area(&full, &phone_insets());
    assert_eq!(r.origin.y, 44.0);
    assert_eq!(r.size.height, 0.0, "60 - 44 - 34 < 0 clamps to zero");
    assert_eq!(r.size.width, 50.0);
}

/// The page background still covers the WHOLE surface.
///
/// CSS 2.2 §14.2: the root's background is the CANVAS's, and the canvas
/// lies under everything the window shows - the safe area insets where the
/// root is LAID OUT, not what is painted around it (a browser with
/// `viewport-fit=auto` still paints the page colour under the notch and the
/// home indicator). The canvas rect was the inset viewport's SIZE at the
/// window's ORIGIN: shifted up by the top inset and short by both. Seen on
/// macOS, where a `NoTitle` window reports its 28pt titlebar as an inset: the
/// bottom 28pt showed the bare window through the body's margins.
#[test]
fn the_canvas_background_covers_the_whole_surface() {
    use azul_layout::solver3::display_list::DisplayListItem;

    let (css, _) = azul_css::parser2::new_from_str(
        "body { margin: 8px; height: 100px; background-color: #ff0000; }",
    );
    let mut dom = Dom::create_body();
    let styled_dom = StyledDom::create(&mut dom, css);
    let mut layout_window = LayoutWindow::new(FcFontCache::build()).unwrap();
    layout_window.safe_area_insets = phone_insets();
    let mut window_state = FullWindowState::default();
    window_state.size.dimensions = LogicalSize::new(1280.0, 800.0);
    let mut debug_messages = Some(Vec::new());
    layout_window
        .layout_and_generate_display_list(
            styled_dom,
            &window_state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut debug_messages,
        )
        .unwrap();

    let lr = layout_window
        .layout_results
        .get(&DomId::ROOT_ID)
        .expect("root layout");
    let canvas = lr
        .display_list
        .items
        .iter()
        .find_map(|item| match item {
            DisplayListItem::Rect { bounds, color, .. }
                if color.r == 255 && color.g == 0 && color.b == 0 =>
            {
                Some(bounds.0)
            }
            _ => None,
        })
        .expect("the body's background is painted");
    assert_eq!(
        (
            canvas.origin.x,
            canvas.origin.y,
            canvas.size.width,
            canvas.size.height
        ),
        (0.0, 0.0, 1280.0, 800.0),
        "the canvas background covers the whole 1280x800 surface, insets included"
    );
}

// ---------------------------------------------------------------------------------------------
// Phone sizes (the 2026-11-26 emulator pictures: AzMaps, AzPaint and AzWriter drew under the
// status and navigation bars): no node of a phone-shaped screen overlaps an inset area unless the
// window asked to draw under the bars.
// ---------------------------------------------------------------------------------------------

/// A phone-shaped screen: a top bar of icon buttons, a page, a bottom row of tabs.
fn a_phone_screen() -> Dom {
    Dom::create_body()
        .with_child(
            Dom::create_div()
                .with_class("bar".into())
                .with_child(Dom::create_div().with_class("btn".into()))
                .with_child(Dom::create_div().with_class("title".into()))
                .with_child(Dom::create_div().with_class("btn".into())),
        )
        .with_child(
            Dom::create_div()
                .with_class("page".into())
                .with_child(Dom::create_div().with_class("card".into())),
        )
        .with_child(
            Dom::create_div()
                .with_class("tabs".into())
                .with_child(Dom::create_div().with_class("tab".into()))
                .with_child(Dom::create_div().with_class("tab".into()))
                .with_child(Dom::create_div().with_class("tab".into())),
        )
}

const PHONE_CSS: &str = "body { margin: 0; width: 100%; height: 100%; display: flex; \
    flex-direction: column; } \
    .bar { height: 56px; display: flex; flex-direction: row; align-items: center; } \
    .btn { width: 48px; height: 48px; } .title { flex-grow: 1; height: 24px; } \
    .page { flex-grow: 1; } .card { height: 100px; } \
    .tabs { height: 64px; display: flex; flex-direction: row; } .tab { flex-grow: 1; height: 64px; }";

fn phone_state(width: f32, height: f32, extend: bool) -> FullWindowState {
    let mut window_state = FullWindowState::default();
    window_state.size.dimensions = LogicalSize::new(width, height);
    window_state.flags.extend_into_safe_area = extend;
    window_state
}

fn lay_out_phone(
    width: f32,
    height: f32,
    insets: SafeAreaInsets,
    extend: bool,
) -> (LayoutWindow, FullWindowState) {
    let (css, _) = azul_css::parser2::new_from_str(PHONE_CSS);
    let mut dom = a_phone_screen();
    let styled_dom = StyledDom::create(&mut dom, css);
    let mut layout_window = LayoutWindow::new(FcFontCache::build()).unwrap();
    layout_window.safe_area_insets = insets;
    let window_state = phone_state(width, height, extend);
    let mut debug_messages = Some(Vec::new());
    layout_window
        .layout_and_generate_display_list(
            styled_dom,
            &window_state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut debug_messages,
        )
        .unwrap();
    (layout_window, window_state)
}

/// Every laid-out node of the root document, in window coordinates.
fn every_rect(w: &LayoutWindow) -> Vec<(usize, LogicalRect)> {
    let lr = w.layout_results.get(&DomId::ROOT_ID).expect("root layout");
    let mut out = Vec::new();
    for (dom_node, indices) in lr.layout_tree.dom_to_layout.iter() {
        for idx in indices {
            let hot = lr.layout_tree.get(*idx).expect("layout node");
            if let Some(size) = hot.used_size {
                out.push((
                    dom_node.index(),
                    LogicalRect { origin: lr.calculated_positions[idx.index()], size },
                ));
            }
        }
    }
    out
}

fn side_insets(top: f32, bottom: f32, left: f32, right: f32) -> SafeAreaInsets {
    let px = |v: f32| {
        if v > 0.0 {
            OptionPixelValue::Some(PixelValue::px(v))
        } else {
            OptionPixelValue::None
        }
    };
    SafeAreaInsets {
        top: px(top),
        bottom: px(bottom),
        left: px(left),
        right: px(right),
        ..SafeAreaInsets::default()
    }
}

#[test]
fn no_node_of_a_phone_screen_overlaps_a_bar_unless_the_window_drew_under_them() {
    // (width, height, top, bottom, left, right), logical px
    let phones = [
        (393.0_f32, 852.0_f32, 59.0_f32, 34.0_f32, 0.0_f32, 0.0_f32), // iPhone 15 Pro, portrait
        (852.0, 393.0, 0.0, 21.0, 59.0, 59.0),                         // the same, landscape
        (360.0, 800.0, 24.0, 48.0, 0.0, 0.0),                          // Android, 3-button navigation
        (411.0, 914.0, 48.8, 48.0, 0.0, 0.0),                          // the emulator of the runs
    ];
    for (width, height, top, bottom, left, right) in phones {
        let (w, _) = lay_out_phone(width, height, side_insets(top, bottom, left, right), false);
        let rects = every_rect(&w);
        assert!(rects.len() >= 11, "the screen has its nodes: {}", rects.len());
        for (node, r) in rects {
            let eps = 0.01;
            assert!(
                r.origin.y >= top - eps
                    && r.origin.y + r.size.height <= height - bottom + eps
                    && r.origin.x >= left - eps
                    && r.origin.x + r.size.width <= width - right + eps,
                "{width}x{height} (insets {top}/{bottom}/{left}/{right}): node {node} at \
                 ({}, {}) {} x {} lies in a bar",
                r.origin.x,
                r.origin.y,
                r.size.width,
                r.size.height,
            );
        }
    }
}

#[test]
fn a_window_that_draws_under_the_bars_has_a_root_that_is_the_whole_screen() {
    for (width, height, top, bottom) in [(393.0, 852.0, 59.0, 34.0), (360.0, 800.0, 24.0, 48.0)] {
        let (w, _) = lay_out_phone(width, height, side_insets(top, bottom, 0.0, 0.0), true);
        let (_, root) = every_rect(&w)
            .into_iter()
            .min_by_key(|(node, _)| *node)
            .expect("a root");
        assert_eq!(
            (root.origin.x, root.origin.y, root.size.width, root.size.height),
            (0.0, 0.0, width, height),
            "full-bleed: the app places its own content with get_safe_area_insets()"
        );
    }
}

#[test]
fn the_window_knows_when_its_insets_are_not_the_ones_its_root_was_placed_for() {
    let (mut w, state) = lay_out_phone(393.0, 852.0, SafeAreaInsets::default(), false);
    assert!(!w.safe_area_moved_since_layout(&state), "laid out under the insets it has");

    w.safe_area_insets = side_insets(59.0, 34.0, 0.0, 0.0);
    assert!(
        w.safe_area_moved_since_layout(&state),
        "the bars arrived after the first frame: the retained layout stands on other insets"
    );
    // a window that draws under the bars stands on none, whatever arrives
    assert!(!w.safe_area_moved_since_layout(&phone_state(393.0, 852.0, true)));
    // a keyboard is not part of the root's insets
    w.safe_area_insets = SafeAreaInsets {
        keyboard: OptionPixelValue::Some(PixelValue::px(291.0)),
        ..SafeAreaInsets::default()
    };
    assert!(
        !w.safe_area_moved_since_layout(&state),
        "the root stood on no insets and the keyboard is none of them: nothing moved"
    );
}

// ---------------------------------------------------------------------------------------------
// The same window laid out AGAIN under insets that moved (the 2026-11-26 emulator pictures and the
// dll's headless tests `headless_safe_area_moved.rs`): the tree is the one it was, so its root keeps
// its place in the layout cache - and the root has to follow the viewport it is placed in.
// ---------------------------------------------------------------------------------------------

/// A second layout pass of the same screen in `w`, under other insets and another window size.
fn lay_out_again(w: &mut LayoutWindow, width: f32, height: f32, insets: SafeAreaInsets) {
    let (css, _) = azul_css::parser2::new_from_str(PHONE_CSS);
    let mut dom = a_phone_screen();
    let styled_dom = StyledDom::create(&mut dom, css);
    w.safe_area_insets = insets;
    let window_state = phone_state(width, height, false);
    let mut debug_messages = Some(Vec::new());
    w.layout_and_generate_display_list(
        styled_dom,
        &window_state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut debug_messages,
    )
    .unwrap();
}

/// The root (the node with the smallest index) as `(x, y, width, height)`.
fn the_root(w: &LayoutWindow) -> (f32, f32, f32, f32) {
    let (_, root) = every_rect(w).into_iter().min_by_key(|(node, _)| *node).expect("a root");
    (root.origin.x, root.origin.y, root.size.width, root.size.height)
}

/// No node of the screen lies in a bar: inside `[left, width - right] x [top, height - bottom]`.
fn nothing_lies_in_a_bar(
    w: &LayoutWindow,
    what: &str,
    (width, height): (f32, f32),
    (top, bottom, left, right): (f32, f32, f32, f32),
) {
    let rects = every_rect(w);
    assert!(rects.len() >= 11, "{what}: the screen has its nodes: {}", rects.len());
    for (node, r) in rects {
        let eps = 0.01;
        assert!(
            r.origin.y >= top - eps
                && r.origin.y + r.size.height <= height - bottom + eps
                && r.origin.x >= left - eps
                && r.origin.x + r.size.width <= width - right + eps,
            "{what}: node {node} at ({}, {}) {} x {} lies in a bar",
            r.origin.x,
            r.origin.y,
            r.size.width,
            r.size.height,
        );
    }
}

#[test]
fn the_bars_that_arrive_after_the_first_pass_move_the_root_with_everything_in_it() {
    let (mut w, _) = lay_out_phone(393.0, 852.0, SafeAreaInsets::default(), false);
    assert_eq!(the_root(&w), (0.0, 0.0, 393.0, 852.0), "no bars known yet: the root is the window");

    lay_out_again(&mut w, 393.0, 852.0, side_insets(59.0, 34.0, 0.0, 0.0));

    assert_eq!(
        the_root(&w),
        (0.0, 59.0, 393.0, 759.0),
        "the root stands below the island and above the home indicator, not where it stood"
    );
    nothing_lies_in_a_bar(&w, "393x852 after the bars", (393.0, 852.0), (59.0, 34.0, 0.0, 0.0));
}

#[test]
fn a_rotation_moves_the_root_to_the_other_corner() {
    let (mut w, _) = lay_out_phone(393.0, 852.0, side_insets(59.0, 34.0, 0.0, 0.0), false);
    assert_eq!(the_root(&w), (0.0, 59.0, 393.0, 759.0));

    // the window turns and the system tells the bars of the new orientation: the island is at the
    // side now, the bars above and below go
    lay_out_again(&mut w, 852.0, 393.0, side_insets(0.0, 21.0, 59.0, 59.0));

    assert_eq!(the_root(&w), (59.0, 0.0, 734.0, 372.0), "the root starts after the left bar now");
    nothing_lies_in_a_bar(&w, "852x393 after the turn", (852.0, 393.0), (0.0, 21.0, 59.0, 59.0));
}

#[test]
fn a_phone_turned_over_from_one_landscape_to_the_other_moves_a_root_that_kept_its_size() {
    // The bar that was at the left is at the right: the window has the size it had, and so has what
    // is left of it - only where it starts has moved.
    let (mut w, _) = lay_out_phone(852.0, 393.0, side_insets(0.0, 21.0, 59.0, 0.0), false);
    assert_eq!(the_root(&w), (59.0, 0.0, 793.0, 372.0));

    lay_out_again(&mut w, 852.0, 393.0, side_insets(0.0, 21.0, 0.0, 59.0));

    assert_eq!(
        the_root(&w),
        (0.0, 0.0, 793.0, 372.0),
        "same size, another origin: nothing is dirty and the tree must still be placed anew"
    );
    nothing_lies_in_a_bar(&w, "852x393 turned over", (852.0, 393.0), (0.0, 21.0, 0.0, 59.0));
}

// ---------------------------------------------------------------------------------------------
// A page that SCROLLS inside the root (the AzWidgets page on the Pixel 6 emulator, QA's baseline of
// 2026-12-02: 411.43 x 914.29 dp, status bar 48.76, navigation bar 48). The root is inset by the
// bars, the scroll container fills the root, so its viewport ends where the navigation bar begins:
// the last content scrolls up to that edge and nothing needs a bottom padding of the bar's height. A
// window that draws under the bars (`extend_into_safe_area`) has the whole surface for its page and
// pads it itself.
// ---------------------------------------------------------------------------------------------

/// Cards in the scrolling page: `body(0) > page(1) > card(2) .. card(1 + CARDS)`.
const CARDS: usize = 6;
/// The bottom margin of every card.
const CARD_MARGIN: f32 = 20.0;

/// The page laid out in a `width` x `height` window under `insets`.
fn lay_out_scrolling_page(width: f32, height: f32, insets: SafeAreaInsets, extend: bool) -> LayoutWindow {
    let (css, _) = azul_css::parser2::new_from_str(
        "body { margin: 0; width: 100%; height: 100%; } \
         .page { height: 100%; overflow-y: auto; } \
         .card { height: 300px; margin-bottom: 20px; }",
    );
    let mut page = Dom::create_div().with_class("page".into());
    for _ in 0..CARDS {
        page = page.with_child(Dom::create_div().with_class("card".into()));
    }
    let mut dom = Dom::create_body().with_child(page);
    let styled_dom = StyledDom::create(&mut dom, css);
    let mut layout_window = LayoutWindow::new(FcFontCache::build()).unwrap();
    layout_window.safe_area_insets = insets;
    let window_state = phone_state(width, height, extend);
    let mut debug_messages = Some(Vec::new());
    layout_window
        .layout_and_generate_display_list(
            styled_dom,
            &window_state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut debug_messages,
        )
        .unwrap();
    layout_window
}

/// `(the page's viewport, the bottom edge of the last card with the page scrolled to its end)`, window coordinates.
fn viewport_and_last_card_at_the_end(w: &LayoutWindow) -> (LogicalRect, f32) {
    let rects = every_rect(w);
    let rect_of = |node: usize| rects.iter().find(|(n, _)| *n == node).map(|(_, r)| *r).expect("the node is laid out");
    let page = rect_of(1);
    let last = rect_of(1 + CARDS);
    let max_scroll = w
        .scroll_manager
        .get_scroll_state(DomId::ROOT_ID, NodeId::new(1))
        .expect("the page overflows, so it is a registered scroll container")
        .max_scroll_offsets()
        .1;
    assert!(max_scroll > 0.0, "the page scrolls: {max_scroll}");
    (page, last.origin.y + last.size.height - max_scroll)
}

#[test]
fn a_page_scrolled_to_its_end_stops_above_the_navigation_bar() {
    let (width, height, top, bottom) = (411.43_f32, 914.29_f32, 48.76_f32, 48.0_f32);
    let w = lay_out_scrolling_page(width, height, side_insets(top, bottom, 0.0, 0.0), false);
    let (viewport, last_bottom) = viewport_and_last_card_at_the_end(&w);
    let eps = 0.05;
    assert!(viewport.origin.y >= top - eps, "the page starts below the status bar: {}", viewport.origin.y);
    assert!(
        viewport.origin.y + viewport.size.height <= height - bottom + eps,
        "the page's viewport ends where the navigation bar begins ({}): {}",
        height - bottom,
        viewport.origin.y + viewport.size.height
    );
    assert!(
        last_bottom <= height - bottom + eps,
        "scrolled to its end the last card's bottom edge is above the bar: {last_bottom} against {}",
        height - bottom
    );
    // and it is the END: the card's bottom margin is all that is left below it, no padding of the bar's height is needed
    let gap = viewport.origin.y + viewport.size.height - last_bottom;
    assert!((gap - CARD_MARGIN).abs() < 0.5, "the last card ends {gap} px above the viewport's bottom edge, its margin is {CARD_MARGIN}");
}

#[test]
fn a_window_that_draws_under_the_bars_scrolls_its_page_to_the_bottom_of_the_surface() {
    let (width, height, top, bottom) = (411.43_f32, 914.29_f32, 48.76_f32, 48.0_f32);
    let w = lay_out_scrolling_page(width, height, side_insets(top, bottom, 0.0, 0.0), true);
    let (viewport, last_bottom) = viewport_and_last_card_at_the_end(&w);
    assert_eq!((viewport.origin.y, viewport.size.height), (0.0, height), "the page is the whole surface: the app pads it itself");
    assert!(last_bottom > height - bottom, "its last card reaches under the navigation bar: {last_bottom}");
}
