//! `in_window`: the steps are handed to the window they name, and what that window makes of them is the step's own answer.
//! The other window is played here: each test owns its hub.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{
    in_window::{steps_inside, InWindowRun, InWindowTurn},
    DebugEvent, DebugHub, DebugRequest, DebugResponseData, E2eResultsResponse, E2eStep, E2eStepResult, E2eTestResult,
    ResponseData,
};

const BOX: &str = "azul-transient";

fn started(params: Value, now: Instant) -> InWindowRun {
    InWindowRun::read(&params, "scene", now).expect("the step can be read")
}

fn two_steps(closes: bool) -> Value {
    json!({
        "window_id": BOX,
        "closes": closes,
        "timeout_ms": 1000,
        "steps": [{ "op": "get_state" }, { "op": "click", "text": "Cancel" }],
    })
}

/// The ops of the run a window was given.
fn ops_of(request: &DebugRequest) -> Vec<String> {
    match &request.event {
        DebugEvent::RunE2eTests { tests, .. } => {
            tests.iter().flat_map(|test| &test.steps).map(|step| step.op.clone()).collect()
        }
        other => panic!("a run, not {other:?}"),
    }
}

/// The window answers the run it was given: every step passes, or the last one fails with `error`.
fn answer(request: &DebugRequest, error: Option<&str>) {
    let ops = ops_of(request);
    let last = ops.len() - 1;
    let steps: Vec<E2eStepResult> = ops
        .iter()
        .enumerate()
        .map(|(step_index, op)| {
            let error = error.filter(|_| step_index == last).map(str::to_string);
            E2eStepResult {
                step_index,
                op: op.clone(),
                status: if error.is_some() { "fail" } else { "pass" }.to_string(),
                duration_ms: 0,
                logs: Vec::new(),
                screenshot: None,
                error,
                response: Some(json!({ "of": op })),
            }
        })
        .collect();
    let result = E2eTestResult {
        name: "run".to_string(),
        status: if error.is_some() { "fail" } else { "pass" }.to_string(),
        skip_reason: None,
        duration_ms: 0,
        step_count: steps.len(),
        steps_passed: 0,
        steps_failed: 0,
        steps,
        final_screenshot: None,
    };
    let data = Some(ResponseData::E2eResults(E2eResultsResponse { results: vec![result] }));
    request.response_tx.send(DebugResponseData::Ok { window_state: None, data }).expect("the scene waits for it");
}

fn one_request(hub: &DebugHub, slot: u64) -> DebugRequest {
    let mut requests = hub.take_forwarded_requests(slot);
    assert_eq!(requests.len(), 1, "one run at a time");
    requests.remove(0)
}

fn error_of(turn: InWindowTurn) -> String {
    match turn {
        InWindowTurn::Over(Err(why)) => why,
        other => panic!("the step fails, not {other:?}"),
    }
}

#[test]
fn the_steps_run_in_the_window_once_it_is_open() {
    let (hub, now) = (DebugHub::new(), Instant::now());
    let _scene = hub.register_window("main");
    let mut run = started(two_steps(false), now);
    assert_eq!(run.turn(&hub, now), InWindowTurn::WaitsForTheWindow, "the box is not open yet");

    let slot = hub.register_window(BOX);
    assert_eq!(run.turn(&hub, now), InWindowTurn::WaitsForTheWindow, "it has not looked yet");
    let request = one_request(&hub, slot);
    assert_eq!(ops_of(&request), ["get_state", "click"]);
    assert_eq!(run.turn(&hub, now), InWindowTurn::WaitsForItsSteps);
    answer(&request, None);
    match run.turn(&hub, now) {
        InWindowTurn::Over(Ok(pass)) => {
            assert_eq!(pass.log, "2 step(s) ran in azul-transient");
            assert_eq!(pass.response, Some(json!({ "of": "click" })), "the last step's answer");
        }
        other => panic!("the step passes, not {other:?}"),
    }
}

#[test]
fn a_step_that_fails_there_fails_here_by_its_number_and_name() {
    let (hub, now) = (DebugHub::new(), Instant::now());
    let slot = hub.register_window(BOX);
    let mut run = started(two_steps(false), now);
    let _waits = run.turn(&hub, now);
    answer(&one_request(&hub, slot), Some("no node says Cancel"));
    let why = error_of(run.turn(&hub, now));
    assert_eq!(why, "in_window azul-transient: step 1 (click): no node says Cancel");
}

