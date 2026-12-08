//! The start and the end of a scroll gesture reach the node under the pointer, as
//! `HoverEventFilter::ScrollStart` / `ScrollEnd` promise ("on the hovered element"),
//! driven through the REAL dispatcher on a headless window (`wheel`, `tick_ms`).
//!
//! A gesture belongs to the window, so `ScrollStart` and `ScrollEnd` are aimed at the window
//! itself, which is no node: the hover plan of such a target was empty, and a scroll box that
//! listened with `HoverEventFilter::ScrollEnd` - the list that renders the rows in view once a
//! scroll settles, the file view of AzDrive, the page strip of AzReview - never heard its
//! gesture end. The nodes under the pointer hear it now: the box, and every ancestor of it,
//! innermost first; a box the pointer is not over hears nothing.

use std::sync::{Arc, Mutex};

use azul_core::{
    callbacks::Update,
    dom::Dom,
    events::{EventFilter, HoverEventFilter},
    refany::RefAny,
    styled_dom::StyledDom,
};

use super::run_e2e_test_keeping_runner;
use crate::callbacks::CallbackInfo;

/// What the listeners heard, by name, in order.
type Heard = Arc<Mutex<Vec<&'static str>>>;

/// A listener's data: the name it logs under and the log.
struct Listener {
    name: &'static str,
    log: Heard,
}

extern "C" fn heard(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(listener) = data.downcast_ref::<Listener>() {
        listener
            .log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(listener.name);
    }
    Update::DoNothing
}

/// `dom` listening to the start of a gesture as `names.0` and to its end as `names.1`.
fn listen(dom: Dom, names: (&'static str, &'static str), log: &Heard) -> Dom {
    let callback: extern "C" fn(RefAny, CallbackInfo) -> Update = heard;
    let to = |name| {
        RefAny::new(Listener {
            name,
            log: Arc::clone(log),
        })
    };
    dom.with_callback(
        EventFilter::Hover(HoverEventFilter::ScrollStart),
        to(names.0),
        callback as usize,
    )
    .with_callback(
        EventFilter::Hover(HoverEventFilter::ScrollEnd),
        to(names.1),
        callback as usize,
    )
}

/// body (listens as `root`) 400 x 400 >
///   #box, 300 x 200 at the origin, scrolls, listens as `box` > #tall, 300 x 2000
///   #other, 300 x 100 below it, scrolls, listens as `other` > #tall-other, 300 x 1000
fn page(log: &Heard) -> StyledDom {
    let scrolling = |id: &str, tall: &str, names| {
        listen(
            Dom::create_div()
                .with_id(id.into())
                .with_child(Dom::create_div().with_id(tall.into())),
            names,
            log,
        )
    };
    let mut dom = listen(Dom::create_body(), ("root start", "root end"), log)
        .with_child(scrolling("box", "tall", ("box start", "box end")))
        .with_child(scrolling("other", "tall-other", ("other start", "other end")));
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } body { width: 400px; height: 400px; } \
         #box { width: 300px; height: 200px; overflow-y: scroll; } \
         #tall { width: 300px; height: 2000px; } \
         #other { width: 300px; height: 100px; overflow-y: scroll; } \
         #tall-other { width: 300px; height: 1000px; }",
    );
    StyledDom::create(&mut dom, css)
}

/// Runs `steps` on the page and returns what the listeners heard.
fn run(steps: serde_json::Value) -> Vec<&'static str> {
    run_at(96, steps)
}

/// [`run`] on a window of `dpi`.
fn run_at(dpi: u32, steps: serde_json::Value) -> Vec<&'static str> {
    let log: Heard = Arc::new(Mutex::new(Vec::new()));
    let test: super::E2eTest = serde_json::from_value(serde_json::json!({
        "name": "scroll_gesture_events",
        "setup": { "window_width": 400, "window_height": 400, "dpi": dpi },
        "steps": steps
    }))
    .expect("scenario json");
    let (result, _runner) = run_e2e_test_keeping_runner(&test, Some(page(&log)));
    assert_eq!(result.status, "pass", "{:#?}", result.steps);
    let heard = log.lock().unwrap_or_else(|e| e.into_inner()).clone();
    heard
}

/// The steps that let a wheel glide run out: the physics timer takes one step (at most 50 ms of
/// spring) per turn of the loop, and a scenario gives the turns one by one - one big `tick_ms` is one
/// step. A notch of 120 px is at its target after about five of them.
fn glide() -> Vec<serde_json::Value> {
    (0..12)
        .flat_map(|_| {
            [
                serde_json::json!({ "op": "tick_ms", "ms": 50 }),
                serde_json::json!({ "op": "wait_frame" }),
            ]
        })
        .collect()
}

/// What was heard of the START of a gesture: the glide may end while the frames of the scenario run,
/// and its end is told too.
fn starts(heard: &[&'static str]) -> Vec<&'static str> {
    heard
        .iter()
        .copied()
        .filter(|name| name.ends_with(" start"))
        .collect()
}

/// A wheel over the box starts a gesture for the box under the pointer and for the root above
/// it, innermost first - and for no other box.
#[test]
fn a_wheel_over_a_box_starts_a_gesture_for_that_box_and_its_ancestors() {
    let heard = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "wheel", "x": 40.0, "y": 30.0, "delta_x": 0.0, "delta_y": -120.0 },
        { "op": "wait_frame" }
    ]));
    assert_eq!(starts(&heard), vec!["box start", "root start"], "{heard:?}");
}

