//! Headless tests for animation culling and idle-CPU timer invariants.
//!
//! Animation ticks only request frames when the animated node's clipped, transformed paint bounds
//! intersect a visible, non-minimized, non-occluded window. Culled animations advance on a wall
//! clock so they resume at the correct phase without a catch-up burst when scrolled back into view.

use super::*;
use azul_core::{
    dom::{DomId, NodeId},
    task::CSS_ANIMATION_TIMER_ID,
};

/// A 300x200 `overflow-y: scroll` box: a 32px spinner at its top, then
/// 1000px of filler, so scrolling the box by 600px takes the spinner far out
/// of its clip while the box itself stays on screen.
extern "C" fn spinner_in_scroller_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_css::{
        dynamic_selector::CssPropertyWithConditions,
        props::{
            layout::{
                dimensions::{LayoutHeight, LayoutWidth},
                overflow::LayoutOverflow,
            },
            property::CssProperty,
        },
    };
    use azul_layout::widgets::spinner::Spinner;

    let filler = Dom::create_div().with_css_props(
        vec![
            CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(280.0))),
            CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(1000.0))),
        ]
        .into(),
    );
    let scroller = Dom::create_div()
        .with_css_props(
            vec![
                CssPropertyWithConditions::simple(CssProperty::width(LayoutWidth::px(300.0))),
                CssPropertyWithConditions::simple(CssProperty::height(LayoutHeight::px(200.0))),
                CssPropertyWithConditions::simple(CssProperty::overflow_y(LayoutOverflow::Scroll)),
            ]
            .into(),
        )
        .with_child(Spinner::create().dom())
        .with_child(filler);
    Dom::create_body().with_child(scroller)
}

/// One driver period, in test-clock ms.
const FRAME_MS: u64 = 16;

/// Creates a [`spinner_in_scroller_layout`] window on a frozen test clock, stepping two driver
/// frames so tracks are sampled and bound to keyed display-list groups.
fn spinner_window() -> HeadlessWindow {
    azul_core::task::reset_test_clock();
    azul_core::task::freeze_test_clock();
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, spinner_in_scroller_layout);
    window.regenerate_layout().expect("initial layout");
    window.arm_animation_drivers_if_needed();
    for _ in 0..2 {
        let _ = azul_core::task::advance_test_clock_ms(FRAME_MS);
        let _ = window.process_timers_and_threads();
        window.relayout_only().expect("repaint");
        // The relayout rebuilt the list the flag asked for. A desktop frame
        // consumes the flag here; headless has no consumer, so the harness
        // does it, or every later tick would look dirty.
        window.common.display_list_dirty = false;
    }
    // The rebuild a new window is born owing: the frame path consumes it,
    // the direct calls above do not.
    let _ = window.common.take_regeneration();
    window
}

fn lw(window: &HeadlessWindow) -> &LayoutWindow {
    window.common.layout_window.as_ref().expect("layout window")
}

fn driver_armed(window: &HeadlessWindow) -> bool {
    lw(window).timers.contains_key(&CSS_ANIMATION_TIMER_ID)
}

/// The spinner's container node.
fn spinner_node(window: &HeadlessWindow) -> NodeId {
    node_with_class(window, "__azul-native-spinner").expect("the spinner is laid out")
}

/// Scroll the box around the spinner to `y`, the way the scroll physics
/// timer commits a wheel step.
fn scroll_box_to(window: &mut HeadlessWindow, y: f32) {
    let spinner = spinner_node(window);
    let lw = window.common.layout_window.as_mut().expect("layout window");
    let scroller = lw
        .layout_results
        .get(&DomId::ROOT_ID)
        .and_then(|r| r.styled_dom.node_hierarchy.as_container()[spinner].parent_id())
        .expect("the spinner sits in the scroll box");
    lw.scroll_manager.set_scroll_position(
        DomId::ROOT_ID,
        scroller,
        LogicalPosition::new(0.0, y),
        azul_core::task::Instant::now(),
    );
}

/// Returns `(t, duration_s)` for the spinner's first looping track (ignoring the one-shot fade-in).
fn looping_track(window: &HeadlessWindow) -> Option<(f32, f32)> {
    lw(window)
        .live_tracks
        .values()
        .find(|tr| tr.iterations_left.is_none())
        .map(|tr| (tr.t, tr.duration_s))
}

/// Distance between two phases on the unit circle.
fn phase_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(1.0);
    d.min(1.0 - d)
}

/// Run `n` driver periods; how many of them asked for a frame.
fn frames_requested_over(window: &mut HeadlessWindow, n: usize) -> usize {
    (0..n)
        .filter(|_| {
            let _ = azul_core::task::advance_test_clock_ms(FRAME_MS);
            window.process_timers_and_threads()
        })
        .count()
}

