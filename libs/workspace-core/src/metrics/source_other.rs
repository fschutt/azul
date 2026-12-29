//! The parts whose numbers come from the programs of the servers, and the counters of the workspace itself.
//!
//! Pages, the runners and the storage account are read through a seam each. The app reads the pages from azproxy and the runners from
//! azci ([`page_readings`] and [`runner_readings`] make the numbers); [`NoPages`], [`NoRunners`] and [`NoStorage`] say, in words, that
//! a part is not set up, and the dashboards show "no data yet" with that reason.

use std::{collections::BTreeMap, sync::Arc};

use azlin_metrics::{Kind, Limits};
use azlin_watch::{
    alert::Weight,
    board::{Board, Life},
};

use crate::{
    admin_model::Workspace,
    mesh::{Machine, MachineState},
    metrics::source::{Collected, Context, Gap, Part, Source},
    runs::{Run, RunState},
    site_day::{Certificate, SiteDay},
    words::{Outcome, Words},
};

/// What one page (a site the workspace serves) is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct PageReading {
    /// A short name, the label `page`.
    pub name: String,
    pub up: bool,
    pub cert_days: Option<f64>,
    pub response_ms: Option<f64>,
    /// The requests of a minute, in the last five minutes that are over.
    pub per_minute: Option<f64>,
}

/// Whether a runner answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Answers,
    Silent,
    /// Nobody asked it since the window was opened.
    NotAsked,
}

/// What one runner (a machine that runs jobs) is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct RunnerReading {
    /// A short name, the label `runner`.
    pub name: String,
    pub reach: Reach,
    /// The jobs that wait for it.
    pub queue: u64,
    /// How long the last job took.
    pub job_seconds: Option<f64>,
    /// The jobs that failed in the last 24 hours.
    pub failed_day: u64,
}

/// Five minutes: a step of the numbers of a site.
const STEP: u64 = 300;

/// The readings of the pages of a network, from the last day of each. A page that no server spoke about has none: whether it is there is
/// not known here. One that every server which answered has no version of is down.
#[must_use]
pub fn page_readings(days: &[SiteDay], now: u64) -> Vec<PageReading> {
    days.iter()
        .filter_map(|day| {
            let answered: Vec<_> = day.servers.iter().filter(|server| server.reachable).collect();
            if answered.is_empty() {
                return None;
            }
            let cert_days = answered.iter().filter_map(|server| match server.certificate {
                Certificate::Days(days) => Some(days as f64),
                Certificate::Ended => Some(0.0),
                Certificate::None | Certificate::SelfSigned => None,
            });
            let last = now.saturating_sub(now % STEP + STEP);
            let step = day.merged().into_iter().find(|step| step.start == last);
            let counts = day.counting().any(|server| !server.is_old(now));
            Some(PageReading {
                name: day.host.clone(),
                up: answered.iter().any(|server| server.live.is_some()),
                cert_days: cert_days.reduce(f64::min),
                response_ms: step.filter(|step| step.requests > 0).map(|step| step.p50_us as f64 / 1000.0),
                per_minute: counts.then(|| step.map_or(0.0, |step| step.requests as f64 * 60.0 / STEP as f64)),
            })
        })
        .collect()
}

/// The readings of the runners: the machines of azci and this computer (`here`), with the jobs of `runs`, the newest run first. A
/// machine that only a run knows is left out: it is gone.
#[must_use]
pub fn runner_readings(machines: &[Machine], runs: &[Run], here: &str, now: u64) -> Vec<RunnerReading> {
    let reading = |name: String, reach: Reach, is: &dyn Fn(&str) -> bool| {
        let jobs = || runs.iter().flat_map(|run| run.jobs.iter().map(move |job| (run, job))).filter(|(_, job)| is(&job.node));
        let ended = |state: RunState| matches!(state, RunState::Passed | RunState::Failed);
        RunnerReading {
            name,
            reach,
            queue: jobs().filter(|(_, job)| job.state == RunState::Waiting).count() as u64,
            job_seconds: jobs().find(|(_, job)| ended(job.state)).map(|(_, job)| job.seconds as f64),
            failed_day: jobs().filter(|(run, job)| job.state == RunState::Failed && now.saturating_sub(run.started_at) < 86_400).count() as u64,
        }
    };
    let mut out: Vec<RunnerReading> = machines
        .iter()
        .map(|machine| {
            let reach = match machine.state {
                MachineState::Idle | MachineState::Running(_) => Reach::Answers,
                MachineState::Silent(_) | MachineState::Refused(_) => Reach::Silent,
                MachineState::Unasked | MachineState::Unconfirmed => Reach::NotAsked,
            };
            reading(machine.whole_name().to_string(), reach, &|node| node == machine.whole_name() || node == machine.name)
        })
        .collect();
    if runs.iter().any(|run| run.jobs.iter().any(|job| job.node.is_empty())) && !out.iter().any(|one| one.name == here) {
        out.push(reading(here.to_string(), Reach::Answers, &str::is_empty));
    }
    out
}

