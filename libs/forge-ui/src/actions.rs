//! The Actions tab (picture 13): the workflow runs of a repository, the jobs of the run that is
//! selected, and the log of the job that is selected, as a terminal view. On a narrow window the
//! three stack in one column.
//!
//! The runs come through the account's door like every other read. A run that is still going
//! shows an amber clock; the app asks again every 15 seconds while one is, and every 60 seconds
//! otherwise (one conditional request each; a 304 costs nothing).

use azul::{
    dom::AccessibilityRole,
    prelude::*,
    str::String as AzString,
    vec::DomVec,
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_forge::{
    error::ForgeError,
    model::{CheckState, Job, Run},
    provider::{Provider, RepoPath},
};

use crate::{
    action::{Action, Bound},
    ago::ago_text,
    code::{card_css, muted, notice},
    errors::error_text,
    items::colors,
    loader::{keep, part, source_after},
    runlog::{self, Kind, Log},
    strip::{strip_dom, Source},
    write_ui::{run_dom, Offers},
};

/// The Material icons the Actions tab draws.
pub mod icons {
    pub const SUCCESS: &str = "check_circle";
    pub const FAILURE: &str = "cancel";
    pub const WAITING: &str = "schedule";
    pub const SKIPPED: &str = "radio_button_unchecked";
    pub const FOLD_OPEN: &str = "expand_more";
    pub const FOLD_CLOSED: &str = "chevron_right";

    /// Every name above.
    pub static ALL: [&str; 6] = [SUCCESS, FAILURE, WAITING, SKIPPED, FOLD_OPEN, FOLD_CLOSED];
}

/// The log of the selected job: parsed, or the reason there is none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogState {
    /// Nothing asked yet (no job is selected).
    None,
    Loaded(Log),
    /// The host no longer has the log (it expires).
    Expired,
}

/// What the tab shows.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionsView {
    pub source: Source,
    pub runs: Vec<Run>,
    /// The next page of runs, when the host said there is one.
    pub next_page: Option<u32>,
    /// The id of the selected run.
    pub run: Option<String>,
    pub jobs: Vec<Job>,
    /// The id of the selected job.
    pub job: Option<String>,
    pub log: LogState,
    /// The folds of the log the person flipped.
    pub toggled: Vec<usize>,
    pub loading: bool,
    pub error: Option<ForgeError>,
    /// Which controls of a run show: what the host's flags allow, for the sign-in the runs were read with.
    pub offers: Offers,
}

/// What to ask for.
#[derive(Debug, Clone)]
pub struct ActionsRequest {
    pub repo: RepoPath,
    /// Only runs of this branch; `None` is every branch.
    pub branch: Option<String>,
    /// The run to open; `None` is the newest.
    pub run: Option<String>,
    /// The job to open; `None` is the first that failed, else the first.
    pub job: Option<String>,
    pub source: Source,
    pub now_ms: i64,
}

/// The job to open when none was asked for: the first that failed, else the first.
#[must_use]
pub fn default_job(jobs: &[Job]) -> Option<&Job> {
    jobs.iter()
        .find(|j| matches!(j.state, CheckState::Failure | CheckState::TimedOut))
        .or_else(|| jobs.first())
}

/// The jobs in the stages they ran in: a stage after the one before it, in the order the stages first
/// show. A job with no stage (GitHub has none) stands under no heading; when no job has one the answer
/// is one group without a name.
#[must_use]
pub fn job_groups(jobs: &[Job]) -> Vec<(Option<&str>, Vec<&Job>)> {
    let mut groups: Vec<(Option<&str>, Vec<&Job>)> = Vec::new();
    for job in jobs {
        let stage = job.stage.as_deref().filter(|s| !s.is_empty());
        match groups.iter_mut().find(|(name, _)| *name == stage) {
            Some((_, members)) => members.push(job),
            None => groups.push((stage, vec![job])),
        }
    }
    groups
}

