//! A step that names its target by a selector, a text or an accessible name waits for the target
//! ([`OPS_WAITING_FOR_TARGET`]): the loop turns, frame after frame, until the op finds its node or the
//! step's `timeout_ms` is spent. Driven through the real op dispatch (`run_e2e_test`) on a headless window,
//! where the engine clock moves only with the scenario, so a wait costs engine time and no real sleep.
//!
//! The case behind it: AzCode's file tree comes from a listing a worker thread makes, and the scene of
//! the website picture clicked a row of it right after the drawer opened. On a loaded runner the tree was
//! not built yet, and the click failed with "could not resolve the click target" (the log of the scene
//! `AzCode mobile-1`, 2026-12-16).

use core::sync::atomic::{AtomicBool, Ordering};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use azul_core::{
    callbacks::Update,
    events::CustomE2eOpResult,
    refany::RefAny,
    resources::AppConfig,
    task::{ThreadId, ThreadReceiver},
};
use azul_css::AzString;

use super::{
    background_threads, gave_up_log, limits, parse_debug_event, run_e2e_test, settle_verdict,
    target_wait_plan, targeting, wait_clocks, waits_for_target, DebugEvent, E2eTest, E2eTestResult, Targeting,
    WaitPlan, OPS_WAITING_FOR_TARGET,
};
use crate::{
    callbacks::{CallbackInfo, E2eCommandCallback, E2eCommandCallbackType},
    thread::{Thread, ThreadCallbackType, ThreadReceiveMsg, ThreadSender},
    window::LayoutWindow,
};

/// Run `steps` as one headless scenario on a 400x300 window with one text node, `#label`, that says `0`. A red step
/// does not end the run, so every step's answer is read.
fn run(name: &str, steps: Vec<serde_json::Value>) -> E2eTestResult {
    run_e2e_test(&scenario(name, steps))
}

/// The scenario of [`run`]: the window, then `steps`.
fn scenario(name: &str, steps: Vec<serde_json::Value>) -> E2eTest {
    let mut all = vec![
        serde_json::json!({
            "op": "mount",
            "collapse_whitespace": true,
            "html": ["<div id=\"label\">0</div><button id=\"save-button\">Save</button><button id=\"cancel-button\">Cancel</button>"],
            "css": [
                "#label { width: 100px; height: 40px; font-family: \"Azul Mock Mono\"; }",
                "button { width: 80px; height: 30px; font-family: \"Azul Mock Mono\"; }",
            ],
        }),
        serde_json::json!({ "op": "wait_frame" }),
        serde_json::json!({ "op": "wait", "ms": 100 }),
    ];
    all.extend(steps);
    serde_json::from_value(serde_json::json!({
        "name": name,
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 400, "window_height": 300, "dpi": 96 },
        "steps": all,
    }))
    .expect("the scenario literal is a valid E2eTest")
}

/// The timer that rewrites the text of `#label` every `interval_ms`: "tick 1", "tick 2", ... so a node that says
/// "tick N" appears after N expiries.
fn counting_timer(interval_ms: u64) -> serde_json::Value {
    serde_json::json!({
        "op": "add_timer", "timer_id": 257, "interval_ms": interval_ms, "node_id": 3, "text": "tick",
    })
}

fn step<'a>(result: &'a E2eTestResult, op: &str) -> &'a super::E2eStepResult {
    result
        .steps
        .iter()
        .rev()
        .find(|s| s.op == op)
        .unwrap_or_else(|| panic!("a `{op}` step ran: {result:#?}"))
}

/// A node that is there when the step runs costs no wait: the step has no wait to report.
#[test]
fn a_target_that_is_there_is_found_at_once() {
    let result = run(
        "target_there_at_once",
        vec![serde_json::json!({ "op": "click", "selector": "#save-button" })],
    );
    let click = step(&result, "click");
    assert_eq!(click.status, "pass", "{result:#?}");
    assert!(
        !click.logs.iter().any(|l| l.contains("waiting")),
        "a target that is there costs no wait: {:?}",
        click.logs
    );
}