/// What the storage account says.
#[derive(Clone, Debug, PartialEq)]
pub struct StorageReading {
    pub used_bytes: u64,
    /// The size of the plan, when it has one.
    pub plan_bytes: Option<u64>,
    /// The days until the next bill, when there is one.
    pub bill_days: Option<f64>,
}

/// Where the readings of the pages come from.
pub trait PagesApi: Send + Sync {
    /// # Errors
    ///
    /// The words that say why nothing could be read (not set up, not reachable).
    fn read(&self) -> Outcome<Vec<PageReading>>;
}

/// Where the readings of the runners come from.
pub trait RunnersApi: Send + Sync {
    /// # Errors
    ///
    /// As [`PagesApi::read`].
    fn read(&self) -> Outcome<Vec<RunnerReading>>;
}

/// Where the alerts of the watch come from: one board for each network.
pub trait WatchApi: Send + Sync {
    /// # Errors
    ///
    /// As [`PagesApi::read`].
    fn read(&self) -> Outcome<Vec<Board>>;
}

/// Where the reading of the storage account comes from.
pub trait StorageApi: Send + Sync {
    /// # Errors
    ///
    /// As [`PagesApi::read`].
    fn read(&self) -> Outcome<StorageReading>;
}

/// No pages are set up.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoPages;

impl PagesApi for NoPages {
    fn read(&self) -> Outcome<Vec<PageReading>> {
        Err(Words::new("azworkspace-gap-pages-none"))
    }
}

/// No runners are set up.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRunners;

impl RunnersApi for NoRunners {
    fn read(&self) -> Outcome<Vec<RunnerReading>> {
        Err(Words::new("azworkspace-gap-runners-none"))
    }
}

/// No network has a watch.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoWatch;

impl WatchApi for NoWatch {
    fn read(&self) -> Outcome<Vec<Board>> {
        Err(Words::new("azworkspace-gap-watch-none"))
    }
}

/// The storage account cannot be read from the app yet.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoStorage;

impl StorageApi for NoStorage {
    fn read(&self) -> Outcome<StorageReading> {
        Err(Words::new("azworkspace-gap-storage-none"))
    }
}

/// The pages.
#[derive(Clone)]
pub struct PagesSource(pub Arc<dyn PagesApi>);

impl Source for PagesSource {
    fn id(&self) -> String {
        "pages".to_string()
    }

    fn part(&self) -> Part {
        Part::Pages
    }

    fn collect(&self, ctx: &Context) -> Collected {
        let mut out = Collected::default();
        match self.0.read() {
            Err(why) => out.gaps.push(Gap::not_available(Part::Pages, "pages", "all", why)),
            Ok(pages) => {
                for page in pages {
                    let labels = [("page", page.name.as_str())];
                    out.put(&ctx.limits, "pages.down", &labels, Kind::State, if page.up { 0.0 } else { 2.0 });
                    if let Some(days) = page.cert_days {
                        out.put(&ctx.limits, "pages.cert.days", &labels, Kind::Gauge, days);
                    }
                    if let Some(ms) = page.response_ms {
                        out.put(&ctx.limits, "pages.response.ms", &labels, Kind::Gauge, ms);
                    }
                    if let Some(n) = page.per_minute {
                        out.put(&ctx.limits, "pages.requests.minute", &labels, Kind::Gauge, n);
                    }
                }
            }
        }
        out
    }
}

/// The runners.
#[derive(Clone)]
pub struct RunnersSource(pub Arc<dyn RunnersApi>);

impl Source for RunnersSource {
    fn id(&self) -> String {
        "runners".to_string()
    }

    fn part(&self) -> Part {
        Part::Runners
    }

    fn collect(&self, ctx: &Context) -> Collected {
        let mut out = Collected::default();
        match self.0.read() {
            Err(why) => out.gaps.push(Gap::not_available(Part::Runners, "runners", "all", why)),
            Ok(runners) => {
                for runner in runners {
                    let labels = [("runner", runner.name.as_str())];
                    match runner.reach {
                        Reach::Answers => out.put(&ctx.limits, "runner.offline", &labels, Kind::State, 0.0),
                        Reach::Silent => out.put(&ctx.limits, "runner.offline", &labels, Kind::State, 1.0),
                        // no number: it is not known to be off
                        Reach::NotAsked => {}
                    }
                    out.put(&ctx.limits, "runner.queue.length", &labels, Kind::Gauge, runner.queue as f64);
                    if let Some(s) = runner.job_seconds {
                        out.put(&ctx.limits, "runner.job.seconds", &labels, Kind::Gauge, s);
                    }
                    out.put(&ctx.limits, "runner.job.failed.day", &labels, Kind::Gauge, runner.failed_day as f64);
                }
            }
        }
        out
    }
}