#[test]
fn an_offscreen_spinner_requests_no_frames() {
    let mut window = spinner_window();
    let armed_while_visible = driver_armed(&window);
    scroll_box_to(&mut window, 600.0);

    let requested = frames_requested_over(&mut window, 10);
    let still_armed = driver_armed(&window);
    let dirty = window.common.display_list_dirty;
    azul_core::task::reset_test_clock();

    assert!(
        armed_while_visible,
        "harness: a visible spinner keeps the animation driver armed"
    );
    assert_eq!(
        requested, 0,
        "a spinner scrolled 600px out of its 200px box asked for {requested} frames over 10 \
         driver periods; nothing it changes can be seen, so it must ask for none"
    );
    assert!(
        !still_armed,
        "with only a culled animation left, the driver timer must be removed so the window can \
         go idle"
    );
    assert!(!dirty, "a culled tick must not mark the display list dirty");
}

#[test]
fn a_spinner_scrolled_back_into_view_requests_a_frame_on_the_next_tick_at_its_wall_clock_phase() {
    let mut window = spinner_window();
    scroll_box_to(&mut window, 600.0);
    let (t_culled, duration_s) = looping_track(&window).expect("the ring loops");
    let culled_ms: u64 = 12 * FRAME_MS;
    let _ = frames_requested_over(&mut window, 12);

    // The scroll back is a pass of its own; every pass ends by arming the
    // animation drivers (`arm_animation_drivers_if_needed`).
    scroll_box_to(&mut window, 0.0);
    window.arm_animation_drivers_if_needed();
    let _ = azul_core::task::advance_test_clock_ms(FRAME_MS);
    let first = window.process_timers_and_threads();
    let (t_back, _) = looping_track(&window).expect("the ring still loops");
    // No catch-up burst: the frame after it is an ordinary one.
    let _ = azul_core::task::advance_test_clock_ms(FRAME_MS);
    let second = window.process_timers_and_threads();
    let (t_next, _) = looping_track(&window).expect("the ring still loops");
    azul_core::task::reset_test_clock();

    assert!(
        first,
        "the spinner is visible again: the very next driver tick must ask for a frame"
    );
    #[allow(clippy::cast_precision_loss)]
    let elapsed_s = (culled_ms + FRAME_MS) as f32 / 1000.0;
    let expected = (t_culled + elapsed_s / duration_s).rem_euclid(1.0);
    assert!(
        phase_distance(t_back, expected) < 0.02,
        "a culled animation keeps its clock: after {elapsed_s}s the loop must stand at phase \
         {expected}, not {t_back} (it was {t_culled} when it left the screen)"
    );
    #[allow(clippy::cast_precision_loss)]
    let one_frame = FRAME_MS as f32 / 1000.0 / duration_s;
    assert!(
        second && phase_distance(t_next, (t_back + one_frame).rem_euclid(1.0)) < 0.01,
        "after the catch-up the loop steps one frame per tick (second frame requested: \
         {second}, phase {t_back} -> {t_next})"
    );
}

/// A window that polls its threads turns its loop sixty times a second, and every turn asks which
/// animations are hidden: with nothing changed, the answer of the last time stands. (It was a walk of
/// the display list each time: two thirds of what AzWidgets used at rest.)
#[test]
fn a_window_at_rest_looks_for_hidden_animations_once() {
    let mut window = spinner_window();
    scroll_box_to(&mut window, 600.0);
    let _ = frames_requested_over(&mut window, 2);
    let walks = |window: &HeadlessWindow| {
        window.common.layout_window.as_ref().expect("a layout window").work.culling_walks()
    };
    let before = walks(&window);
    assert!(before > 0, "harness: the spinner is live and was looked for");
    let _ = frames_requested_over(&mut window, 60);
    let at_rest = walks(&window) - before;
    scroll_box_to(&mut window, 0.0);
    window.arm_animation_drivers_if_needed();
    let after_a_scroll = walks(&window) - before;
    azul_core::task::reset_test_clock();
    assert_eq!(at_rest, 0, "nothing changed in 60 turns");
    assert!(after_a_scroll > 0, "a scroll moves the spinner: it is looked for again");
}

#[test]
fn a_spinner_in_a_minimized_window_requests_no_frames() {
    let mut window = spinner_window();
    window
        .common
        .update_window_state(event::WindowStateSource::Os, |ws| {
            ws.flags.frame = WindowFrame::Minimized;
        });
    window.arm_animation_drivers_if_needed();

    let requested = frames_requested_over(&mut window, 10);
    let still_armed = driver_armed(&window);
    azul_core::task::reset_test_clock();

    assert_eq!(
        requested, 0,
        "a minimized window shows nothing: its spinner asked for {requested} frames"
    );
    assert!(!still_armed, "and its animation driver must be removed");
}

/// macOS reports a fully covered window through `occlusionState`; the shell
/// records it on the layout window (`window_occluded`) and every animation
/// in it is culled.
#[test]
fn a_spinner_in_an_occluded_window_requests_no_frames() {
    let mut window = spinner_window();
    if let Some(lw) = window.common.layout_window.as_mut() {
        lw.window_occluded = true;
    }
    window.arm_animation_drivers_if_needed();

    let requested = frames_requested_over(&mut window, 10);
    let still_armed = driver_armed(&window);
    azul_core::task::reset_test_clock();

    assert_eq!(
        requested, 0,
        "a covered window shows nothing: its spinner asked for {requested} frames"
    );
    assert!(!still_armed, "and its animation driver must be removed");
}

