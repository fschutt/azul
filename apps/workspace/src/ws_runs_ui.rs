//! The Runs tab of the Runners section, drawn: the runs on the left, the jobs of the open run beside them, and the steps and the
//! log of the open job. On a phone the list is the page, and an open run takes its place with a way back.
//!
//! Every text of a run comes from a job, so it is shown as text and never read as anything else. A state is a mark and a word.

use azul::prelude::*;
use azul_appkit::{
    commands::Choice,
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::runs::{clock, Run, RunJob, RunState, RunStep};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_groups_ui::PICKED,
    ws_look::{self, ago_seconds, button, card, code_block, controls, dot, frame_page, grey_dot, heading, muted, plain, pressable},
    ws_runs::RunsAct,
    Manager,
};

const ROW: &str = "gap: 10px; align-items: center; padding: 7px 10px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;";
const ONE_LINE: &str = "white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0px;";

fn act(a: RunsAct) -> Act {
    Act::Runs(a)
}

/// The mark of a state.
fn mark(state: RunState) -> Dom {
    state.level().map_or_else(grey_dot, dot)
}

fn word(state: RunState) -> String {
    ws_look::say(&state.label())
}

/// A quiet line of a row; what does not fit is cut.
fn quiet(text: &str) -> Dom {
    pieces::block(&format!("font-size: 12px; opacity: 0.75; {ONE_LINE}"), pieces::text(text))
}

/// A row: the mark, a bold line, the lines under it, and what stands at its end.
fn row(app: &RefAny, id: &str, state: RunState, title: &str, below: Vec<Dom>, end: &str, picked: bool, press: Option<Act>) -> Dom {
    let mut lines = vec![pieces::block(&format!("font-weight: bold; font-size: 13px; {ONE_LINE}"), pieces::text(title))];
    lines.extend(below);
    let mut cells = vec![mark(state), pieces::column("gap: 1px; flex-grow: 1; min-width: 0px;", lines)];
    if !end.is_empty() {
        cells.push(pieces::block("font-size: 12px; opacity: 0.75; flex-shrink: 0;", pieces::text(end)));
    }
    let inside = pieces::flex_row(&format!("{ROW} {}", if picked { PICKED } else { "" }), cells);
    match press {
        Some(press) => pressable(app, inside, title, press).with_id(id),
        None => inside.with_id(id),
    }
}

/// `web-shop, main`: where a CI run is from; the code of a run that is one command.
fn place(run: &Run) -> String {
    match (run.repository.is_empty(), run.branch.is_empty()) {
        (false, false) => format!("{}, {}", run.repository, run.branch),
        (false, true) => run.repository.clone(),
        _ => run.code.clone(),
    }
}

fn run_row(app: &RefAny, run: &Run, index: usize, now: u64, picked: bool) -> Dom {
    let below = format!("{} · {}", place(run), ago_seconds(now.saturating_sub(run.started_at)));
    row(app, &format!("workspace-run-{index}"), run.state, &run.title, vec![quiet(&below)], &clock(run.seconds), picked, Some(act(RunsAct::OpenRun(run.code.clone()))))
}

fn job_row(app: &RefAny, job: &RunJob, index: usize, picked: bool) -> Dom {
    let mut below = word(job.state);
    if !job.node.is_empty() {
        below = format!("{below} · {}", job.node);
    }
    let mut lines = vec![quiet(&below)];
    // a job that never started cannot be opened: why is said here
    if job.code.is_none() && !job.reason.is_empty() {
        lines.push(pieces::block("font-size: 12px; min-width: 0px; word-break: break-word;", pieces::text(job.reason.as_str())).with_id(format!("workspace-run-job-why-{index}")));
    }
    let end = if job.code.is_some() { clock(job.seconds) } else { String::new() };
    row(app, &format!("workspace-run-job-{index}"), job.state, &job.name, lines, &end, picked, job.code.is_some().then(|| act(RunsAct::OpenJob(index))))
}

fn step_row(app: &RefAny, step: &RunStep, index: usize, picked: bool) -> Dom {
    let press = step.code.is_some().then(|| act(RunsAct::OpenStep(index)));
    let below = if step.reason.is_empty() { word(step.state) } else { format!("{} · {}", word(step.state), step.reason) };
    row(app, &format!("workspace-run-step-{index}"), step.state, &step.label, vec![quiet(&below)], &clock(step.seconds), picked, press)
}

/// The head of the open run: what it is, how it stands, and Stop while it goes.
fn run_head(app: &RefAny, run: &Run) -> Dom {
    let line = t_args(
        "azworkspace-runs-line",
        &[("state", Arg::from(word(run.state))), ("time", Arg::from(clock(run.seconds))), ("code", Arg::from(run.code.as_str()))],
    );
    let mut cells = vec![pieces::column("gap: 2px; flex-grow: 1; min-width: 0px;", vec![heading(&run.title), muted(&line).with_id("workspace-run-line")])];
    if run.state.is_going() {
        cells.push(button(app, "azworkspace-runs-stop", "workspace-run-stop", act(RunsAct::Stop(run.code.clone()))));
    }
    pieces::flex_row("gap: 12px; align-items: center; min-width: 0px;", cells)
}