/// The step that closes the window is a run of its own: the window takes it along, and no step after it is lost.
#[test]
fn a_window_that_closes_with_its_last_step_is_what_closes_asks_for() {
    let (hub, now) = (DebugHub::new(), Instant::now());
    let slot = hub.register_window(BOX);
    let mut run = started(two_steps(true), now);
    let _waits = run.turn(&hub, now);
    let first = one_request(&hub, slot);
    assert_eq!(ops_of(&first), ["get_state"]);
    answer(&first, None);
    let _waits = run.turn(&hub, now);
    let last = one_request(&hub, slot);
    assert_eq!(ops_of(&last), ["click"]);
    drop(last);
    hub.unregister_window(slot);
    match run.turn(&hub, now) {
        InWindowTurn::Over(Ok(pass)) => assert_eq!(pass.log, "2 step(s) ran in azul-transient, which closed"),
        other => panic!("the step passes, not {other:?}"),
    }
}

/// The last step may answer before its window goes.
#[test]
fn a_window_that_answers_first_is_waited_for_until_it_closes() {
    let (hub, now) = (DebugHub::new(), Instant::now());
    let slot = hub.register_window(BOX);
    let mut step = two_steps(true);
    step["steps"] = json!([{ "op": "click", "text": "Cancel" }]);
    let mut run = started(step.clone(), now);
    let _waits = run.turn(&hub, now);
    answer(&one_request(&hub, slot), None);
    assert_eq!(run.turn(&hub, now), InWindowTurn::WaitsForTheWindow);
    let why = error_of(run.turn(&hub, now + Duration::from_millis(1000)));
    assert_eq!(why, "in_window azul-transient: it is still open 1000 ms after its last step");

    let mut run = started(step, now);
    let _waits = run.turn(&hub, now);
    answer(&one_request(&hub, slot), None);
    let _waits = run.turn(&hub, now);
    hub.unregister_window(slot);
    assert!(matches!(run.turn(&hub, now), InWindowTurn::Over(Ok(_))));
}

#[test]
fn a_window_that_closes_too_early_fails_the_step() {
    let (hub, now) = (DebugHub::new(), Instant::now());
    for (closes, says) in [(true, "before its last step"), (false, "during its steps")] {
        let slot = hub.register_window(BOX);
        let mut run = started(two_steps(closes), now);
        let _waits = run.turn(&hub, now);
        drop(one_request(&hub, slot));
        hub.unregister_window(slot);
        let why = error_of(run.turn(&hub, now));
        assert!(why.contains(says), "{why}");
    }
}

#[test]
fn a_window_that_never_opens_fails_the_step_and_the_open_ones_are_named() {
    let (hub, now) = (DebugHub::new(), Instant::now());
    let _scene = hub.register_window("main");
    let mut run = started(two_steps(false), now);
    assert_eq!(run.turn(&hub, now + Duration::from_millis(999)), InWindowTurn::WaitsForTheWindow);
    let why = error_of(run.turn(&hub, now + Duration::from_millis(1000)));
    assert_eq!(why, "in_window azul-transient: no window has this id after 1000 ms (open: [\"main\"])");
}

#[test]
fn a_step_that_cannot_be_read_says_what_is_wrong() {
    let now = Instant::now();
    let steps = json!([{ "op": "click" }]);
    let cases = [
        (json!({ "steps": steps }), "needs `window_id`"),
        (json!({ "window_id": BOX }), "needs `steps`"),
        (json!({ "window_id": BOX, "steps": [] }), "`steps` is empty"),
        (json!({ "window_id": BOX, "steps": [{ "text": "Cancel" }] }), "missing field `op`"),
        (json!({ "window_id": BOX, "steps": steps, "closes": "yes" }), "neither true nor false"),
        (json!({ "window_id": BOX, "steps": steps, "timeout_ms": -1 }), "not a whole number"),
        (json!({ "window": BOX, "steps": steps }), "unknown parameter 'window'"),
    ];
    for (params, says) in cases {
        match InWindowRun::read(&params, "scene", now) {
            Ok(_) => panic!("{params} was read"),
            Err(why) => assert!(why.contains(says), "{params}: {why}"),
        }
    }
}

/// The clock and the budget of a run count the steps in other windows too.
#[test]
fn the_steps_inside_are_found() {
    let step = |op: &str, params: Value| E2eStep {
        op: op.to_string(),
        screenshot: false,
        may_refuse: false,
        repeat: None,
        frame_each: false,
        params,
    };
    let inside = steps_inside(&step("in_window", two_steps(false)));
    assert_eq!(inside.iter().map(|step| step.op.as_str()).collect::<Vec<_>>(), ["get_state", "click"]);
    assert!(steps_inside(&step("click", two_steps(false))).is_empty(), "of `in_window` alone");
}