#[test]
fn a_visible_spinners_frame_damages_only_its_own_rect() {
    let mut window = spinner_window();
    let spinner = spinner_node(&window);
    let rect = lw(&window)
        .get_node_layout_rect(azul_core::dom::DomNodeId {
            dom: DomId::ROOT_ID,
            node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(spinner)),
        })
        .expect("the spinner has a box");

    let _ = azul_core::task::advance_test_clock_ms(FRAME_MS);
    let requested = window.process_timers_and_threads();
    window.relayout_only().expect("repaint");
    let damage = window.cpu_backend.last_frame_damage.clone();
    azul_core::task::reset_test_clock();

    assert!(requested, "harness: a visible spinner asks for its frame");
    // Each of the spinner's 3 nested rotating frames sweeps corners out to D/sqrt(2), and the
    // CPU compositor adds up to 2 px per axis (`COMPOSITE_REACH`, 2*sqrt(2) radial per frame)
    // plus 1 px `DIRECT_REACH`. For D=32, damage stays within D/sqrt(2) + 3*2*sqrt(2) + 1 px of
    // center (note the nested rotated bounding box can expand to ~17 px past the unrotated rect).
    let d = rect.size.width.max(rect.size.height);
    let turning_frames = 3.0;
    let slack = d * (core::f32::consts::FRAC_1_SQRT_2 - 0.5)
        + turning_frames * 2.0 * core::f32::consts::SQRT_2
        + 1.0;
    let (x0, y0) = (rect.origin.x - slack, rect.origin.y - slack);
    let (x1, y1) = (
        rect.origin.x + rect.size.width + slack,
        rect.origin.y + rect.size.height + slack,
    );
    match &damage {
        FrameDamage::Rects(rects) => {
            assert!(!rects.is_empty(), "a moving spinner damages something");
            for r in rects {
                assert!(
                    r.origin.x >= x0
                        && r.origin.y >= y0
                        && r.origin.x + r.size.width <= x1
                        && r.origin.y + r.size.height <= y1,
                    "a spinner frame damaged {r:?}, outside the spinner's own {rect:?}"
                );
            }
        }
        other => panic!(
            "a spinner frame must repaint only the spinner's rect, the frame damaged {other:?}"
        ),
    }
}

/// An idle window with no active animations, caret blink/tween, or user timers registers zero
/// timers and requests no frames.
#[test]
fn an_idle_window_registers_no_timers_and_requests_no_frames() {
    azul_core::task::reset_test_clock();
    azul_core::task::freeze_test_clock();
    let state = Arc::new(RefCell::new(RefAny::new(UiState {
        label: "nothing moves here".to_string(),
    })));
    let mut window = make_harness_window(&state);
    window.regenerate_layout().expect("initial layout");
    window.arm_animation_drivers_if_needed();
    let timers: Vec<usize> = lw(&window).timers.keys().map(|t| t.id).collect();
    let requested = frames_requested_over(&mut window, 10);
    azul_core::task::reset_test_clock();

    assert!(
        timers.is_empty(),
        "an idle window must register no timer, it registered {timers:x?}"
    );
    assert_eq!(
        requested, 0,
        "an idle window asked for {requested} frames over 10 periods"
    );
}

/// Transform and opacity animations (`PushReferenceFrame` / `PushOpacity` keyed groups) update
/// via repaint without rebuilding the window's display list.
#[test]
fn a_transform_and_opacity_animation_tick_does_not_rebuild_the_display_list() {
    let mut window = spinner_window();
    let rebuilds_before = lw(&window).frame_report.dl_rebuilds;

    let mut requested = 0;
    for _ in 0..5 {
        let _ = azul_core::task::advance_test_clock_ms(FRAME_MS);
        if window.process_timers_and_threads() {
            requested += 1;
        }
        // The desktop frame path (macOS `render_and_present_in_draw_rect`,
        // X11 / Wayland / Win32 alike).
        if window.common.display_list_dirty {
            window.common.display_list_dirty = false;
            if let Some(lw) = window.common.layout_window.as_mut() {
                lw.regenerate_display_list_for_dom(DomId::ROOT_ID);
            }
        }
    }
    let rebuilds = lw(&window).frame_report.dl_rebuilds - rebuilds_before;
    let regen = window.common.regeneration_pending();
    azul_core::task::reset_test_clock();

    assert_eq!(
        requested, 5,
        "harness: a visible spinner asks for every frame"
    );
    assert_eq!(
        rebuilds, 0,
        "five spinner frames rebuilt the whole display list {rebuilds} times; rotating and \
         fading keyed groups must only repaint"
    );
    assert!(!regen, "and must not queue a DOM regeneration");
}
