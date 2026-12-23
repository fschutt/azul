//! Tests of what a layout window does with the settings it is given
//! (`LayoutWindow::set_settings`): the switches it answers, the scroll direction the environment
//! pins, the walk of every scroll-driven box, and that a window without settings has the
//! behaviour of an empty environment.

use azul_core::resources::NaturalScroll;
use azul_css::env::MapEnv;
use rust_fontconfig::FcFontCache;

use super::*;
use crate::settings::LayoutSettings;

fn window() -> LayoutWindow {
    LayoutWindow::new(FcFontCache::default()).expect("a layout window")
}

/// The settings an environment that sets `pairs` asks for.
fn settings_of(pairs: &[(&str, &str)]) -> LayoutSettings {
    let mut env = MapEnv::new();
    for (name, value) in pairs {
        env.set(name, value);
    }
    LayoutSettings::from_lookup(&env)
}

/// A window nobody gave settings has the behaviour of an empty environment: every path of a
/// rebuild is on, and nothing is pinned or walked.
///
/// Mutation: a window whose switches start with a path off fails the first three assertions.
#[test]
fn a_window_without_settings_runs_every_path_and_pins_nothing() {
    let lw = window();
    assert!(lw.switches.diff_first_enabled());
    for step in DiffFirstStep::ALL {
        assert!(lw.switches.diff_first_step(step), "{step:?}");
    }
    assert!(lw.switches.state_colors_from_the_build());
    assert!(lw.switches.move_in_place_enabled());
    assert!(!lw.scroll_manager.is_natural_scroll());
    assert!(!lw.gpu_state_manager.walk_every_frame);
    assert_eq!(lw.settings, LayoutSettings::default());
}

/// What the environment asked for reaches the owners of the switches: the window's switches, the
/// scroll manager and the GPU state manager.
#[test]
fn the_settings_a_window_is_given_reach_the_things_that_use_them() {
    let mut lw = window();
    lw.set_settings(settings_of(&[
        ("AZ_DIFF_FIRST", "0"),
        ("AZ_EAGER_STATE_COLORS", "0"),
        ("AZ_MOVE_IN_PLACE", "0"),
        ("AZ_NATURAL_SCROLL", "1"),
        ("AZ_WALK_SCROLL_BOXES", "1"),
    ]));
    assert!(!lw.switches.diff_first_enabled(), "AZ_DIFF_FIRST=0 is no step");
    assert!(!lw.switches.state_colors_from_the_build());
    assert!(!lw.switches.move_in_place_enabled());
    assert!(lw.scroll_manager.is_natural_scroll(), "AZ_NATURAL_SCROLL=1 pins the natural direction");
    assert!(lw.gpu_state_manager.walk_every_frame);
    assert!(lw.settings.window.walk_scroll_boxes);
}

/// `AZ_DIFF_FIRST` names the steps that are on; the window chooses its own on top of them, and
/// `None` is the settings' answer again.
#[test]
fn the_steps_of_the_diff_first_rebuild_are_the_ones_the_settings_name() {
    let mut lw = window();
    lw.set_settings(settings_of(&[("AZ_DIFF_FIRST", "text,nodes")]));
    assert!(lw.switches.diff_first_step(DiffFirstStep::Text));
    assert!(lw.switches.diff_first_step(DiffFirstStep::Nodes));
    assert!(!lw.switches.diff_first_step(DiffFirstStep::Style));
    assert!(!lw.switches.diff_first_step(DiffFirstStep::TreeList));
    lw.switches.set_diff_first(Some(true));
    assert!(lw.switches.diff_first_step(DiffFirstStep::Style), "the window's own choice wins");
    lw.switches.set_diff_first(None);
    assert!(!lw.switches.diff_first_step(DiffFirstStep::Style), "None: the settings' again");
    // another window is not touched by any of it
    assert!(window().switches.diff_first_step(DiffFirstStep::Style));
}