/// A text that shows up after five turns of a timer is clicked when it does: the click turns the loop until then.
#[test]
fn a_node_that_appears_after_some_frames_is_clicked_when_it_does() {
    let result = run(
        "target_after_frames",
        vec![
            counting_timer(100),
            serde_json::json!({ "op": "click", "text": "tick 5" }),
        ],
    );
    let click = step(&result, "click");
    assert_eq!(click.status, "pass", "{result:#?}");
    assert!(
        click.logs.iter().any(|l| l.contains("found its target after waiting")),
        "the log says it waited: {:?}",
        click.logs
    );
}

/// The ops that find a node by its text wait on it as the click does.
#[test]
fn the_ops_that_name_a_node_by_its_text_wait_for_it_too() {
    for op in ["get_node_layout", "get_node_css_properties", "scroll_into_view", "get_node_accessibility"] {
        let result = run(
            "target_after_frames_by_op",
            vec![counting_timer(100), serde_json::json!({ "op": op, "text": "tick 4" })],
        );
        let answered = step(&result, op);
        assert_eq!(answered.status, "pass", "{op}: {result:#?}");
        assert!(
            answered.logs.iter().any(|l| l.contains("found its target after waiting")),
            "{op}: {:?}",
            answered.logs
        );
    }
}

/// A selector that never matches fails after the time is spent, and the failure says what was waited for, how long,
/// and which ids the document has that come nearest.
#[test]
fn a_node_that_never_comes_fails_after_the_timeout_and_names_the_selector_the_time_and_the_nearest_ids() {
    let result = run(
        "target_never_comes",
        vec![serde_json::json!({ "op": "click", "selector": "#save-buton", "timeout_ms": 600 })],
    );
    let click = step(&result, "click");
    assert_eq!(click.status, "fail", "{result:#?}");
    let error = click.error.clone().unwrap_or_default();
    assert!(error.contains("click: could not resolve the click target"), "the refusal of the op stays: {error}");
    assert!(error.contains("no node matches selector '#save-buton' after waiting 600 ms"), "{error}");
    assert!(error.contains("ms of engine time"), "{error}");
    assert!(error.contains("turn(s) of the loop"), "{error}");
    assert!(
        error.contains("the ids nearest to it in the document: #save-button, #cancel-button"),
        "the nearest id comes first: {error}"
    );
}

/// A text that never shows up is named as a text.
#[test]
fn a_text_that_never_shows_is_named_as_a_text() {
    let result = run(
        "target_text_never_comes",
        vec![serde_json::json!({ "op": "double_click", "text": "Not there", "timeout_ms": 300 })],
    );
    let click = step(&result, "double_click");
    assert_eq!(click.status, "fail", "{result:#?}");
    let error = click.error.clone().unwrap_or_default();
    assert!(error.contains("double_click: could not resolve a target position"), "the refusal of the op stays: {error}");
    assert!(error.contains("no node matches text 'Not there' after waiting 300 ms"), "{error}");
}

/// Without a `timeout_ms` a step waits five seconds.
#[test]
fn a_step_without_a_timeout_waits_five_seconds() {
    let result = run(
        "target_default_timeout",
        vec![serde_json::json!({ "op": "focus_node", "selector": "#nowhere" })],
    );
    let focus = step(&result, "focus_node");
    assert_eq!(focus.status, "fail", "{result:#?}");
    let error = focus.error.clone().unwrap_or_default();
    assert!(
        error.contains(&format!("after waiting {} ms", super::TARGET_WAIT_DEFAULT_MS)),
        "{error}"
    );
    assert_eq!(super::TARGET_WAIT_DEFAULT_MS, 5000);
}

/// The step's own `timeout_ms` replaces the default: a node that shows after seven seconds is missed by the default and
/// found by a step that gives it twelve.
#[test]
fn the_timeout_of_a_step_replaces_the_default() {
    let short = run(
        "target_seven_seconds_default",
        vec![counting_timer(1000), serde_json::json!({ "op": "click", "text": "tick 8" })],
    );
    let click = step(&short, "click");
    assert_eq!(click.status, "fail", "five seconds are not enough for the eighth tick: {short:#?}");

    let long = run(
        "target_seven_seconds_twelve",
        vec![
            counting_timer(1000),
            serde_json::json!({ "op": "click", "text": "tick 8", "timeout_ms": 12000 }),
        ],
    );
    let click = step(&long, "click");
    assert_eq!(click.status, "pass", "twelve seconds are enough: {long:#?}");
}