/// The runs, the jobs of the selected run and the log of the selected job. Blocking: a worker
/// thread calls it. The runs failing is the whole answer; jobs and log are parts.
#[must_use]
pub fn load_actions(provider: &mut dyn Provider, request: &ActionsRequest) -> ActionsView {
    let mut view = ActionsView {
        source: request.source.clone(),
        runs: Vec::new(),
        next_page: None,
        run: None,
        jobs: Vec::new(),
        job: None,
        log: LogState::None,
        toggled: Vec::new(),
        loading: false,
        error: None,
        offers: Offers::default(),
    };
    match provider.runs(&request.repo, request.branch.as_deref(), 1) {
        Ok(page) => {
            view.next_page = page.has_next.then_some(2);
            view.runs = page.items;
        }
        Err(e) => {
            view.error = Some(e);
            view.source = source_after(&request.source, request.now_ms, provider);
            return view;
        }
    }
    let selected = request
        .run
        .as_ref()
        .and_then(|id| view.runs.iter().find(|r| &r.id == id))
        .or_else(|| view.runs.first())
        .map(|r| r.id.clone());
    let mut error = None;
    if let Some(id) = &selected {
        view.jobs = part(provider.run_jobs(&request.repo, id), &mut error).unwrap_or_default();
        let job = request
            .job
            .as_ref()
            .and_then(|id| view.jobs.iter().find(|j| &j.id == id))
            .or_else(|| default_job(&view.jobs))
            .map(|j| j.id.clone());
        if let Some(job_id) = &job {
            view.log = match provider.job_log(&request.repo, job_id) {
                Ok(log) => LogState::Loaded(runlog::parse(&log.text, log.truncated)),
                Err(ForgeError::NotFound) => LogState::Expired,
                Err(e) => {
                    keep(&mut error, e);
                    LogState::None
                }
            };
        }
        view.job = job;
    }
    view.run = selected;
    if let Some(e) = error {
        keep(&mut view.error, e);
    }
    view.source = source_after(&request.source, request.now_ms, provider);
    view
}

impl ActionsView {
    /// Adds the runs of the next page (the person scrolled to the end). A run already in the list
    /// is not added twice.
    pub fn append(&mut self, more: Vec<Run>, next_page: Option<u32>) {
        for run in more {
            if !self.runs.iter().any(|r| r.id == run.id) {
                self.runs.push(run);
            }
        }
        self.next_page = next_page;
    }

    /// Flips a fold of the log.
    pub fn toggle(&mut self, group: usize) {
        if let Some(at) = self.toggled.iter().position(|g| *g == group) {
            self.toggled.remove(at);
        } else {
            self.toggled.push(group);
        }
    }

    /// Whether any run is still going: the app asks again sooner.
    #[must_use]
    pub fn active(&self) -> bool {
        self.runs.iter().any(|r| !r.state.is_done())
    }

    /// Seconds until the app asks again.
    #[must_use]
    pub fn refresh_secs(&self) -> u64 {
        if self.active() {
            15
        } else {
            60
        }
    }
}

/// "1m 42s", "48s", "3m 05s".
#[must_use]
pub fn duration_text(secs: i64) -> String {
    let secs = secs.max(0);
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

/// How long a job took, when it has both times.
#[must_use]
pub fn job_duration(job: &Job) -> Option<String> {
    let (start, end) = (job.started_at?, job.completed_at?);
    Some(duration_text((end - start) / 1000))
}

/// The icon and colour of a state.
#[must_use]
pub fn state_icon(state: CheckState) -> (&'static str, &'static str) {
    match state {
        CheckState::Success => (icons::SUCCESS, colors::OPEN),
        CheckState::Failure | CheckState::TimedOut | CheckState::ActionRequired => (icons::FAILURE, colors::FAIL),
        CheckState::Queued | CheckState::InProgress => (icons::WAITING, "#c98a1a"),
        CheckState::Neutral | CheckState::Skipped | CheckState::Cancelled => (icons::SKIPPED, colors::DRAFT),
    }
}

/// The word in the pill next to a run's title.
#[must_use]
pub fn state_key(state: CheckState) -> &'static str {
    match state {
        CheckState::Success => "azforge-run-passed",
        CheckState::Failure => "azforge-run-failed",
        CheckState::TimedOut => "azforge-run-timed-out",
        CheckState::ActionRequired => "azforge-run-action-required",
        CheckState::Queued => "azforge-run-queued",
        CheckState::InProgress => "azforge-run-running",
        CheckState::Neutral | CheckState::Skipped => "azforge-run-skipped",
        CheckState::Cancelled => "azforge-run-cancelled",
    }
}

