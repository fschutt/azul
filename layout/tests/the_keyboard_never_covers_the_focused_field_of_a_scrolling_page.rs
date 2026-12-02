//! The on-screen keyboard never covers the focused field of a scrolling page.
//!
//! The keyboard overlays the window and is no part of any scroll container, so a field in the
//! lower half of a scrolling page counted as visible while it was under the keyboard, and nothing
//! scrolled it into sight (a phone's alarm label, a note, a mail's body: every typing app). The
//! shell hands the insets over through `LayoutWindow::set_safe_area_insets`, which tells the
//! scroll manager where the keyboard's top edge is, and a keyboard that comes up (or changes its
//! height) with a node focused reveals that node above it.
//!
//! Every page is a phone's 400x300 window without margins; the field is 40 px tall.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeId},
    geom::LogicalSize,
    resources::{RendererResources, SystemAnimations},
    styled_dom::{NodeHierarchyItemId, StyledDom},
    task::Instant,
};
use azul_css::{
    props::basic::pixel::{OptionPixelValue, PixelValue},
    system::SafeAreaInsets,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    managers::{
        scroll_into_view::ScrollIntoViewOptions,
        scroll_state::{ScrollInputDevice, ScrollInputSource},
    },
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// A window with the page laid out: body(0) > [filler(1), field(2), tail(3)] with the field at
/// `field_top` px from the page's top and a tail that makes the page scroll.
fn phone_with_a_field_at(field_top: f32) -> LayoutWindow {
    phone_with_a_field_and_a_tail(field_top, 1000.0)
}

/// [`phone_with_a_field_at`] with the tail below the field `tail` px high: the page ends `tail` px under the field.
fn phone_with_a_field_and_a_tail(field_top: f32, tail: f32) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    let dom = Dom::create_body()
        .with_css("margin: 0;")
        .with_child(Dom::create_div().with_css(format!("height: {field_top}px;").as_str()))
        .with_child(Dom::create_div().with_css("height: 40px;"))
        .with_child(Dom::create_div().with_css(format!("height: {tail}px;").as_str()));
    let mut debug = None;
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut debug,
    )
    .expect("the page lays out");
    lw
}

fn now() -> Instant {
    Instant::from(std::time::Instant::now())
}

fn field() -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(2))),
    }
}

fn keyboard(px: f32) -> SafeAreaInsets {
    SafeAreaInsets {
        keyboard: OptionPixelValue::Some(PixelValue::px(px)),
        ..SafeAreaInsets::default()
    }
}

fn page_offset(lw: &LayoutWindow) -> f32 {
    lw.scroll_manager
        .get_current_offset(DomId::ROOT_ID, NodeId::new(0))
        .map_or(0.0, |o| o.y)
}

/// Where the field's bottom edge is on the screen now (the page is the viewport's scroller).
fn field_bottom_on_screen(lw: &LayoutWindow, field_top: f32) -> f32 {
    field_top + 40.0 - page_offset(lw)
}

/// A field at y = 200..240 in a 300 px window is on the screen. The keyboard is 120 px: it covers
/// y >= 180, and the field has to be scrolled up by at least 60 px to end above it.
///
/// Mutation: the shell's insets stored with no word to the scroll manager (the state before this
/// change): the field is "visible" at y = 240 and the page stays where it is.
#[test]
fn a_keyboard_that_comes_up_scrolls_the_focused_field_above_it() {
    let mut lw = phone_with_a_field_at(200.0);
    lw.focus_manager.set_focused_node(Some(field()));
    assert_eq!(page_offset(&lw), 0.0, "harness: nothing scrolled yet");

    let moved = lw.set_safe_area_insets(keyboard(120.0), now(), false);

    assert!(moved, "a scroll container moved");
    let bottom = field_bottom_on_screen(&lw, 200.0);
    assert!(
        bottom <= 180.0 + 0.5,
        "the field's bottom is at y = {bottom}, under the keyboard that starts at y = 180"
    );
}

/// Nothing is focused: a keyboard that comes up moves nothing (the keyboard of a system dialog, a
/// focus that is not the page's).
#[test]
fn a_keyboard_with_nothing_focused_scrolls_nothing() {
    let mut lw = phone_with_a_field_at(200.0);
    assert!(!lw.set_safe_area_insets(keyboard(120.0), now(), false));
    assert_eq!(page_offset(&lw), 0.0);
}

/// A field that already ends above the keyboard is where it should be: no scroll.
#[test]
fn a_field_above_the_keyboard_stays_where_it_is() {
    let mut lw = phone_with_a_field_at(20.0);
    lw.focus_manager.set_focused_node(Some(field()));
    assert!(!lw.set_safe_area_insets(keyboard(120.0), now(), false));
    assert_eq!(page_offset(&lw), 0.0);
}

/// A keyboard that grows (a suggestion bar, another layout) moves the field again, and one that
/// goes away asks for no scroll: the page is left where the person put it.
#[test]
fn a_taller_keyboard_scrolls_further_and_a_keyboard_that_leaves_scrolls_nothing() {
    let mut lw = phone_with_a_field_at(200.0);
    lw.focus_manager.set_focused_node(Some(field()));
    assert!(lw.set_safe_area_insets(keyboard(120.0), now(), false));
    let first = page_offset(&lw);

    assert!(lw.set_safe_area_insets(keyboard(200.0), now(), false), "100 px covered now: the field must move up by 40 px more");
    let second = page_offset(&lw);
    assert!(second > first + 30.0, "the page scrolled further ({first} -> {second})");
    assert!(field_bottom_on_screen(&lw, 200.0) <= 100.0 + 0.5, "above y = 100");

    assert!(!lw.set_safe_area_insets(SafeAreaInsets::default(), now(), false), "a keyboard that leaves asks for no scroll");
    assert_eq!(page_offset(&lw), second, "the page stays where it is");
    assert_eq!(lw.scroll_manager.covered_below(), None, "and nothing is covered any more");
}