/// The ops that change the document wait for their selector as the click does, and name it when it never comes.
#[test]
fn the_mutation_ops_wait_for_their_selector() {
    let result = run(
        "target_mutation_ops",
        vec![serde_json::json!({ "op": "delete_node", "selector": "#late", "timeout_ms": 200 })],
    );
    let delete = step(&result, "delete_node");
    assert_eq!(delete.status, "fail", "{result:#?}");
    let error = delete.error.clone().unwrap_or_default();
    assert!(error.contains("delete_node: no node matches '#late'"), "the refusal of the op stays: {error}");
    assert!(error.contains("no node matches selector '#late' after waiting 200 ms"), "{error}");
}

/// A step that says `may_refuse` is answered at once when its target is missing, with the refusal the op gives; a step
/// that names a `timeout_ms` waits.
#[test]
fn a_step_that_may_be_refused_does_not_wait_unless_it_names_a_timeout() {
    let result = run(
        "target_may_refuse",
        vec![
            serde_json::json!({ "op": "click", "selector": "#gone", "may_refuse": true }),
            serde_json::json!({ "op": "click", "selector": "#gone", "may_refuse": true, "timeout_ms": 300 }),
        ],
    );
    let clicks: Vec<&super::E2eStepResult> = result.steps.iter().filter(|s| s.op == "click").collect();
    assert_eq!(clicks.len(), 2, "{result:#?}");
    assert_eq!(clicks[0].status, "pass", "a refusal is an answer: {result:#?}");
    let refused = clicks[0].response.as_ref().and_then(|r| r["refused"].as_str()).unwrap_or_default();
    assert!(refused.contains("could not resolve the click target"), "{refused}");
    assert_eq!(clicks[1].status, "pass", "{result:#?}");
    let refused = clicks[1].response.as_ref().and_then(|r| r["refused"].as_str()).unwrap_or_default();
    assert!(refused.contains("after waiting 300 ms"), "{refused}");
}

/// `timeout_ms` of `0` is no wait: the op answers as it did before.
#[test]
fn a_timeout_of_zero_is_no_wait() {
    let result = run(
        "target_zero_timeout",
        vec![serde_json::json!({ "op": "click", "selector": "#gone", "timeout_ms": 0 })],
    );
    let click = step(&result, "click");
    assert_eq!(click.status, "fail", "{result:#?}");
    let error = click.error.clone().unwrap_or_default();
    assert!(error.contains("could not resolve the click target"), "{error}");
}

/// A selector that is no CSS is the op's to refuse, at once, whatever the timeout.
#[test]
fn a_selector_that_is_no_css_does_not_wait() {
    let result = run(
        "target_bad_selector",
        vec![serde_json::json!({ "op": "delete_node", "selector": "div:nosuchpseudo", "timeout_ms": 20000 })],
    );
    let delete = step(&result, "delete_node");
    assert_eq!(delete.status, "fail", "{result:#?}");
    let error = delete.error.clone().unwrap_or_default();
    assert!(error.contains("not a valid CSS selector"), "{error}");
}

/// A `timeout_ms` past the cap, or one that is no whole number, is refused before the step runs.
#[test]
fn a_timeout_past_the_cap_is_refused() {
    let past = run(
        "target_timeout_past_cap",
        vec![serde_json::json!({ "op": "click", "selector": "#save-button", "timeout_ms": limits::MAX_TARGET_WAIT_MS + 1 })],
    );
    let click = step(&past, "click");
    assert_eq!(click.status, "fail", "{past:#?}");
    let error = click.error.clone().unwrap_or_default();
    assert!(error.contains("over the cap of 60000 ms"), "{error}");

    let words = run(
        "target_timeout_words",
        vec![serde_json::json!({ "op": "click", "selector": "#save-button", "timeout_ms": "soon" })],
    );
    let click = step(&words, "click");
    assert_eq!(click.status, "fail", "{words:#?}");
    let error = click.error.clone().unwrap_or_default();
    assert!(error.contains("not a whole number of milliseconds"), "{error}");

    let at = run(
        "target_timeout_at_cap",
        vec![serde_json::json!({ "op": "click", "selector": "#save-button", "timeout_ms": limits::MAX_TARGET_WAIT_MS })],
    );
    assert_eq!(step(&at, "click").status, "pass", "{at:#?}");
}

