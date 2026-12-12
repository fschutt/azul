//! The parts that have no model in the workspace yet, and the counters of the workspace itself.
//!
//! Pages, the runners and the storage account are read through a seam each. The app passes the
//! [`NoPages`], [`NoRunners`] and [`NoStorage`] stand-ins until the thing exists; they say, in
//! words, that it is not set up, and the dashboards show "no data yet" with that reason. A real
//! reader fills the same seam and nothing else changes. The testbeds have a stand-in that returns
//! readings.

use std::sync::Arc;

use azlin_metrics::{Kind, Limits};

use crate::{
    admin_model::Workspace,
    metrics::source::{Collected, Context, Gap, Part, Source},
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
    /// How many requests it served in all (a total that only grows).
    pub served: Option<u64>,
}

/// What one runner (a machine that runs jobs) is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct RunnerReading {
    /// A short name, the label `runner`.
    pub name: String,
    pub online: bool,
    pub queue: u64,
    /// How long the last job took.
    pub job_seconds: Option<f64>,
    /// Jobs that failed, in all (a total that only grows).
    pub failed_jobs: u64,
    /// How many of the workspace's secrets the runner's jobs used.
    pub secrets_used: u64,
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
                    if let Some(n) = page.served {
                        out.put(&ctx.limits, "pages.served.count", &labels, Kind::Counter, n as f64);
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
                    out.put(&ctx.limits, "runner.offline", &labels, Kind::State, if runner.online { 0.0 } else { 1.0 });
                    out.put(&ctx.limits, "runner.queue.length", &labels, Kind::Gauge, runner.queue as f64);
                    if let Some(s) = runner.job_seconds {
                        out.put(&ctx.limits, "runner.job.seconds", &labels, Kind::Gauge, s);
                    }
                    out.put(&ctx.limits, "runner.job.failed.count", &labels, Kind::Counter, runner.failed_jobs as f64);
                    out.put(&ctx.limits, "runner.secrets.used.count", &labels, Kind::Gauge, runner.secrets_used as f64);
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