/// The same inset reported again (the keyboard's animation sends one per frame, and the Java side
/// hands the same numbers over twice) is no new reveal.
#[test]
fn the_same_keyboard_reported_again_scrolls_nothing_more() {
    let mut lw = phone_with_a_field_at(200.0);
    lw.focus_manager.set_focused_node(Some(field()));
    assert!(lw.set_safe_area_insets(keyboard(120.0), now(), false));
    let once = page_offset(&lw);
    assert!(!lw.set_safe_area_insets(keyboard(120.0), now(), false));
    assert_eq!(page_offset(&lw), once);
}

/// A shell that reports the keyboard once, when its animation starts (iOS), has the page follow it on the scroll physics: nothing jumps,
/// and the physics is handed the offset that puts the field above the keyboard, the same `AnimateTo` the caret's glide rides.
///
/// Mutation: the page jumping at once whatever the shell asks for (an abrupt page under a keyboard that slides up): the offset is 60 at
/// the call and the queue is empty.
#[test]
fn a_keyboard_reported_once_has_the_page_glide_to_its_place() {
    let mut lw = phone_with_a_field_at(200.0);
    lw.focus_manager.set_focused_node(Some(field()));
    assert!(lw.set_safe_area_insets(keyboard(120.0), now(), true), "a scroll container is to move");
    assert_eq!(page_offset(&lw), 0.0, "the page has not jumped: the scroll physics is on its way");

    let inputs = lw.scroll_manager.scroll_input_queue.take_all();
    assert_eq!(inputs.len(), 1, "one container moves: {inputs:?}");
    let input = &inputs[0];
    assert_eq!(input.source, ScrollInputSource::AnimateTo, "a target to seek, not a delta");
    assert_eq!(input.device, ScrollInputDevice::Keyboard, "the engine's own motion: a person's scroll retires it");
    assert_eq!((input.dom_id, input.node_id), (DomId::ROOT_ID, NodeId::new(0)), "the page");
    // the field ends at y = 240, the keyboard starts at y = 180: the target is the 60 px that clear it
    assert!((input.delta.y - 60.0).abs() < 0.5, "the absolute target puts the field's bottom on the keyboard's top edge: {:?}", input.delta);
}

/// The glide goes no further than the content allows: a target past the end of the page would be a spring that never settles.
#[test]
fn the_glide_targets_stay_within_the_pages_content() {
    // The page is 400 + 40 + 10 = 450 px high in a 300 px window: it scrolls 150 px at most, and the field (bottom at 440) would need 260.
    let mut lw = phone_with_a_field_and_a_tail(400.0, 10.0);
    lw.focus_manager.set_focused_node(Some(field()));
    assert!(lw.set_safe_area_insets(keyboard(120.0), now(), true));
    let inputs = lw.scroll_manager.scroll_input_queue.take_all();
    assert_eq!(inputs.len(), 1, "{inputs:?}");
    assert!((inputs[0].delta.y - 150.0).abs() < 0.5, "the target is the end of the page, not the 260 px the field would need: {:?}", inputs[0].delta);
}

/// A shell that reports every frame of the animation (Android) moves the page in step with it: no queued glide, the offset is there.
#[test]
fn a_keyboard_reported_every_frame_moves_the_page_in_step() {
    let mut lw = phone_with_a_field_at(200.0);
    lw.focus_manager.set_focused_node(Some(field()));
    assert!(lw.set_safe_area_insets(keyboard(120.0), now(), false));
    assert!(!lw.scroll_manager.scroll_input_queue.has_pending(), "nothing is left for the physics to do");
    assert!(field_bottom_on_screen(&lw, 200.0) <= 180.0 + 0.5, "the field is above the keyboard at once");
}

/// A person who turned the system's animations off (or a harness that wants no frame mid-glide) gets the page where it belongs at once,
/// whatever the shell asks for.
#[test]
fn with_the_animations_off_the_page_jumps_whatever_the_shell_asks_for() {
    let mut lw = phone_with_a_field_at(200.0);
    lw.system_animations_override = Some(SystemAnimations::disabled());
    lw.focus_manager.set_focused_node(Some(field()));
    assert!(lw.set_safe_area_insets(keyboard(120.0), now(), true));
    assert!(!lw.scroll_manager.scroll_input_queue.has_pending(), "no glide is queued");
    assert!(field_bottom_on_screen(&lw, 200.0) <= 180.0 + 0.5, "the field is above the keyboard at once");
}

/// A field focused while the keyboard is ALREADY up (tab to the next field of a form): the focus
/// path's own reveal aims above the keyboard too, with no word from the shell.
#[test]
fn a_reveal_with_the_keyboard_up_aims_above_it() {
    let mut lw = phone_with_a_field_at(200.0);
    lw.set_safe_area_insets(keyboard(120.0), now(), false);
    lw.scroll_node_into_view(field(), ScrollIntoViewOptions::nearest().with_instant(), now());
    assert!(field_bottom_on_screen(&lw, 200.0) <= 180.0 + 0.5);
}

/// No keyboard (a desktop, a phone before the keyboard): a reveal is what it always was.
#[test]
fn without_a_keyboard_a_visible_field_is_not_scrolled() {
    let mut lw = phone_with_a_field_at(200.0);
    let adjustments = lw.scroll_node_into_view(field(), ScrollIntoViewOptions::nearest(), now());
    assert!(adjustments.is_empty());
    assert_eq!(page_offset(&lw), 0.0);
}