/// "CI #1893 - tom-r, 12 min ago".
#[must_use]
pub fn run_subline(run: &Run, now_ms: i64) -> String {
    let number = run.number.map_or_else(String::new, |n| format!(" #{n}"));
    t_args(
        "azforge-run-subline",
        &[
            ("name", Arg::from(format!("{}{number}", run.name))),
            ("actor", Arg::from(run.actor.as_ref().map_or_else(|| t("azforge-someone"), |u| u.login.clone()))),
            ("when", Arg::from(ago_text(now_ms, run.created_at))),
        ],
    )
}

fn run_row(run: &Run, selected: bool, now_ms: i64, bound: &Bound) -> Dom {
    let (icon, color) = state_icon(run.state);
    let background = if selected { "background: system:selection-background;" } else { "" };
    let body = pieces::flex_row(
        &format!("padding: 8px 10px; border-bottom: 1px solid system:separator; cursor: pointer; {background}"),
        vec![
            Dom::create_icon(AzString::from(icon)).with_css(format!("font-size: 20px; margin-right: 10px; color: {color}; flex-shrink: 0;")),
            pieces::column(
                "flex-grow: 1; min-width: 0px;",
                vec![
                    pieces::text(run.title().to_string()).with_css("font-weight: bold; display: block;"),
                    muted(run_subline(run, now_ms)).with_css("font-size: 11px; display: block;"),
                ],
            ),
        ],
    );
    bound.clickable(body, run.title(), AccessibilityRole::ListItem, Action::SelectRun(run.id.clone()))
}

fn job_row(job: &Job, selected: bool, bound: &Bound) -> Dom {
    let (icon, color) = state_icon(job.state);
    let background = if selected { "background: system:selection-background;" } else { "" };
    let mut parts = vec![
        Dom::create_icon(AzString::from(icon)).with_css(format!("font-size: 18px; margin-right: 10px; color: {color};")),
        pieces::text(job.name.clone()).with_css("flex-grow: 1;"),
    ];
    if let Some(took) = job_duration(job) {
        parts.push(muted(took).with_css("font-size: 11px;"));
    }
    let body = pieces::flex_row(
        &format!("padding: 8px 10px; border-bottom: 1px solid system:separator; cursor: pointer; {background}"),
        parts,
    );
    bound.clickable(body, &job.name, AccessibilityRole::ListItem, Action::SelectJob(job.id.clone()))
}

fn line_color(kind: Kind) -> &'static str {
    match kind {
        Kind::Plain => "#d8d8d8",
        Kind::Group => "#ffffff",
        Kind::Error => "#ff8f85",
        Kind::Warning => "#f0c060",
        Kind::Command => "#8fc4ff",
    }
}

fn log_dom(view: &ActionsView, bound: &Bound) -> Dom {
    let panel = "background: #1c1d21; border-radius: 8px; padding: 10px 12px; font-family: monospace; font-size: 12px; overflow: auto;";
    let log = match &view.log {
        LogState::None => {
            return Dom::create_div().with_css(panel).with_child(
                pieces::text(t("azforge-log-none")).with_css("color: #d8d8d8; display: block;"),
            );
        }
        LogState::Expired => {
            return Dom::create_div().with_css(panel).with_child(
                pieces::text(t("azforge-log-expired")).with_css("color: #d8d8d8; display: block;"),
            );
        }
        LogState::Loaded(log) => log,
    };
    let mut rows: Vec<Dom> = Vec::new();
    for line in &log.lines {
        let inside_closed = line
            .group
            .is_some_and(|g| line.kind != Kind::Group && !log.is_open(g, &view.toggled));
        if inside_closed {
            continue;
        }
        let mut parts: Vec<Dom> = Vec::new();
        if line.kind == Kind::Group {
            let open = line.group.is_some_and(|g| log.is_open(g, &view.toggled));
            let icon = if open { icons::FOLD_OPEN } else { icons::FOLD_CLOSED };
            parts.push(Dom::create_icon(AzString::from(icon)).with_css("font-size: 14px; color: #ffffff; margin-right: 4px;"));
        } else {
            parts.push(Dom::create_div().with_css("width: 18px; flex-shrink: 0;"));
        }
        parts.push(
            pieces::text(line.time.clone().unwrap_or_default())
                .with_css("color: #7d8087; width: 62px; flex-shrink: 0; margin-right: 10px;"),
        );
        parts.push(pieces::text(line.text.clone()).with_css(format!("color: {}; white-space: pre;", line_color(line.kind))));
        let row = pieces::flex_row("align-items: flex-start;", parts);
        rows.push(match (line.kind, line.group) {
            (Kind::Group, Some(group)) => bound.clickable(row, &line.text, AccessibilityRole::PushButton, Action::ToggleGroup(group)),
            _ => row,
        });
    }
    if log.bytes_cut || log.lines_cut {
        rows.push(pieces::text(t("azforge-log-cut")).with_css("color: #f0c060; display: block; margin-top: 8px;"));
    }
    Dom::create_div().with_css(panel).with_children(DomVec::from_vec(rows))
}