/// What waits for a person on one server.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Found {
    alert: f64,
    /// `None`: no watch runs there, or it was never heard, so its silence says nothing.
    silent: Option<f64>,
}

/// One line for each server, by its name: the worst that nobody has looked at yet, and whether its watch is silent. A server in two
/// networks has the worse of both.
fn found(boards: &[Board]) -> BTreeMap<&str, Found> {
    let mut out: BTreeMap<&str, Found> = BTreeMap::new();
    for board in boards {
        for server in &board.servers {
            let silent = match server.life {
                Life::Silent { .. } => Some(1.0),
                Life::ThisServer | Life::Heard { .. } => Some(0.0),
                Life::Off | Life::NeverHeard | Life::NotKnown => None,
            };
            let one = out.entry(&server.name).or_default();
            one.silent = match (one.silent, silent) {
                (Some(a), Some(b)) => Some(f64::max(a, b)),
                (a, b) => a.or(b),
            };
        }
        for alert in board.alerts.iter().filter(|alert| alert.rings) {
            let weight = match alert.weight {
                Weight::Note => 0.0,
                Weight::Warning => 1.0,
                Weight::Critical => 2.0,
            };
            let one = out.entry(&alert.about).or_default();
            one.alert = one.alert.max(weight);
        }
    }
    out
}

/// The watch of the servers.
#[derive(Clone)]
pub struct WatchSource(pub Arc<dyn WatchApi>);

impl Source for WatchSource {
    fn id(&self) -> String {
        "watch".to_string()
    }

    fn part(&self) -> Part {
        Part::Watch
    }

    fn collect(&self, ctx: &Context) -> Collected {
        let mut out = Collected::default();
        match self.0.read() {
            Err(why) => out.gaps.push(Gap::not_available(Part::Watch, "watch", "all", why)),
            Ok(boards) => {
                for (name, one) in found(&boards) {
                    let labels = [("member", name)];
                    out.put(&ctx.limits, "watch.alert", &labels, Kind::State, one.alert);
                    if let Some(silent) = one.silent {
                        out.put(&ctx.limits, "watch.silent", &labels, Kind::State, silent);
                    }
                }
            }
        }
        out
    }
}

/// The storage account.
#[derive(Clone)]
pub struct StorageSource(pub Arc<dyn StorageApi>);

impl Source for StorageSource {
    fn id(&self) -> String {
        "storage".to_string()
    }

    fn part(&self) -> Part {
        Part::Storage
    }

    fn collect(&self, ctx: &Context) -> Collected {
        let mut out = Collected::default();
        match self.0.read() {
            Err(why) => out.gaps.push(Gap::not_available(Part::Storage, "storage", "all", why)),
            Ok(s) => {
                out.put(&ctx.limits, "storage.used.bytes", &[], Kind::Gauge, s.used_bytes as f64);
                if let Some(plan) = s.plan_bytes.filter(|p| *p > 0) {
                    out.put(&ctx.limits, "storage.plan.bytes", &[], Kind::Gauge, plan as f64);
                    out.put(&ctx.limits, "storage.used.pct", &[], Kind::Gauge, s.used_bytes as f64 / plan as f64 * 100.0);
                }
                if let Some(days) = s.bill_days {
                    out.put(&ctx.limits, "storage.bill.days", &[], Kind::Gauge, days);
                }
            }
        }
        out
    }
}

/// The counters of the workspace: people, servers, domains. They are known without asking anyone.
#[derive(Clone, Debug)]
pub struct WorkspaceSource {
    pub members: usize,
    pub servers: usize,
    pub domains: usize,
}

impl WorkspaceSource {
    /// The counters of a saved workspace.
    #[must_use]
    pub fn of(workspace: &Workspace) -> WorkspaceSource {
        WorkspaceSource { members: workspace.people.len(), servers: workspace.servers.len(), domains: workspace.domains.len() }
    }
}

impl Source for WorkspaceSource {
    fn id(&self) -> String {
        "workspace".to_string()
    }

    fn part(&self) -> Part {
        Part::Workspace
    }

    fn collect(&self, ctx: &Context) -> Collected {
        let mut out = Collected::default();
        let limits: &Limits = &ctx.limits;
        out.put(limits, "workspace.members.count", &[], Kind::Gauge, self.members as f64);
        out.put(limits, "workspace.servers.count", &[], Kind::Gauge, self.servers as f64);
        out.put(limits, "workspace.domains.count", &[], Kind::Gauge, self.domains as f64);
        out
    }
}