/// The pin of the environment outranks the app's choice, whichever of the two the window hears
/// first; without a pin the app decides.
///
/// Mutation: an `adopt_app_natural_scroll` that ignores the pin fails the first two blocks.
#[test]
fn an_environment_pin_of_the_scroll_direction_outranks_the_app() {
    let pin = [("AZ_NATURAL_SCROLL", "0")];

    let mut app_first = window();
    app_first.scroll_manager.adopt_app_natural_scroll(NaturalScroll::Enabled);
    assert!(app_first.scroll_manager.is_natural_scroll(), "no pin yet: the app decides");
    app_first.set_settings(settings_of(&pin));
    assert!(!app_first.scroll_manager.is_natural_scroll(), "the pin outranks what the app chose");

    let mut pin_first = window();
    pin_first.set_settings(settings_of(&pin));
    pin_first.scroll_manager.adopt_app_natural_scroll(NaturalScroll::Enabled);
    assert!(!pin_first.scroll_manager.is_natural_scroll(), "and the app cannot move a pin");

    let mut unpinned = window();
    unpinned.set_settings(LayoutSettings::default());
    unpinned.scroll_manager.adopt_app_natural_scroll(NaturalScroll::Enabled);
    assert!(unpinned.scroll_manager.is_natural_scroll(), "without a pin the app decides");
}

// ---------------------------------------------------------------------------------------------------------------
// The edits a layout pass lands again (E78): every one is in the layout tree before the display list is built.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
};

use crate::{
    callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem,
    window_state::FullWindowState,
};

/// Two fields one above the other in the page, each a `div[contenteditable]` that holds its text (the shape of the e2e
/// scenario `focus_change_undo_snapshot_per_keystroke_reaches_fixpoint`). The fields have a size of their own, so that what
/// is typed in them moves no box: the list a layout pass makes copies their runs, as it copies those of every box that kept
/// its place.
const TWO_FIELDS_CSS: &str = "* { margin: 0; padding: 0; } body { font-size: 14px; width: 600px; } \
                              .ed { display: block; width: 200px; height: 40px; }";

/// The first field (`body(0) > div(1) > text(2)`), the node the edits go to.
const FIRST_FIELD: usize = 1;
/// The second field (`div(3) > text(4)`).
const SECOND_FIELD: usize = 3;

fn field(text: &str) -> Dom {
    let ids: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class("ed".into())].into();
    Dom::create_div()
        .with_contenteditable(true)
        .with_ids_and_classes(ids)
        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(text))
}

fn two_fields() -> StyledDom {
    let mut dom = Dom::create_body().with_child(field("alpha")).with_child(field("beta"));
    let (css, _) = azul_css::parser2::new_from_str(TWO_FIELDS_CSS);
    StyledDom::create(&mut dom, css)
}

fn two_fields_window_state() -> FullWindowState {
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(800.0, 600.0);
    state
}

fn lay_out(lw: &mut LayoutWindow, styled_dom: StyledDom) {
    lw.layout_and_generate_display_list(
        styled_dom,
        &two_fields_window_state(),
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .expect("a layout pass");
}

/// The page of the two fields, laid out, in a window that compares every patched display list with the whole list of the same
/// layout (`AZ_PATCH_VERIFY`, which the e2e suites turn on).
fn two_fields_window() -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    lw.settings.window.patch_verify = true;
    lw.current_window_state = two_fields_window_state();
    lay_out(&mut lw, two_fields());
    lw
}

/// A layout pass of the DOM the window shows, as a shell runs it after anything that is no new DOM of the app (a resize, a
/// field that asks for room): the page laid out again from its own text, which holds none of what was typed.
fn lay_the_page_out_again(lw: &mut LayoutWindow) {
    let styled_dom = lw
        .layout_results
        .remove(&DomId::ROOT_ID)
        .map(|result| result.styled_dom)
        .expect("a page laid out before");
    lay_out(lw, styled_dom);
}

/// Focus the field as the e2e runner's `focus_node` does (the caret is seeded at the end of its text), and type `text`
/// through the runner's `text_input` (`process_text_input`, then the landing of the edit).
fn type_into(lw: &mut LayoutWindow, field_block: usize, text: &str) {
    let target = DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(field_block))),
    };
    lw.focus_manager.set_focused_node(Some(target));
    let _ = lw.handle_focus_change_for_cursor_blink(Some(target), &two_fields_window_state());
    lw.finalize_pending_focus_changes();
    assert!(
        !lw.process_text_input(text).is_empty(),
        "premise: the text goes to the field that has the focus"
    );
    let _ = lw.apply_pending_text_and_reveal();
}