/// The tab: the strip, the runs, the jobs of the selected run and the log of the selected job.
#[must_use]
pub fn actions_dom(view: &ActionsView, now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    let mut page = vec![strip_dom(&view.source, now_ms)];
    if let Some(error) = &view.error {
        page.push(notice(&error_text(error), bound));
    }
    if let Some(run) = view.run.as_ref().and_then(|id| view.runs.iter().find(|r| &r.id == id)) {
        let (_, color) = state_icon(run.state);
        let number = run.number.map_or_else(String::new, |n| format!(" #{n}"));
        page.push(pieces::flex_row(
            "margin-top: 8px;",
            vec![
                pieces::text(format!("{}{number}", run.name)).with_css("font-size: 20px; font-weight: bold; margin-right: 10px;"),
                pieces::text(t(state_key(run.state))).with_css(format!(
                    "background: {color}; color: #ffffff; font-size: 12px; font-weight: bold; padding: 2px 12px; border-radius: 12px;"
                )),
            ],
        ));
    }
    if let Some(buttons) = run_dom(view, bound) {
        page.push(buttons);
    }
    let heading = |key: &str| pieces::text(t(key)).with_css("font-weight: bold; display: block; padding: 8px 10px;");
    let none = |key: &str| muted(t(key)).with_css("display: block; padding: 10px;");
    let mut runs: Vec<Dom> = vec![heading("azforge-actions-runs")];
    if view.runs.is_empty() {
        runs.push(none(if view.loading { "azforge-loading" } else { "azforge-actions-no-runs" }));
    }
    runs.extend(view.runs.iter().map(|r| run_row(r, view.run.as_deref() == Some(r.id.as_str()), now_ms, bound)));
    if view.next_page.is_some() {
        runs.push(
            azul::widgets::Button::create(AzString::from(t("azforge-items-more")))
                .with_on_click(bound.data_for(Action::MoreRuns), crate::action::on_click)
                .dom()
                .with_css("margin: 8px 10px;"),
        );
    }
    let mut jobs: Vec<Dom> = vec![heading("azforge-actions-jobs")];
    if view.jobs.is_empty() && view.run.is_some() {
        jobs.push(none("azforge-actions-no-jobs"));
    }
    for (stage, members) in job_groups(&view.jobs) {
        if let Some(stage) = stage {
            jobs.push(
                muted(stage.to_string())
                    .with_css("font-size: 11px; font-weight: bold; display: block; padding: 8px 10px 2px 10px;"),
            );
        }
        jobs.extend(members.into_iter().map(|j| job_row(j, view.job.as_deref() == Some(j.id.as_str()), bound)));
    }
    let panel = |children: Vec<Dom>, css: &str| {
        Dom::create_div()
            .with_css(format!("{} overflow: hidden; {css}", card_css()))
            .with_children(DomVec::from_vec(children))
    };
    let body = if wide {
        pieces::flex_row(
            "align-items: flex-start; margin-top: 10px;",
            vec![
                panel(runs, "width: 300px; flex-shrink: 0; margin-right: 10px;"),
                panel(jobs, "width: 230px; flex-shrink: 0; margin-right: 10px;"),
                Dom::create_div().with_css("flex-grow: 1; min-width: 0px;").with_child(log_dom(view, bound)),
            ],
        )
    } else {
        pieces::column(
            "margin-top: 10px;",
            vec![
                panel(jobs, "margin-bottom: 10px;"),
                log_dom(view, bound),
                panel(runs, "margin-top: 10px;"),
            ],
        )
    };
    page.push(body);
    pieces::column(if wide { "padding: 10px 16px;" } else { "padding: 8px 12px;" }, page)
}

#[cfg(test)]
#[path = "actions_test.rs"]
mod actions_test;

#[cfg(test)]
#[path = "actions_stage_test.rs"]
mod actions_stage_test;
