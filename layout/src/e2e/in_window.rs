//! `in_window`: steps of a scene that run in another window of the app (a message box, a drop-down list, a second editor).
//!
//! ```json
//! { "op": "in_window", "window_id": "azul-transient", "closes": true, "steps": [
//!     { "op": "assert_text", "selector": ".question", "expected": "Open it?" },
//!     { "op": "click", "text": "Cancel" }
//! ] }
//! ```
//!
//! A scene runs in the window it started in, and its `click` lands there. Every other window has a debug timer of its own,
//! which serves what names it, so the step hands its steps over as a run of that window and waits for the answer: each op
//! works there as it does in the scene. `list_windows` names the windows; one that is not open yet is waited for.
//!
//! `closes` says that the last step closes the window. Without it a window that closes fails the step, and with it one that
//! stays open does. The last step is a run of its own then: a window that closes takes its run with it, and a step after the
//! one that closed it would be skipped without a word.

use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use serde_json::Value;

use super::{
    e2e_run_budget, reject_unknown_params, DebugEvent, DebugHub, DebugRequest, DebugResponseData, E2eStep, E2eTest,
    ResponseData, TargetHints,
};

/// How long the window may take to open, and to close after its last step, for a step that does not say (`timeout_ms`).
const DEFAULT_TIMEOUT_MS: u64 = 5_000;

/// What the steps leave of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowAfter {
    StaysOpen,
    Closes,
}

/// Where an `in_window` step stands.
enum Stage {
    /// No window has the id yet.
    Opens,
    /// The window under `slot` has a run of `steps` steps.
    Runs { slot: u64, steps: usize, answer: Receiver<DebugResponseData> },
    /// The last step is over, and the window is still there.
    Closes { slot: u64 },
}

/// An `in_window` step in progress.
pub(super) struct InWindowRun {
    window_id: String,
    after: WindowAfter,
    timeout: Duration,
    /// How long all the steps together may take.
    budget: Duration,
    /// The runs that were not handed over yet.
    left: VecDeque<E2eTest>,
    /// How many steps the runs before the one in hand had.
    done: usize,
    /// What the last step answered.
    response: Option<Value>,
    stage: Stage,
    /// When the stage began.
    since: Instant,
    /// When the step began.
    pub(super) began: Instant,
}

/// What a step that is over says.
#[derive(Debug, PartialEq)]
pub(super) struct InWindowPass {
    pub(super) log: String,
    /// The answer of the last step.
    pub(super) response: Option<Value>,
}

/// What a turn of an `in_window` step comes to.
#[derive(Debug, PartialEq)]
pub(super) enum InWindowTurn {
    /// The window has to open, to look at its steps or to close: its timers need the clock to move.
    WaitsForTheWindow,
    /// The window runs its steps, which move the clock themselves.
    WaitsForItsSteps,
    Over(Result<InWindowPass, String>),
}

/// The next thing a turn does.
enum Next {
    HandOver { slot: u64 },
    Become(Stage),
    Return(InWindowTurn),
}

/// The steps inside an `in_window` step; none of another op, and none when they cannot be read ([`InWindowRun::read`] says
/// why).
pub(super) fn steps_inside(step: &E2eStep) -> Vec<E2eStep> {
    if step.op != "in_window" {
        return Vec::new();
    }
    read_steps(&step.params, "").map_or_else(|_unreadable| Vec::new(), |test| test.steps)
}

/// The `steps` of the step, as a test, so that `repeat` and the caps count as in a scene.
fn read_steps(params: &Value, name: &str) -> Result<E2eTest, String> {
    let steps = params.get("steps").ok_or("in_window: needs `steps`, what to do in that window")?;
    serde_json::from_value(serde_json::json!({ "name": name, "steps": steps }))
        .map_err(|error| format!("in_window: steps: {error}"))
}

impl InWindowRun {
    /// Reads the step's params, for the scene `scene`.
    pub(super) fn read(params: &Value, scene: &str, now: Instant) -> Result<Self, String> {
        if let Some(bad) = reject_unknown_params("in_window", params, &["window_id", "steps", "closes", "timeout_ms"]) {
            return Err(bad.message);
        }
        let window_id = params
            .get("window_id")
            .and_then(Value::as_str)
            .ok_or("in_window: needs `window_id`, the window's id as `list_windows` gives it")?
            .to_string();
        let after = match params.get("closes") {
            None | Some(Value::Bool(false)) => WindowAfter::StaysOpen,
            Some(Value::Bool(true)) => WindowAfter::Closes,
            Some(other) => return Err(format!("in_window: closes is {other}, which is neither true nor false")),
        };
        let timeout_ms = match params.get("timeout_ms") {
            None => DEFAULT_TIMEOUT_MS,
            Some(value) => value
                .as_u64()
                .ok_or_else(|| format!("in_window: timeout_ms is {value}, which is not a whole number of milliseconds"))?,
        };
        let mut test = read_steps(params, &format!("{scene} in {window_id}"))?;
        let budget = e2e_run_budget(std::slice::from_ref(&test));
        let last = match after {
            WindowAfter::StaysOpen => None,
            WindowAfter::Closes => test.steps.pop(),
        };
        let mut left = VecDeque::new();
        if let Some(last) = last {
            left.push_back(E2eTest { steps: vec![last], ..test.clone() });
        }
        if !test.steps.is_empty() {
            left.push_front(test);
        }
        if left.is_empty() {
            return Err("in_window: `steps` is empty".to_string());
        }
        Ok(Self {
            window_id,
            after,
            timeout: Duration::from_millis(timeout_ms),
            budget,
            left,
            done: 0,
            response: None,
            stage: Stage::Opens,
            since: now,
            began: now,
        })
    }