fn display_list_items(lw: &LayoutWindow) -> Vec<String> {
    lw.get_layout_result(&DomId::ROOT_ID)
        .expect("layout result")
        .display_list
        .items
        .iter()
        .map(|item| format!("{item:?}"))
        .collect()
}

/// The glyphs of every text run of the list, run by run.
fn glyphs_on_screen(lw: &LayoutWindow) -> Vec<usize> {
    lw.get_layout_result(&DomId::ROOT_ID)
        .expect("layout result")
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::Text { glyphs, .. } => Some(glyphs.len()),
            _ => None,
        })
        .collect()
}

/// The text a field shows: what the app laid it out from, with what was typed into it.
fn text_of(lw: &LayoutWindow, field_block: usize) -> String {
    let content = lw.get_text_before_textinput(DomId::ROOT_ID, NodeId::new(field_block));
    lw.extract_text_from_inline_content(&content)
}

/// How many display lists of the whole document `step` built (`FrameReport::dl_rebuilds`).
fn lists_built_by(lw: &mut LayoutWindow, step: impl FnOnce(&mut LayoutWindow)) -> u32 {
    let before = lw.frame_report.dl_rebuilds;
    step(lw);
    lw.frame_report.dl_rebuilds - before
}

/// Two fields hold an edit the app has not been handed; a layout pass lays the page out from the app's text (which holds
/// neither) and lands both edits again. The list of the page is built ONCE, from the tree in which both are landed.
///
/// Built after each, the list that follows the first edit copies the run of the second from the list before - the text it was
/// typed to - while the tree it is built from still holds the text the pass laid the field out from: the list and the whole
/// list of the same layout differ in that run and in the width of its hit-test area. `AZ_PATCH_VERIFY` stops the pass there
/// (the e2e scenario `focus_change_undo_snapshot_per_keystroke_reaches_fixpoint_640e65d0` is that stop), and every list but the
/// last of a pass was painted over by the next one.
///
/// Mutation: land the nodes one `reapply_dirty_text_node` at a time (the funnel's loop before the fix of E78): two lists for
/// the two edits, in every pass.
#[test]
fn a_layout_pass_lands_all_its_edits_before_it_builds_the_list() {
    let mut untouched = two_fields_window();
    let at_rest = lists_built_by(&mut untouched, lay_the_page_out_again);

    let mut lw = two_fields_window();
    type_into(&mut lw, FIRST_FIELD, "x");
    type_into(&mut lw, SECOND_FIELD, "z");
    assert_eq!(
        lw.content_overlay.iter_text().count(),
        2,
        "premise: both fields hold an edit the app has not been handed"
    );
    assert_eq!(text_of(&lw, FIRST_FIELD), "alphax", "premise: the first edit landed in its field");
    assert_eq!(text_of(&lw, SECOND_FIELD), "betaz", "premise: the second edit landed in its field");
    let glyphs = glyphs_on_screen(&lw);
    assert_eq!(glyphs, vec![6, 5], "premise: both edits are on the screen, one run of glyphs each");

    let mut built = Vec::new();
    for _ in 0..3 {
        built.push(lists_built_by(&mut lw, lay_the_page_out_again));
        assert_eq!(glyphs_on_screen(&lw), glyphs, "both edits are on the screen after the pass");
    }

    assert!(
        built.iter().all(|lists| *lists <= at_rest + 1),
        "a pass builds the list at most once more for the two edits (the pass of a page nobody edited builds {at_rest}): {built:?}"
    );
    let as_left = display_list_items(&lw);
    lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
    assert_eq!(
        as_left,
        display_list_items(&lw),
        "the list the pass leaves is the list of a build of the whole page from the same layout"
    );
}

