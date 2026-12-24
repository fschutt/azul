//! The Runs tab of the Runners section: the runs of AzCI that this computer or one server started, the jobs of the run that is open, the steps of
//! the job and a log. What the window holds of them while it runs, and what its buttons do.
//!
//! The seam is the core crate's (`runs`). A look reads the disk, so it goes to a worker, and one look brings everything the page
//! shows. While the tab is open it looks again by itself: every few seconds while a run goes, slower when none does.

use std::sync::Arc;

use azworkspace_core::{
    admin_model::Id,
    runs::{job_to_show, log_lines, step_to_show, Run, RunStep, RunsBackend, LOG_BYTES, RUNS_SHOWN},
    words::Words,
};

use crate::{
    ws::Ws,
    ws_actions::Effect,
    ws_jobs::{Next, WsJob},
    ws_nav::{Section, View},
};

/// How often the open tab looks by itself, in seconds: while a run goes, and when none does.
const LOOK_GOING_SECS: u64 = 3;
const LOOK_QUIET_SECS: u64 = 20;
/// The same for a server, which is asked over ssh.
const LOOK_SERVER_SECS: u64 = 10;

/// What the buttons of the tab do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RunsAct {
    /// Reads the runs again (the button, and the timer).
    Look,
    /// Opens the run with this code.
    OpenRun(String),
    /// Opens a job of the open run, by its place in the list.
    OpenJob(usize),
    /// Opens a step of the open job, by its place in the list.
    OpenStep(usize),
    /// Back to the list (a phone shows one at a time).
    CloseRun,
    /// Stops the run with this code.
    Stop(String),
    /// The runs of this server; none: of this computer.
    At(Option<Id>),
}

/// What was picked. Nothing picked: the newest run, and in it what the core crate finds worth a look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Picked {
    pub(crate) run: Option<String>,
    pub(crate) job: Option<usize>,
    pub(crate) step: Option<usize>,
}

/// What a look found, for the run, the job and the step it is about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) runs: Vec<Run>,
    /// The code of the run whose job, steps and log follow.
    pub(crate) run: Option<String>,
    pub(crate) job: Option<usize>,
    pub(crate) steps: Vec<RunStep>,
    pub(crate) step: Option<usize>,
    pub(crate) log: String,
    /// Why there is no log.
    pub(crate) log_error: Option<Words>,
}

impl Seen {
    /// The run that is shown.
    pub(crate) fn open(&self) -> Option<&Run> {
        self.runs.iter().find(|r| Some(&r.code) == self.run.as_ref())
    }
}

/// What the window knows of the runs.
#[derive(Clone, Debug, Default)]
pub(crate) struct RunsUi {
    /// The server whose runs are shown; none: the runs of this computer.
    pub(crate) at: Option<Id>,
    pub(crate) picked: Picked,
    pub(crate) seen: Seen,
    /// When the last look ended (seconds since 1970; 0: none was made).
    pub(crate) looked_at: u64,
    /// Why the last look could not be made.
    pub(crate) error: Option<Words>,
    /// A look is on its way. It is no work the window shows: it comes every few seconds.
    pub(crate) looking: bool,
}

/// One piece of work on a worker: maybe a stop, and a look after it.
#[derive(Clone)]
pub(crate) struct Job {
    backend: Arc<dyn RunsBackend>,
    of: Option<Id>,
    picked: Picked,
    stop: Option<String>,
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    /// What it was asked for: an answer about a run that is not open any more is not shown, nor one of another computer.
    of: Option<Id>,
    picked: Picked,
    stopped: Option<(String, Result<(), Words>)>,
    seen: Result<Seen, Words>,
    at: u64,
}

/// One look at what `picked` says.
fn look(backend: &dyn RunsBackend, picked: &Picked) -> Result<Seen, Words> {
    let runs = backend.runs(RUNS_SHOWN).map_err(|e| e.words())?;
    let mut seen = Seen::default();
    let run = picked.run.as_ref().and_then(|code| runs.iter().find(|r| r.code == *code)).or_else(|| runs.first());
    if let Some(run) = run {
        seen.run = Some(run.code.clone());
        // a pick is of the run it was made in
        let same = picked.run.as_ref() == Some(&run.code);
        seen.job = picked.job.filter(|i| same && *i < run.jobs.len()).or_else(|| job_to_show(&run.jobs));
        if let Some(code) = seen.job.and_then(|i| run.jobs[i].code.as_deref()) {
            seen.steps = backend.steps(code).map_err(|e| e.words())?;
            seen.step = picked.step.filter(|i| same && picked.job == seen.job && *i < seen.steps.len()).or_else(|| step_to_show(&seen.steps));
            let of = match seen.step {
                Some(i) => seen.steps[i].code.as_deref(),
                None => Some(code),
            };
            match of.map(|code| backend.log(code, LOG_BYTES)) {
                Some(Ok(text)) => seen.log = log_lines(&text),
                Some(Err(error)) => seen.log_error = Some(error.words()),
                None => {}
            }
        }
    }
    seen.runs = runs;
    Ok(seen)
}

/// Runs `job`. Blocking: a worker calls it.
pub(crate) fn run(job: Job) -> Answer {
    let backend = job.backend.as_ref();
    let stopped = job.stop.map(|code| {
        let result = backend.stop(&code).map_err(|e| e.stop_words());
        (code, result)
    });
    let seen = look(backend, &job.picked);
    Answer { of: job.of, picked: job.picked, stopped, seen, at: azul_appkit::update::unix_now() }
}

