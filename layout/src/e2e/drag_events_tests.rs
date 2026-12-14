//! A drag of the primary pointer through the runner: a press on a draggable node, a move past the drag threshold and a release over a drop
//! target are what a window makes of them (a `DragStart` on the source, a `Drag` for each move, a `DragEnter` and a `Drop` on the target and
//! a `DragEnd` on the source), and a press that moves less than the threshold is no drag.
//!
//! This module is a child of the runner: it reads the gesture manager of the finished `Runner`.
//!
//! The page is a source of 120 x 40 px at the corner of the window and a target of the same size 60 px under it.

use std::sync::{Arc, Mutex};

use azul_core::{
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::{AttributeType, Dom},
    events::{EventFilter, HoverEventFilter},
    refany::{OptionRefAny, RefAny},
    styled_dom::StyledDom,
};

use super::{run_e2e_test_keeping_runner, E2eTest};
use crate::callbacks::CallbackInfo;

/// What the nodes of the page heard, one count for each event they listen to.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Heard {
    starts: usize,
    drags: usize,
    ends: usize,
    enters: usize,
    drops: usize,
}

type Counts = Arc<Mutex<Heard>>;

macro_rules! counter {
    ($name:ident, $field:ident) => {
        extern "C" fn $name(mut data: RefAny, _: CallbackInfo) -> Update {
            if let Some(counts) = data.downcast_ref::<Counts>() {
                counts.lock().expect("counts").$field += 1;
            }
            Update::DoNothing
        }
    };
}

counter!(heard_start, starts);
counter!(heard_drag, drags);
counter!(heard_end, ends);
counter!(heard_enter, enters);
counter!(heard_drop, drops);

/// The target takes what is dropped on it.
extern "C" fn accept(_: RefAny, mut info: CallbackInfo) -> Update {
    info.accept_drop();
    Update::DoNothing
}

fn listen(counts: &Counts, event: HoverEventFilter, cb: usize) -> CoreCallbackData {
    CoreCallbackData {
        event: EventFilter::Hover(event),
        callback: CoreCallback { cb, ctx: OptionRefAny::None },
        refany: RefAny::new(counts.clone()),
    }
}

/// The page: a draggable source (with `draggable` false, a plain box) and a drop target under it.
fn page(counts: &Counts, draggable: bool) -> StyledDom {
    let mut source = Dom::create_div()
        .with_css("width: 120px; height: 40px;")
        .with_callbacks(
            vec![
                listen(counts, HoverEventFilter::DragStart, heard_start as usize),
                listen(counts, HoverEventFilter::Drag, heard_drag as usize),
                listen(counts, HoverEventFilter::DragEnd, heard_end as usize),
            ]
            .into(),
        );
    if draggable {
        source = source.with_attribute(AttributeType::Draggable(true));
    }
    let target = Dom::create_div()
        .with_css("width: 120px; height: 40px; margin-top: 60px;")
        .with_callbacks(
            vec![
                listen(counts, HoverEventFilter::DragEnter, heard_enter as usize),
                listen(counts, HoverEventFilter::DragOver, accept as usize),
                listen(counts, HoverEventFilter::Drop, heard_drop as usize),
            ]
            .into(),
        );
    let mut dom = Dom::create_body().with_child(source).with_child(target);
    let (css, _) = azul_css::parser2::new_from_str("* { margin: 0; padding: 0; } body { width: 400px; height: 300px; }");
    StyledDom::create(&mut dom, css)
}

/// Runs a pointer path: a press at its first point, a move to each of the others and the release at the last.
fn drag_along(name: &str, page: StyledDom, path: &[(f32, f32)]) -> super::Runner {
    let mv = |(x, y): (f32, f32)| serde_json::json!({ "op": "mouse_move", "x": x, "y": y });
    let mut steps = vec![
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait_frame" }),
        mv(path[0]),
        serde_json::json!({ "op": "mouse_down", "x": path[0].0, "y": path[0].1 }),
    ];
    for point in &path[1..] {
        steps.push(mv(*point));
        steps.push(serde_json::json!({ "op": "wait_frame" }));
    }
    let last = path[path.len() - 1];
    steps.push(serde_json::json!({ "op": "mouse_up", "x": last.0, "y": last.1 }));
    steps.push(serde_json::json!({ "op": "wait_frame" }));
    steps.push(serde_json::json!({ "op": "wait_frame" }));
    let test: E2eTest = serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": steps,
    }))
    .expect("the scenario literal is a valid E2eTest");
    let (result, runner) = run_e2e_test_keeping_runner(&test, Some(page));
    let failures: Vec<String> = result
        .steps
        .iter()
        .filter(|s| s.status != "pass")
        .map(|s| format!("  step {} `{}`: {}", s.step_index, s.op, s.error.clone().unwrap_or_default()))
        .collect();
    assert!(result.status == "pass" && result.steps_failed == 0, "scenario '{name}' failed:\n{}", failures.join("\n"));
    runner
}

fn heard(counts: &Counts) -> Heard {
    counts.lock().expect("counts").clone()
}

#[test]
fn a_press_a_move_past_the_threshold_and_a_release_over_a_target_are_a_drag_and_a_drop() {
    let counts: Counts = Arc::new(Mutex::new(Heard::default()));
    let runner = drag_along(
        "drag_and_drop",
        page(&counts, true),
        &[(60.0, 20.0), (60.0, 30.0), (60.0, 60.0), (60.0, 110.0), (60.0, 120.0)],
    );
    let heard = heard(&counts);
    assert_eq!(heard.starts, 1, "the moves past the threshold start the drag once: {heard:?}");
    assert!(heard.drags >= 1, "and every move after it is a Drag: {heard:?}");
    assert_eq!(heard.ends, 1, "the release ends it once: {heard:?}");
    assert!(heard.enters >= 1, "the target is entered: {heard:?}");
    assert_eq!(heard.drops, 1, "the release over the target drops there: {heard:?}");
    assert!(!runner.layout_window.gesture_drag_manager.is_dragging(), "no drag is left after the release");
}

#[test]
fn a_move_inside_the_threshold_is_no_drag() {
    let counts: Counts = Arc::new(Mutex::new(Heard::default()));
    let runner = drag_along("no_drag_inside_the_threshold", page(&counts, true), &[(60.0, 20.0), (61.0, 21.0), (62.0, 22.0)]);
    assert_eq!(heard(&counts), Heard::default(), "a press that moves 2 px is a click, not a drag");
    assert!(!runner.layout_window.gesture_drag_manager.is_dragging());
}

#[test]
fn a_press_on_a_node_that_is_not_draggable_starts_no_node_drag() {
    let counts: Counts = Arc::new(Mutex::new(Heard::default()));
    let runner = drag_along(
        "no_node_drag_on_a_plain_box",
        page(&counts, false),
        &[(60.0, 20.0), (60.0, 30.0), (60.0, 60.0), (60.0, 110.0), (60.0, 120.0)],
    );
    let heard = heard(&counts);
    assert_eq!(heard.drops, 0, "nothing is dropped, the box was never dragged: {heard:?}");
    assert_eq!(heard.enters, 0, "and no target is entered: {heard:?}");
    assert!(!runner.layout_window.gesture_drag_manager.is_dragging(), "no drag is left after the release");
}