/// A window on a simulated phone reports the bars the window hid as not on screen, as a phone's shell does
/// (`LayoutWindow::effective_display_features`): an app that hides the status bar reads a bar that is
/// gone and puts its tab strip in the band.
///
/// Mutation: the simulation that ignores the request reports the status bar as visible in the second
/// assertion.
#[test]
fn a_simulated_phone_reports_the_status_bar_the_window_hid_as_not_on_screen() {
    let lw = window();
    let mut state = crate::window_state::FullWindowState::default();
    state.flags.display_preset = azul_core::display_features::DisplayPreset::Pixel8;
    state.size.dimensions = azul_core::geom::LogicalSize::new(412.0, 915.0);
    let status = |state: &crate::window_state::FullWindowState| {
        lw.effective_display_features(state).bars.status.into_option().map(|bar| bar.visible)
    };
    assert_eq!(status(&state), Some(true), "the simulation shows the status bar until the window asks");
    state.flags.system_bars.status = azul_core::display_features::SystemBarMode::HiddenTransient;
    assert_eq!(status(&state), Some(false), "the window hid it");
    state.flags.display_preset = azul_core::display_features::DisplayPreset::Off;
    assert_eq!(status(&state), None, "a window with no preset reports what the shell reported: no bars on a host");
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> azul_core::geom::LogicalRect {
    azul_core::geom::LogicalRect::new(
        azul_core::geom::LogicalPosition::new(x, y),
        azul_core::geom::LogicalSize::new(w, h),
    )
}

/// A window that grew has the strip at its right and the strip at its bottom as damage, and the
/// corner lies in both: the pixels covered are the new window less the old one, once.
///
/// Mutation: a union that adds the rects (what `area` does) reads 2534400 here, 1.22 windows.
#[test]
fn the_union_area_counts_the_corner_of_two_strips_once() {
    let strips = FrameDamage::Rects(vec![rect(640.0, 0.0, 1280.0, 1080.0), rect(0.0, 480.0, 1920.0, 600.0)]);
    let grown = 1920.0 * 1080.0 - 640.0 * 480.0;
    assert_eq!(strips.union_area(1920.0 * 1080.0), grown);
    assert_eq!(strips.area(1920.0 * 1080.0), 1280.0 * 1080.0 + 1920.0 * 600.0);
}

/// The kinds: nothing is nothing, the window is the window, and a rect inside another adds none.
#[test]
fn the_union_area_of_none_full_and_nested_rects() {
    assert_eq!(FrameDamage::None.union_area(100.0), 0.0);
    assert_eq!(FrameDamage::Full.union_area(100.0), 100.0);
    assert_eq!(FrameDamage::Rects(Vec::new()).union_area(100.0), 0.0);
    let nested = FrameDamage::Rects(vec![rect(0.0, 0.0, 10.0, 10.0), rect(2.0, 2.0, 3.0, 3.0)]);
    assert_eq!(nested.union_area(0.0), 100.0);
    let twice = FrameDamage::Rects(vec![rect(0.0, 0.0, 4.0, 4.0); 5]);
    assert_eq!(twice.union_area(0.0), 16.0, "the same rect of five frames is one rect");
}

/// Rects that only touch, and rects apart, add their areas. A rect with no area, a negative side
/// or a side that is not a number covers nothing.
#[test]
fn the_union_area_of_touching_apart_and_degenerate_rects() {
    let touching = FrameDamage::Rects(vec![rect(0.0, 0.0, 5.0, 5.0), rect(5.0, 0.0, 5.0, 5.0)]);
    assert_eq!(touching.union_area(0.0), 50.0);
    let apart = FrameDamage::Rects(vec![rect(0.0, 0.0, 2.0, 2.0), rect(10.0, 10.0, 3.0, 3.0)]);
    assert_eq!(apart.union_area(0.0), 13.0);
    let degenerate = FrameDamage::Rects(vec![
        rect(0.0, 0.0, 0.0, 9.0),
        rect(0.0, 0.0, -4.0, 4.0),
        rect(0.0, 0.0, f32::NAN, 4.0),
        rect(0.0, 0.0, f32::INFINITY, 4.0),
        rect(1.0, 1.0, 2.0, 2.0),
    ]);
    assert_eq!(degenerate.union_area(0.0), 4.0);
}

/// Three rects that cross in a plus and an L: the sweep is exact, not a bounding box.
#[test]
fn the_union_area_of_crossing_rects_is_exact() {
    let plus = FrameDamage::Rects(vec![rect(0.0, 4.0, 12.0, 4.0), rect(4.0, 0.0, 4.0, 12.0)]);
    assert_eq!(plus.union_area(0.0), 48.0 + 48.0 - 16.0);
    let l = FrameDamage::Rects(vec![rect(0.0, 0.0, 10.0, 3.0), rect(0.0, 0.0, 3.0, 10.0), rect(0.0, 7.0, 10.0, 3.0)]);
    assert_eq!(l.union_area(0.0), 30.0 + 30.0 + 30.0 - 9.0 - 9.0);
}