/// Every op of the table is an op the runner has, takes the selector under the name the table gives, and the ops of the table are
/// the ones `waits_for_target` names.
#[test]
fn every_op_of_the_table_is_an_op_of_the_runner() {
    assert!(!OPS_WAITING_FOR_TARGET.is_empty());
    for (op, selector_param, _) in OPS_WAITING_FOR_TARGET {
        assert!(waits_for_target(op), "{op}");
        let mut event = serde_json::json!({ "op": op });
        event[*selector_param] = serde_json::json!("#x");
        match parse_debug_event(event) {
            Ok(DebugEvent::CustomOp { .. } | DebugEvent::CallbackApi(_)) => {
                panic!("{op} is no op of the runner: its name falls through to the app's commands")
            }
            Ok(parsed) => {
                let shown = format!("{parsed:?}");
                assert!(
                    shown.contains(&format!("{selector_param}: Some(\"#x\")"))
                        || shown.contains(&format!("{selector_param}: \"#x\"")),
                    "{op} takes no `{selector_param}`: {shown}"
                );
            }
            // An op that needs more fields than the selector: it is an op, and says which field is missing.
            Err(message) => assert!(message.starts_with("missing field"), "{op}: {message}"),
        }
        // The ops with a row of OP_TARGETING take the selector under the name that row gives.
        if let Targeting::SelectorOrId { selector, .. } = targeting(op) {
            assert_eq!(selector, *selector_param, "{op}");
        }
    }
    assert!(!waits_for_target("wait_frame"));
    assert!(!waits_for_target("mount"));
    assert!(!waits_for_target("assert_exists"));
}

/// The `timeout_ms` of a step is the step's: the op it names does not see it as a field of its own.
#[test]
fn the_timeout_is_no_field_of_the_op() {
    let result = run(
        "target_timeout_is_the_steps",
        vec![serde_json::json!({ "op": "get_node_layout", "selector": "#save-button", "timeout_ms": 100 })],
    );
    assert_eq!(step(&result, "get_node_layout").status, "pass", "{result:#?}");
}

// ---- the window's background work ----

/// A worker that keeps running until its gate opens, then says one thing and ends.
extern "C" fn held_worker(mut init: RefAny, mut sender: ThreadSender, _recv: ThreadReceiver) {
    let Some(gate) = init.downcast_ref::<Arc<AtomicBool>>().map(|g| (*g).clone()) else {
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !gate.load(Ordering::SeqCst) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    let _sent = sender.send(ThreadReceiveMsg::Update(Update::DoNothing));
}

fn worker(gate: &Arc<AtomicBool>) -> Thread {
    Thread::create(
        RefAny::new(gate.clone()),
        RefAny::new(()),
        held_worker as ThreadCallbackType,
    )
}

/// A worker the app started, and has not heard from, is background work of the window: `wait_settled` waits for it.
#[test]
fn a_running_worker_is_background_work_of_the_window() {
    let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::default()).expect("a layout window");
    let none = alloc::collections::BTreeSet::new();
    assert!(background_threads(&lw, &none).is_empty(), "a new window has no background work");

    let gate = Arc::new(AtomicBool::new(false));
    let id = ThreadId::unique();
    lw.add_thread(id, worker(&gate));
    assert_eq!(background_threads(&lw, &none), vec![id], "the running worker is waited for");

    let mut resident = alloc::collections::BTreeSet::new();
    resident.insert(id);
    assert!(
        background_threads(&lw, &resident).is_empty(),
        "a worker that outlasted a wait is the window's own and not waited for again"
    );
    gate.store(true, Ordering::SeqCst);
    drop(lw);
}

