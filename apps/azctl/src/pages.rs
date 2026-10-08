//! The sidebar's pages, what each fetches, and the state of a fetched document - plain Rust, no
//! azul types.
//!
//! Every page shows SLOTS: a key (`"status"`, `"logs"`, ...) holding the latest document of one
//! azctl command, when it arrived, the error of the latest try, and the job fetching it now. A
//! slot keeps its document while it refetches and after a failed refetch (the page shows the
//! data and, over it, why the refresh failed).

use crate::model::{Document, Failure, Parsed};

/// The pages of the sidebar, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Page {
    #[default]
    Overview,
    Connections,
    Capacity,
    Logs,
    Disks,
    Network,
    SelfTest,
    Keys,
    Customers,
    Releases,
    Settings,
}

impl Page {
    /// Every page, in the sidebar's order.
    pub const ALL: [Page; 11] = [
        Page::Overview,
        Page::Connections,
        Page::Capacity,
        Page::Logs,
        Page::Disks,
        Page::Network,
        Page::SelfTest,
        Page::Keys,
        Page::Customers,
        Page::Releases,
        Page::Settings,
    ];

    /// The name `--screen` takes and the scripts read (`AZCTL_PAGE <name>`).
    #[must_use]
    pub fn name(self) -> &'static str {
        todo!()
    }

    /// The sidebar's label.
    #[must_use]
    pub fn title(self) -> &'static str {
        todo!()
    }

    /// The sidebar's icon (azul's Material icon names).
    #[must_use]
    pub fn icon(self) -> &'static str {
        todo!()
    }

    /// The page named `name`, any case.
    #[must_use]
    pub fn named(name: &str) -> Option<Page> {
        let _ = name;
        todo!()
    }

    /// The place in the sidebar.
    #[must_use]
    pub fn index(self) -> usize {
        todo!()
    }

    /// The page at `index`; past the end, the last one.
    #[must_use]
    pub fn at(index: usize) -> Page {
        let _ = index;
        todo!()
    }

    /// What the page fetches when it shows: each slot's key and azctl arguments.
    #[must_use]
    pub fn fetches(self, f: &Filters) -> Vec<Fetch> {
        let _ = f;
        todo!()
    }
}

/// The `--since` choices of the Logs page.
pub const LOG_SINCE: [&str; 4] = ["1h", "24h", "3d", "30d"];

/// The `--level` choices of the Logs page (`all`: none given).
pub const LOG_LEVELS: [&str; 3] = ["all", "warn", "error"];

/// The tabs of the Customers page.
pub const CUSTOMER_TABS: [&str; 3] = ["Content reports", "Incidents", "Link blocks"];

/// What the pages' own controls choose (the arguments of their fetches).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filters {
    /// An index into [`LOG_SINCE`].
    pub logs_since: usize,
    /// An index into [`LOG_LEVELS`].
    pub logs_level: usize,
    /// One node's events and its live ring ("" = every node).
    pub logs_node: String,
    /// Every report, not only the open ones.
    pub reports_all: bool,
    /// An index into [`CUSTOMER_TABS`].
    pub customers_tab: usize,
    /// The days `incident list` looks back.
    pub incident_days: u32,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            logs_since: 1,
            logs_level: 0,
            logs_node: String::new(),
            reports_all: false,
            customers_tab: 0,
            incident_days: 7,
        }
    }
}

/// A slot's key and the azctl arguments that fill it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetch {
    pub key: String,
    pub args: Vec<String>,
}

impl Fetch {
    /// A fetch of `key` with `args`.
    #[must_use]
    pub fn new(key: &str, args: &[&str]) -> Self {
        let _ = (key, args);
        todo!()
    }
}

/// How old a slot's document may be before showing its page fetches it again, seconds.
pub const STALE_SECS: i64 = 30;

/// One slot: the latest document of a command, its error, the job fetching it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Slot {
    /// The arguments of the latest fetch.
    pub args: Vec<String>,
    /// The latest document (kept while a fetch runs, and after a failed one).
    pub doc: Option<Document>,
    /// Why the latest fetch failed (cleared by a successful one).
    pub error: Option<Failure>,
    /// When the document arrived (unix seconds).
    pub fetched_at: Option<i64>,
    /// The job fetching it now.
    pub running: Option<u64>,
}

impl Slot {
    /// Job `job` fetches the slot with `args`.
    pub fn begin(&mut self, job: u64, args: Vec<String>) {
        let _ = (job, args);
        todo!()
    }

    /// Job `job` answered `parsed` at `now`; an answer of an older job than the one running is
    /// dropped. `true` when it was taken.
    pub fn finish(&mut self, job: u64, parsed: Parsed, now: i64) -> bool {
        let _ = (job, parsed, now);
        todo!()
    }

    /// Whether showing the slot's page should fetch it (never fetched, or older than
    /// [`STALE_SECS`], and no fetch running).
    #[must_use]
    pub fn stale(&self, now: i64) -> bool {
        let _ = now;
        todo!()
    }
}

#[cfg(test)]
#[path = "tests/pages_tests.rs"]
mod tests;