/// The open job: why it failed, its steps, and the log of the step (or of the job, when it has no steps).
fn job_detail(ws: &Ws, app: &RefAny, job: &RunJob) -> Dom {
    let seen = &ws.runs_ui.seen;
    let mut rows = vec![heading(&job.name)];
    if !job.reason.is_empty() {
        rows.push(plain(&job.reason).with_id("workspace-run-reason"));
    }
    rows.extend(seen.steps.iter().enumerate().map(|(i, step)| step_row(app, step, i, seen.step == Some(i))));
    if let Some(words) = &seen.log_error {
        rows.push(muted(&ws_look::say(words)).with_id("workspace-run-log-gone"));
    } else if seen.log.is_empty() {
        rows.push(muted(&t("azworkspace-runs-log-empty")).with_id("workspace-run-log-empty"));
    } else {
        rows.push(code_block("workspace-run-log", &seen.log));
    }
    card("workspace-run-job", rows)
}

/// The jobs of the open run and the job that is shown.
fn run_detail(ws: &Ws, app: &RefAny, run: &Run) -> Dom {
    let seen = &ws.runs_ui.seen;
    let jobs: Vec<Dom> = run.jobs.iter().enumerate().map(|(i, job)| job_row(app, job, i, seen.job == Some(i))).collect();
    let shown = seen.job.and_then(|i| run.jobs.get(i));
    // a command is a run of one job of the same name: its row would say the head once more
    let alone = run.jobs.len() == 1 && run.jobs[0].name == run.title;
    let mut children = vec![run_head(app, run)];
    if !run.notes.is_empty() {
        children.push(pieces::column("gap: 2px; min-width: 0px;", run.notes.iter().map(|note| plain(note)).collect()).with_id("workspace-run-notes"));
    }
    if !alone {
        children.push(pieces::column("gap: 6px; min-width: 0px;", jobs).with_id("workspace-run-jobs"));
    }
    children.extend(shown.map(|job| job_detail(ws, app, job)));
    pieces::column("gap: 12px; flex-grow: 1; flex-basis: 0px; min-width: 0px;", children).with_id("workspace-run-detail")
}

/// The page of the Runs tab.
/// Whose runs are shown, while a server has azci too.
fn whose(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let servers: Vec<_> = ws.workspace.servers.iter().filter(|server| crate::ws_ci_server::node_of(ws, &server.id).is_some()).collect();
    if servers.is_empty() {
        return None;
    }
    let here = Choice::new("here", "azworkspace-settings-this-computer", act(RunsAct::At(None)));
    let options: Vec<_> = std::iter::once(here).chain(servers.iter().map(|server| Choice::new(server.id.as_str(), server.name.as_str(), act(RunsAct::At(Some(server.id.clone())))))).collect();
    let chosen = ws.runs_ui.at.as_deref().and_then(|id| servers.iter().position(|server| server.id == id)).map_or(0, |place| place + 1);
    Some(controls(vec![crate::ws_commands::choice(app, "workspace-runs-at", "azworkspace-section-servers", &options, Some(chosen))]))
}

pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let ui = &ws.runs_ui;
    let open = ui.seen.open();
    let mut children: Vec<Dom> = whose(ws, app).into_iter().collect();
    if let Some(words) = &ui.error {
        children.push(plain(&ws_look::say(words)).with_id("workspace-runs-error"));
    }
    if ui.seen.runs.is_empty() {
        let key = if ui.looked_at == 0 { "azworkspace-runs-looking" } else { "azworkspace-runs-empty" };
        children.push(muted(&t(key)).with_id("workspace-runs-empty"));
        if ui.looked_at > 0 {
            children.push(code_block("workspace-runs-command", "azci run ci:push"));
        }
        return frame_page("workspace-page-runs", children);
    }
    // a phone shows the list, or the run that was picked from it
    if ws.phone {
        if let Some(run) = open.filter(|_| ui.picked.run.is_some()) {
            children.push(controls(vec![button(app, "azworkspace-runs-back", "workspace-run-back", act(RunsAct::CloseRun))]));
            children.push(run_detail(ws, app, run));
            return frame_page("workspace-page-runs", children);
        }
    }
    let now = crate::ws_actions::now();
    let rows: Vec<Dom> = ui.seen.runs.iter().enumerate().map(|(i, run)| run_row(app, run, i, now, !ws.phone && open.is_some_and(|o| o.code == run.code))).collect();
    if ws.phone {
        children.push(pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-runs-list"));
        return frame_page("workspace-page-runs", children);
    }
    let list = pieces::column("gap: 6px; width: 300px; flex-shrink: 0; min-width: 0px;", rows).with_id("workspace-runs-list");
    let mut columns = vec![list];
    columns.extend(open.map(|run| run_detail(ws, app, run)));
    children.push(pieces::flex_row("gap: 16px; align-items: flex-start; min-width: 0px;", columns));
    frame_page("workspace-page-runs", children)
}

#[cfg(test)]
#[path = "ws_runs_ui_test.rs"]
mod ws_runs_ui_test;