/// The pointer over the other box: that box and the root hear it, this one does not.
#[test]
fn a_wheel_over_another_box_does_not_reach_this_one() {
    let heard = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "wheel", "x": 40.0, "y": 250.0, "delta_x": 0.0, "delta_y": -120.0 },
        { "op": "wait_frame" }
    ]));
    assert_eq!(starts(&heard), vec!["other start", "root start"], "{heard:?}");
    assert!(
        heard.iter().all(|name| !name.starts_with("box ")),
        "the box the pointer is not over heard something: {heard:?}"
    );
}

/// The glide ends, the gesture ends: the box that heard it start hears it end, and so does every
/// ancestor, each listener once - and a pointer move after it tells nothing again.
#[test]
fn the_end_of_the_gesture_reaches_the_box_that_heard_it_start() {
    let mut steps = vec![
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wheel", "x": 40.0, "y": 30.0, "delta_x": 0.0, "delta_y": -120.0 }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    steps.extend(glide());
    steps.extend([
        serde_json::json!({ "op": "assert_scroll", "selector": "#box", "y": 120.0, "tolerance": 3.0 }),
        serde_json::json!({ "op": "mouse_move", "x": 41.0, "y": 31.0 }),
        serde_json::json!({ "op": "wait_frame" }),
    ]);
    let heard = run(serde_json::Value::Array(steps));
    assert_eq!(
        heard,
        vec!["box start", "root start", "box end", "root end"]
    );
}

/// The end is told when the glide ends, not at the next input: the physics timer that closes a
/// wheel gesture runs no event pass of its own, so the arm that closes it runs one. Nothing after
/// the glide - no pointer move, no key - and the box has heard it.
#[test]
fn the_end_of_a_wheel_gesture_is_told_when_its_glide_ends() {
    let mut steps = vec![
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wheel", "x": 40.0, "y": 30.0, "delta_x": 0.0, "delta_y": -120.0 }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    steps.extend(glide());
    steps.push(
        serde_json::json!({ "op": "assert_scroll", "selector": "#box", "y": 120.0, "tolerance": 3.0 }),
    );
    let heard = run(serde_json::Value::Array(steps));
    assert_eq!(
        heard,
        vec!["box start", "root start", "box end", "root end"]
    );
}

/// A scroll that is not the user's - the app's `scroll_node_by`, the reveal of a focused node - is
/// no gesture: it starts none and ends none, by design (`ScrollInputSource::Programmatic`).
#[test]
fn a_programmatic_scroll_is_no_gesture() {
    let heard = run(serde_json::json!([
        { "op": "wait_frame" },
        { "op": "mouse_move", "x": 40.0, "y": 30.0 },
        { "op": "wait_frame" },
        { "op": "scroll_node_by", "selector": "#box", "delta_x": 0.0, "delta_y": 120.0 },
        { "op": "wait_frame" },
        { "op": "tick_ms", "ms": 2000 },
        { "op": "wait_frame" },
        { "op": "assert_scroll", "selector": "#box", "y": 120.0, "tolerance": 3.0 },
        { "op": "mouse_move", "x": 41.0, "y": 31.0 },
        { "op": "wait_frame" }
    ]));
    assert!(heard.is_empty(), "{heard:?}");
}

/// The turns a long glide needs: `count` of the 50 ms steps with a frame after each.
fn glide_of(count: usize) -> Vec<serde_json::Value> {
    (0..count)
        .flat_map(|_| {
            [
                serde_json::json!({ "op": "tick_ms", "ms": 50 }),
                serde_json::json!({ "op": "wait_frame" }),
            ]
        })
        .collect()
}

/// A wheel that asks for more than the box has (900 px of room, 1000 asked) is clamped at the end
/// of the content, and the gesture ends there like any other.
#[test]
fn a_wheel_past_the_end_of_the_content_still_ends_the_gesture() {
    let mut steps = vec![
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wheel", "x": 40.0, "y": 250.0, "delta_x": 0.0, "delta_y": -1000.0 }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    steps.extend(glide_of(60));
    steps.push(
        serde_json::json!({ "op": "assert_scroll", "selector": "#other", "y": 900.0, "tolerance": 3.0 }),
    );
    let heard = run(serde_json::Value::Array(steps));
    assert_eq!(
        heard,
        vec!["other start", "root start", "other end", "root end"]
    );
}

/// The same notch on a window at 2x (a phone's scale): the box under the pointer hears the end.
#[test]
fn the_end_of_the_gesture_reaches_the_box_on_a_window_at_2x() {
    let mut steps = vec![
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wheel", "x": 40.0, "y": 30.0, "delta_x": 0.0, "delta_y": -120.0 }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    steps.extend(glide_of(30));
    let heard = run_at(192, serde_json::Value::Array(steps));
    assert_eq!(
        heard,
        vec!["box start", "root start", "box end", "root end"]
    );
}

/// The same notch on a window that simulates a phone (the Pixel 8 preset: insets and a phone's
/// surface) at 2x: the box under the pointer hears the end.
#[test]
fn the_end_of_the_gesture_reaches_the_box_on_a_simulated_phone() {
    let mut steps = vec![
        serde_json::json!({ "op": "set_display_preset", "preset": "pixel8" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "dpi_changed", "dpi": 192 }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wheel", "x": 40.0, "y": 100.0, "delta_x": 0.0, "delta_y": -120.0 }),
        serde_json::json!({ "op": "wait_frame" }),
    ];
    steps.extend(glide_of(30));
    let heard = run(serde_json::Value::Array(steps));
    assert_eq!(
        heard,
        vec!["box start", "root start", "box end", "root end"]
    );
}