    /// Goes as far as it can without waiting.
    pub(super) fn turn(&mut self, hub: &DebugHub, now: Instant) -> InWindowTurn {
        loop {
            let stage = match self.next(hub, now) {
                Next::Return(turn) => return turn,
                Next::Become(stage) => stage,
                Next::HandOver { slot } => match self.left.pop_front() {
                    Some(run) => self.hand_over(hub, slot, run),
                    None => return self.over(),
                },
            };
            self.stage = stage;
            self.since = now;
        }
    }

    fn next(&mut self, hub: &DebugHub, now: Instant) -> Next {
        let fail = |why: String| Next::Return(InWindowTurn::Over(Err(format!("in_window {}: {why}", self.window_id))));
        let waited = now.saturating_duration_since(self.since);
        let windows = hub.registered_windows();
        match &self.stage {
            Stage::Opens => match windows.iter().find(|(_, id)| *id == self.window_id) {
                Some((slot, _)) => Next::HandOver { slot: *slot },
                None if waited < self.timeout => Next::Return(InWindowTurn::WaitsForTheWindow),
                None => {
                    let open: Vec<&str> = windows.iter().map(|(_, id)| id.as_str()).collect();
                    fail(format!("no window has this id after {} ms (open: {open:?})", waited.as_millis()))
                }
            },
            Stage::Runs { slot, steps, answer } => {
                let (slot, steps) = (*slot, *steps);
                match answer.try_recv().map(DebugResponseData::into_ready) {
                    Err(TryRecvError::Empty) if waited >= self.budget => {
                        fail(format!("its steps gave no answer in {} ms", waited.as_millis()))
                    }
                    Err(TryRecvError::Empty) if hub.has_forwarded_requests(slot) => {
                        Next::Return(InWindowTurn::WaitsForTheWindow)
                    }
                    Err(TryRecvError::Empty) => Next::Return(InWindowTurn::WaitsForItsSteps),
                    Err(TryRecvError::Disconnected) => match (self.after, self.left.is_empty()) {
                        (WindowAfter::Closes, true) => {
                            self.done += steps;
                            self.response = None;
                            Next::Return(self.over())
                        }
                        (WindowAfter::Closes, false) => fail("it closed before its last step".to_string()),
                        (WindowAfter::StaysOpen, _) => {
                            fail("it closed during its steps; is that right, the step says `\"closes\": true`".to_string())
                        }
                    },
                    Ok(DebugResponseData::Err(why)) => fail(why),
                    Ok(DebugResponseData::Ok { data: Some(ResponseData::E2eResults(answer)), .. }) => {
                        let results = answer.results.into_iter().flat_map(|result| result.steps);
                        let mut last = None;
                        for step in results {
                            if step.status == "fail" {
                                let why = step.error.unwrap_or_default();
                                return fail(format!("step {} ({}): {why}", self.done + step.step_index, step.op));
                            }
                            last = step.response;
                        }
                        self.done += steps;
                        self.response = last;
                        match (self.left.is_empty(), self.after) {
                            (false, _) => Next::HandOver { slot },
                            (true, WindowAfter::StaysOpen) => Next::Return(self.over()),
                            (true, WindowAfter::Closes) => Next::Become(Stage::Closes { slot }),
                        }
                    }
                    Ok(DebugResponseData::Ok { .. } | DebugResponseData::PendingScreenshot(_)) => {
                        fail("its answer was not that of a run".to_string())
                    }
                }
            }
            Stage::Closes { slot } => {
                if !windows.iter().any(|(open, _)| open == slot) {
                    Next::Return(self.over())
                } else if waited < self.timeout {
                    Next::Return(InWindowTurn::WaitsForTheWindow)
                } else {
                    fail(format!("it is still open {} ms after its last step", waited.as_millis()))
                }
            }
        }
    }

    /// The window under `slot` gets `run`.
    fn hand_over(&self, hub: &DebugHub, slot: u64, run: E2eTest) -> Stage {
        let steps = run.steps.len();
        let (response_tx, answer) = mpsc::channel();
        hub.forward_request(
            slot,
            DebugRequest {
                request_id: hub.mint_request_id(),
                event: DebugEvent::RunE2eTests { tests: vec![run], snapshots: None, frozen_clock: false },
                asked_by: super::reach::AskedBy::Test,
                window_id: Some(self.window_id.clone()),
                wait_for_render: false,
                dom_id: None,
                hints: TargetHints::default(),
                response_tx,
                answered: std::sync::Mutex::new(None),
            },
        );
        Stage::Runs { slot, steps, answer }
    }

    fn over(&mut self) -> InWindowTurn {
        let closed = match self.after {
            WindowAfter::StaysOpen => "",
            WindowAfter::Closes => ", which closed",
        };
        InWindowTurn::Over(Ok(InWindowPass {
            log: format!("{} step(s) ran in {}{closed}", self.done, self.window_id),
            response: self.response.take(),
        }))
    }
}