/// A worker that asks for a tick each frame (a sampler) lives as long as the window: it is no background work.
#[test]
fn a_worker_that_ticks_each_frame_is_no_background_work() {
    let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::default()).expect("a layout window");
    let gate = Arc::new(AtomicBool::new(false));
    lw.add_thread(ThreadId::unique(), worker(&gate).with_frame_ticks(true));
    let none = alloc::collections::BTreeSet::new();
    assert!(background_threads(&lw, &none).is_empty());
    gate.store(true, Ordering::SeqCst);
    drop(lw);
}

/// A worker that idles between its jobs: it reads its receiver for a message, sleeps, and reads again until its gate opens.
extern "C" fn idling_worker(mut init: RefAny, _sender: ThreadSender, mut recv: ThreadReceiver) {
    let Some(gate) = init.downcast_ref::<Arc<AtomicBool>>().map(|g| (*g).clone()) else {
        return;
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let _first = recv.recv();
    while !gate.load(Ordering::SeqCst) && Instant::now() < deadline {
        let _message = recv.recv();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn idle_worker(gate: &Arc<AtomicBool>) -> Thread {
    Thread::create(
        RefAny::new(gate.clone()),
        RefAny::new(()),
        idling_worker as ThreadCallbackType,
    )
}

/// A worker that idles in a loop (a sampler, a decoder, a watcher: it reads its receiver between its jobs) is the window's
/// own and is not waited for, so `wait_settled` does not run to its timeout for it. A job of the same app is still waited for.
#[test]
fn a_worker_that_idles_in_a_loop_is_no_background_work() {
    let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::default()).expect("a layout window");
    let gate = Arc::new(AtomicBool::new(false));
    let idle = ThreadId::unique();
    lw.add_thread(idle, idle_worker(&gate));
    let job = ThreadId::unique();
    lw.add_thread(job, worker(&gate));
    let none = alloc::collections::BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !lw.get_thread(&idle).is_some_and(Thread::listens) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(lw.get_thread(&idle).is_some_and(Thread::listens), "the idle worker reads its receiver");
    assert!(!lw.get_thread(&job).is_some_and(Thread::listens), "a job reads no receiver");
    assert_eq!(
        background_threads(&lw, &none),
        vec![job],
        "the idle worker is the window's own; the job that runs to its end is waited for"
    );
    gate.store(true, Ordering::SeqCst);
    drop(lw);
}

/// A worker that ended with its answer not yet taken is background work although it listened while it ran: the window
/// retires it, and delivers its answer, on its next turn.
#[test]
fn a_worker_that_ended_with_its_answer_not_yet_taken_is_background_work() {
    let mut lw = LayoutWindow::new(rust_fontconfig::FcFontCache::default()).expect("a layout window");
    let gate = Arc::new(AtomicBool::new(true));
    let id = ThreadId::unique();
    lw.add_thread(id, idle_worker(&gate));
    let none = alloc::collections::BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !lw.get_thread(&id).is_some_and(Thread::has_ended) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(lw.get_thread(&id).is_some_and(Thread::has_ended), "the worker ended");
    assert_eq!(background_threads(&lw, &none), vec![id]);
}

/// A waiter of the debug server waits for the workers, and at its deadline lets a long-lived one go.
#[test]
fn a_settle_waiter_waits_for_the_background_work_and_lets_a_long_lived_worker_go_at_its_deadline() {
    let start = Instant::now();
    let deadline = start + Duration::from_millis(100);
    assert_eq!(
        settle_verdict(None, 2, start, deadline),
        None,
        "two workers are still to answer: the window is not at rest"
    );
    assert_eq!(
        settle_verdict(None, 2, deadline, deadline),
        Some(Ok(())),
        "a worker that outlasts the wait is the window's own, not a failure"
    );
    let late = settle_verdict(Some("1 CSS transition"), 2, deadline, deadline);
    assert!(matches!(late, Some(Err(_))), "a window that still moves fails at the deadline: {late:?}");
}

// ---- what the wait does at each turn ----

/// A run on the engine clock moves it a tenth of a second a turn and never past the limit; a run on the wall clock lets time pass.
#[test]
fn a_wait_advances_the_engine_clock_in_tenths_of_a_second_and_never_past_its_limit() {
    assert_eq!(target_wait_plan(false, 0, 0, 5000, 0), WaitPlan::AdvanceEngine(100));
    assert_eq!(target_wait_plan(false, 4950, 3, 5000, 0), WaitPlan::AdvanceEngine(50));
    assert_eq!(target_wait_plan(false, 4999, 3, 5000, 0), WaitPlan::AdvanceEngine(1));
    assert_eq!(target_wait_plan(true, 0, 0, 5000, 0), WaitPlan::LetTimePass);
    assert_eq!(target_wait_plan(true, 4999, 4999, 5000, 3), WaitPlan::LetTimePass);
}

/// A wait ends when its time is spent: at once on the engine clock with no worker running, on the wall clock for a run on it,
/// and for a run on the engine clock with workers running, only when the wall clock has spent the same time.
#[test]
fn a_wait_ends_when_its_time_is_spent_and_the_workers_have_had_the_same_time() {
    assert_eq!(target_wait_plan(false, 5000, 3, 5000, 0), WaitPlan::GiveUp);
    assert_eq!(target_wait_plan(true, 5000, 5000, 5000, 0), WaitPlan::GiveUp);
    assert_eq!(target_wait_plan(true, 5000, 5000, 5000, 4), WaitPlan::GiveUp, "a run on the wall clock needs no second clock");
    assert_eq!(
        target_wait_plan(false, 5000, 3, 5000, 2),
        WaitPlan::AwaitWorkers,
        "the engine time is spent but a worker still runs and the wall clock has not spent the time"
    );
    assert_eq!(target_wait_plan(false, 5000, 4999, 5000, 2), WaitPlan::AwaitWorkers);
    assert_eq!(target_wait_plan(false, 5000, 5000, 5000, 2), WaitPlan::GiveUp);
    assert_eq!(target_wait_plan(false, 5000, 9000, 5000, 2), WaitPlan::GiveUp);
}

/// The clocks of a wait are named in the words of the run: the wall clock alone, or the engine time and then the wall clock.
#[test]
fn the_clocks_of_a_wait_are_named_by_the_run() {
    assert_eq!(wait_clocks(true, 1234, 0), "1234 ms of real time");
    assert_eq!(wait_clocks(false, 3, 2000), "2000 ms of engine time, 3 ms of real time");
}

/// The log of a step whose op ran after its wait gave up names the op and keeps the note of the wait.
#[test]
fn the_log_of_a_step_that_ran_after_its_wait_gave_up_keeps_the_note() {
    let log = gave_up_log("click", "no node matches selector '#a' after waiting 5000 ms");
    assert!(log.starts_with("click ran after its wait for the target ended: "), "{log}");
    assert!(log.ends_with("no node matches selector '#a' after waiting 5000 ms"), "{log}");
}

// ---- steps that name their target in a way the op refuses ----

/// A step that names its target in two ways is refused at once by the op, with the op's words and no wait.
#[test]
fn a_step_that_names_its_target_twice_is_refused_at_once() {
    let result = run(
        "target_named_twice",
        vec![
            serde_json::json!({ "op": "delete_node", "selector": "#late", "node_id": 1, "timeout_ms": 20000 }),
            serde_json::json!({ "op": "mouse_move", "selector": "#late", "x": 5, "y": 5, "timeout_ms": 20000 }),
        ],
    );
    let delete = step(&result, "delete_node");
    assert_eq!(delete.status, "fail", "{result:#?}");
    let error = delete.error.clone().unwrap_or_default();
    assert!(error.contains("give exactly one of `selector` / `node_id`"), "{error}");
    assert!(!error.contains("after waiting"), "no wait for an op that refuses at once: {error}");
    let moved = step(&result, "mouse_move");
    assert_eq!(moved.status, "fail", "{result:#?}");
    let error = moved.error.clone().unwrap_or_default();
    assert!(error.contains("give either a `selector` or `x` + `y`, not both"), "{error}");
    assert!(!error.contains("after waiting"), "{error}");
}

/// A document that does not exist is waited on like a node that is not there yet (a popup opens it later), and the failure
/// says it is the document that is missing.
#[test]
fn a_document_that_does_not_exist_is_named_when_the_wait_ends() {
    let result = run(
        "target_no_document",
        vec![serde_json::json!({ "op": "delete_node", "selector": "#late", "dom_id": 7, "timeout_ms": 200 })],
    );
    let delete = step(&result, "delete_node");
    assert_eq!(delete.status, "fail", "{result:#?}");
    let error = delete.error.clone().unwrap_or_default();
    assert!(
        error.contains("no node matches selector '#late' (the window has no document 7) after waiting 200 ms"),
        "{error}"
    );
}

/// `timeout_ms` of `null` is as no `timeout_ms`: the step waits the default.
#[test]
fn a_null_timeout_is_the_default_timeout() {
    let result = run(
        "target_null_timeout",
        vec![serde_json::json!({ "op": "focus_node", "selector": "#nowhere", "timeout_ms": null })],
    );
    let focus = step(&result, "focus_node");
    assert_eq!(focus.status, "fail", "{result:#?}");
    let error = focus.error.clone().unwrap_or_default();
    assert!(error.contains("after waiting 5000 ms"), "{error}");
}

// ---- background workers in a run on the engine clock ----

/// The answer of a test command.
fn answer(json: serde_json::Value) -> CustomE2eOpResult {
    CustomE2eOpResult {
        handled: true,
        json: AzString::from(json.to_string()),
    }
}

/// Opens the gate: the worker says its one thing and ends.
extern "C" fn release_worker(mut data: RefAny, _info: CallbackInfo, _name: AzString, _args: AzString) -> CustomE2eOpResult {
    let Some(gate) = data.downcast_ref::<Arc<AtomicBool>>().map(|g| (*g).clone()) else {
        return answer(serde_json::json!({ "success": false, "error": "the app data holds no gate" }));
    };
    gate.store(true, Ordering::SeqCst);
    answer(serde_json::json!({ "success": true }))
}

/// Run `steps` like [`run`], in a window that has a worker from its start: a thread that runs until its gate opens, as one an app
/// started with `CallbackInfo::add_thread` (the headless runner takes no `AddThread` from a command, so the window is given the
/// worker). The last step is the command `release_worker`, which opens the gate, so the window closes without waiting for it.
fn run_with_worker(name: &str, steps: Vec<serde_json::Value>) -> E2eTestResult {
    let mut config = AppConfig::create();
    let definition = azul_core::json::Json::parse(
        &serde_json::json!({ "name": "release_worker", "summary": "the release_worker test command" }).to_string(),
    )
    .expect("a valid op definition");
    let release: E2eCommandCallbackType = release_worker;
    config.add_e2e_command(
        AzString::from("release_worker".to_string()),
        definition,
        E2eCommandCallback::create(release).to_core(),
    );
    let gate = Arc::new(AtomicBool::new(false));
    let mut all = steps;
    all.push(serde_json::json!({ "op": "release_worker" }));
    let test = scenario(name, all);
    let workers = vec![(ThreadId::unique(), worker(&gate))];
    let result = super::runner::run_e2e_test_with_workers(&test, RefAny::new(gate.clone()), &config, workers);
    gate.store(true, Ordering::SeqCst);
    result
}

/// How many turns of the loop a failed wait says it took.
fn turns_of(error: &str) -> u64 {
    let before = error.split(" turn(s) of the loop").next().unwrap_or_default();
    before
        .rsplit(", ")
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("the failure names its turns: {error}"))
}

/// A wait that goes on by the wall clock for a worker rests between its turns: a spent engine clock with a running worker is no
/// reason for the loop to turn as fast as it can, which takes the processor from the worker it waits for. The same wait gives up
/// when the wall clock has spent the time, names the worker, and takes the worker as the window's own: the next failing wait
/// has no worker to wait for.
#[test]
fn a_wait_for_a_worker_rests_between_turns_and_lets_the_worker_go_when_it_gives_up() {
    let result = run_with_worker(
        "target_waits_for_a_worker",
        vec![
            serde_json::json!({ "op": "click", "selector": "#none", "timeout_ms": 300 }),
            serde_json::json!({ "op": "click", "selector": "#none-too", "timeout_ms": 300 }),
        ],
    );
    let clicks: Vec<&super::E2eStepResult> = result.steps.iter().filter(|s| s.op == "click").collect();
    assert_eq!(clicks.len(), 2, "{result:#?}");
    let first = clicks[0];
    assert_eq!(first.status, "fail", "{result:#?}");
    let error = first.error.clone().unwrap_or_default();
    assert!(error.contains("no node matches selector '#none' after waiting 300 ms"), "{error}");
    assert!(error.contains("1 background thread(s) still running"), "{error}");
    assert!(
        first.duration_ms >= 300,
        "the duration of a step that waited covers the whole wait: {} ms",
        first.duration_ms
    );
    // 3 turns of engine time, and then one turn per rest of the loop, as many as 300 ms hold at most: both bounds are one-sided (a wait
    // for a worker cannot end before its time, a rest cannot be shorter than its nap), so a slow or busy machine does not break them.
    let turns = turns_of(&error);
    assert!((3..=3 + 300 / super::WORKER_WAIT_NAP_MS + 1).contains(&turns), "{turns} turns: {error}");

    let second = clicks[1];
    assert_eq!(second.status, "fail", "{result:#?}");
    let error = second.error.clone().unwrap_or_default();
    assert!(error.contains("no node matches selector '#none-too' after waiting 300 ms"), "{error}");
    assert!(!error.contains("background thread"), "the worker is the window's own after the first wait: {error}");
    // No worker to wait for: the wait is the three turns of engine time and ends, whatever the load of the machine.
    assert_eq!(turns_of(&error), 3, "no wait on the wall clock for a worker that was let go: {error}");
}

/// `wait_settled` waits for the worker on the wall clock for its whole `timeout_ms`, names it, and lets it go: the wait of a step
/// that follows has no worker to wait for.
#[test]
fn wait_settled_lets_a_worker_go_that_outlasts_it() {
    let result = run_with_worker(
        "settled_waits_for_a_worker",
        vec![
            serde_json::json!({ "op": "wait_settled", "timeout_ms": 300 }),
            serde_json::json!({ "op": "click", "selector": "#none", "timeout_ms": 100 }),
        ],
    );
    let settled = step(&result, "wait_settled");
    assert_eq!(settled.status, "pass", "{result:#?}");
    assert!(
        settled.logs.iter().any(|l| l.contains("1 background thread(s) were still running")),
        "{:?}",
        settled.logs
    );
    assert!(settled.duration_ms >= 300, "{} ms", settled.duration_ms);
    let click = step(&result, "click");
    let error = click.error.clone().unwrap_or_default();
    assert!(error.contains("after waiting 100 ms"), "{error}");
    assert!(!error.contains("background thread"), "{error}");
}

/// The duration of a step that waited is the whole wait, not the last turn of it.
#[test]
fn the_duration_of_a_step_that_waited_is_the_whole_wait() {
    let result = run_with_worker(
        "target_duration_of_a_wait",
        vec![serde_json::json!({ "op": "wait_settled", "timeout_ms": 250 })],
    );
    let settled = step(&result, "wait_settled");
    assert!(settled.duration_ms >= 250, "{} ms: {result:#?}", settled.duration_ms);
}

/// The found-note of a step that waited in a run on the engine clock says engine time, not the few real milliseconds it took.
#[test]
fn the_note_of_a_wait_that_found_its_target_names_the_engine_time() {
    let result = run(
        "target_found_note_clocks",
        vec![counting_timer(100), serde_json::json!({ "op": "click", "text": "tick 5" })],
    );
    let click = step(&result, "click");
    assert_eq!(click.status, "pass", "{result:#?}");
    assert!(
        click.logs.iter().any(|l| l.contains("found its target after waiting") && l.contains("ms of engine time")),
        "{:?}",
        click.logs
    );
}