/// The look the timer asks for: while the tab is open and nothing else runs.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<RunsAct> {
    if ws.services.sample_dns.is_some() || ws.runs_ui.looking || ws.onboarding_open || ws.section != Section::Runners || ws.view() != View::Runs {
        return None;
    }
    let going = ws.runs_ui.seen.runs.iter().any(|r| r.state.is_going());
    let every = match (going, &ws.runs_ui.at) {
        (true, None) => LOOK_GOING_SECS,
        (true, Some(_)) => LOOK_SERVER_SECS,
        (false, _) => LOOK_QUIET_SECS,
    };
    (now.saturating_sub(ws.runs_ui.looked_at) >= every).then_some(RunsAct::Look)
}

/// The runs that are shown: of the server that was picked while it has azci, else of this computer.
fn backend(ws: &Ws) -> Arc<dyn RunsBackend> {
    match ws.runs_ui.at.as_deref().and_then(|id| crate::ws_ci_server::node_of(ws, id)) {
        Some(node) => ws.services.backends.ci_servers.runs(&node),
        None => ws.services.backends.runs.clone(),
    }
}

fn start(ws: &mut Ws, stop: Option<String>, out: &mut Vec<Effect>) {
    let job = Job { backend: backend(ws), of: ws.runs_ui.at.clone(), picked: ws.runs_ui.picked.clone(), stop };
    ws.runs_ui.looking = true;
    out.push(Effect::Job(Box::new(WsJob::Runs(Box::new(job)))));
}

/// What the buttons of the tab do.
pub(crate) fn reduce(ws: &mut Ws, act: RunsAct, out: &mut Vec<Effect>) {
    match act {
        RunsAct::Look => {}
        RunsAct::At(at) => ws.runs_ui = RunsUi { at, ..RunsUi::default() },
        RunsAct::OpenRun(code) => ws.runs_ui.picked = Picked { run: Some(code), ..Picked::default() },
        RunsAct::OpenJob(index) => {
            let run = ws.runs_ui.seen.run.clone();
            ws.runs_ui.picked = Picked { run, job: Some(index), step: None };
        }
        RunsAct::OpenStep(index) => {
            let seen = &ws.runs_ui.seen;
            ws.runs_ui.picked = Picked { run: seen.run.clone(), job: seen.job, step: Some(index) };
        }
        RunsAct::CloseRun => {
            ws.runs_ui.picked = Picked::default();
            return;
        }
        // the person at this computer started the run: no role in the workspace is asked for, as `azci cancel` asks for none
        RunsAct::Stop(code) => {
            start(ws, Some(code), out);
            return;
        }
    }
    start(ws, None, out);
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    match answer.stopped {
        Some((code, Ok(()))) => ws.notice = Some(Words::new("azworkspace-runs-stopped").arg("code", code)),
        Some((_, Err(words))) => ws.notice = Some(words),
        None => {}
    }
    ws.runs_ui.looking = false;
    ws.runs_ui.looked_at = answer.at;
    match answer.seen {
        // another run was opened while this look was on its way: its own look follows
        Ok(_) | Err(_) if answer.of != ws.runs_ui.at => ws.runs_ui.looked_at = 0,
        Ok(_) if answer.picked != ws.runs_ui.picked => ws.runs_ui.looked_at = 0,
        Ok(seen) => {
            ws.runs_ui.seen = seen;
            ws.runs_ui.error = None;
        }
        Err(words) => ws.runs_ui.error = Some(words),
    }
    Next::default()
}

/// The tab was opened: the timer looks at once. A sample run has no timer that looks, so its look is made here.
pub(crate) fn opened(ws: &mut Ws) {
    ws.runs_ui.looked_at = 0;
    if ws.services.sample_dns.is_some() {
        look_now(ws);
    }
}

/// Opens the tab with the run `code`, which has just begun.
pub(crate) fn open(ws: &mut Ws, code: String) {
    ws.open_view(Section::Runners, View::Runs);
    ws.runs_ui.at = None;
    ws.runs_ui.picked = Picked { run: Some(code), ..Picked::default() };
    opened(ws);
}

/// Opens the tab with the runs of this server.
pub(crate) fn open_server(ws: &mut Ws, server: Id) {
    ws.open_view(Section::Runners, View::Runs);
    ws.runs_ui = RunsUi { at: Some(server), ..RunsUi::default() };
    opened(ws);
}

/// The first look of a sample run and of a scene, made at once: the stand-in answers without waiting.
pub(crate) fn look_now(ws: &mut Ws) {
    let answer = run(Job { backend: backend(ws), of: ws.runs_ui.at.clone(), picked: ws.runs_ui.picked.clone(), stop: None });
    let _next = apply(ws, answer);
}

/// What the state op shows of this tab.
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    let seen = &ws.runs_ui.seen;
    state["runs"] = serde_json::json!({
        "looked": ws.runs_ui.looked_at > 0,
        "count": seen.runs.len(),
        "run": seen.run,
        "job": seen.job,
        "step": seen.step,
        "steps": seen.steps.len(),
        "log_lines": seen.log.lines().count(),
        "error": ws.runs_ui.error.as_ref().map(|w| w.key.clone()),
    });
}

#[cfg(test)]
#[path = "ws_runs_test.rs"]
mod ws_runs_test;
