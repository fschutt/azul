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
    /// The cluster map: datacenter > server > disk, the pending changes and their plan, the
    /// spread of a new epoch, the Add-server wizard.
    Servers,
    /// "Is everything OK?": the check's verdict, the placement groups, the suspect disks, repair
    /// and rebalance with their triggers.
    Health,
    Network,
    SelfTest,
    Keys,
    Customers,
    Releases,
    /// The watcher's alerts: what it found and what to do, the mutes, a test alert.
    Alerts,
    /// The local test environment: start and stop it, its processes and logs, its access keys,
    /// test drives, the apps on this computer pointed at it.
    Local,
    /// Azlin's own VAT (iso/docs/TAX-PLAN.md): revenue and VAT, the returns, the DATEV export,
    /// the projection against merchants of record.
    Finance,
    /// The price ladders: the active one and the capacity it sells against, drafts, the ladder
    /// function with its charts, apply (signed), changes for existing customers.
    Prices,
    Settings,
}

impl Page {
    /// Every page, in the sidebar's order.
    pub const ALL: [Page; 17] = [
        Page::Overview,
        Page::Connections,
        Page::Capacity,
        Page::Logs,
        Page::Disks,
        Page::Servers,
        Page::Health,
        Page::Network,
        Page::SelfTest,
        Page::Keys,
        Page::Customers,
        Page::Releases,
        Page::Alerts,
        Page::Local,
        Page::Finance,
        Page::Prices,
        Page::Settings,
    ];

    /// The name `--screen` takes and the scripts read (`AZCTL_PAGE <name>`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Page::Overview => "overview",
            Page::Connections => "connections",
            Page::Capacity => "capacity",
            Page::Logs => "logs",
            Page::Disks => "disks",
            Page::Servers => "servers",
            Page::Health => "health",
            Page::Network => "network",
            Page::SelfTest => "selftest",
            Page::Keys => "keys",
            Page::Customers => "customers",
            Page::Releases => "releases",
            Page::Alerts => "alerts",
            Page::Local => "local",
            Page::Finance => "finance",
            Page::Prices => "prices",
            Page::Settings => "settings",
        }
    }

    /// The sidebar's label.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Page::Overview => "Overview",
            Page::Connections => "Connections",
            Page::Capacity => "Capacity & orders",
            Page::Logs => "Logs",
            Page::Disks => "Disks",
            Page::Servers => "Servers & disks",
            Page::Health => "Health",
            Page::Network => "Network",
            Page::SelfTest => "Self-test",
            Page::Keys => "Keys & secrets",
            Page::Customers => "Customers",
            Page::Releases => "Releases",
            Page::Alerts => "Alerts",
            Page::Local => "Local environment",
            Page::Finance => "Finance",
            Page::Prices => "Prices",
            Page::Settings => "Settings",
        }
    }

    /// The sidebar's icon (azul's Material icon names).
    #[must_use]
    pub fn icon(self) -> &'static str {
        match self {
            Page::Overview => "dashboard",
            Page::Connections => "hub",
            Page::Capacity => "storage",
            Page::Logs => "receipt_long",
            Page::Disks => "sd_storage",
            Page::Servers => "dns",
            Page::Health => "health_and_safety",
            Page::Network => "network_check",
            Page::SelfTest => "fact_check",
            Page::Keys => "vpn_key",
            Page::Customers => "support_agent",
            Page::Releases => "rocket_launch",
            Page::Alerts => "notifications_active",
            Page::Local => "computer",
            Page::Finance => "account_balance",
            Page::Prices => "sell",
            Page::Settings => "settings",
        }
    }

    /// The page named `name`, any case.
    #[must_use]
    pub fn named(name: &str) -> Option<Page> {
        let name = name.trim();
        Page::ALL
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(name))
    }

    /// The place in the sidebar.
    #[must_use]
    pub fn index(self) -> usize {
        Page::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    /// The page at `index`; past the end, the last one.
    #[must_use]
    pub fn at(index: usize) -> Page {
        Page::ALL[index.min(Page::ALL.len() - 1)]
    }

    /// What the page fetches when it shows: each slot's key and azctl arguments.
    #[must_use]
    pub fn fetches(self, f: &Filters) -> Vec<Fetch> {
        match self {
            Page::Overview => vec![
                Fetch::new("status", &["status"]),
                Fetch::new("placement", &["block", "placement"]),
            ],
            Page::Connections => vec![Fetch::new("connections", &["connections"])],
            Page::Capacity => vec![
                Fetch::new("capacity", &["capacity"]),
                Fetch::new("hetzner", &["hetzner", "status"]),
                Fetch::new("buckets", &["bucket", "list"]),
            ],
            Page::Logs => {
                let mut v = vec![logs_fetch(f), Fetch::new("audit", &["audit", "--days", "30"])];
                let node = f.logs_node.trim();
                if !node.is_empty() {
                    v.push(Fetch::new("node-logs", &["node", "logs", node]));
                    v.push(Fetch::new("node-boots", &["node", "logs", node, "--boot"]));
                }
                v
            }
            Page::Disks => vec![Fetch::new("disks", &["disks"])],
            Page::Servers => crate::servers::fetches(f),
            Page::Health => crate::health::fetches(f),
            Page::Network => vec![
                Fetch::new("failover", &["dns", "failover", "status"]),
                Fetch::new("vswitch", &["vswitch", "status"]),
                Fetch::new("dns-stale", &["dns", "stale"]),
            ],
            Page::SelfTest => Vec::new(),
            Page::Keys => vec![
                Fetch::new("secrets-status", &["secrets", "status"]),
                Fetch::new("secrets-list", &["secrets", "list"]),
                Fetch::new("cert-status", &["cert", "status"]),
            ],
            Page::Customers => match f.customers_tab {
                1 => {
                    let days = f.incident_days.max(1).to_string();
                    vec![Fetch::new(
                        "incidents",
                        &["incident", "list", "--days", days.as_str()],
                    )]
                }
                2 => vec![Fetch::new("links", &["link", "list"])],
                3 if f.payments_all => {
                    vec![Fetch::new("payments", &["payments", "list", "--all"])]
                }
                3 => vec![Fetch::new("payments", &["payments", "list"])],
                4 if f.authority_all => {
                    vec![Fetch::new("authority", &["authority", "list", "--all"])]
                }
                4 => vec![Fetch::new("authority", &["authority", "list"])],
                // cash by post: the checkouts waiting; a code is checked on demand
                5 => vec![Fetch::new("cash-list", &["payments", "cash", "list"])],
                6 => vec![Fetch::new("vouchers", &["voucher", "list"])],
                7 => vec![Fetch::new("bans", &["drives", "bans"])],
                _ if f.reports_all => vec![Fetch::new("reports", &["reports", "all"])],
                _ => vec![Fetch::new("reports", &["reports"])],
            },
            Page::Releases => vec![Fetch::new("rollout", &["rollout", "status"])],
            Page::Alerts => vec![Fetch::new("alerts", &["alerts", "list"])],
            Page::Local => vec![
                Fetch::new(QUICK_KEY, &QUICK),
                keys_fetch(f),
                Fetch::new("dev-logs", &["dev", "logs", "--lines", LOG_TAIL]),
            ],
            Page::Finance => crate::finance::fetches(f),
            Page::Prices => crate::prices::fetches(f),
            Page::Settings => vec![
                Fetch::new("config", &["config", "show"]),
                Fetch::new("dev-status", &["dev", "status"]),
                Fetch::new("node-config", &["node-config"]),
            ],
        }
    }
}

/// The Logs page's fetch: `logs --since S [--node N] [--level L]`.
fn logs_fetch(f: &Filters) -> Fetch {
    let since = LOG_SINCE[f.logs_since.min(LOG_SINCE.len() - 1)];
    let mut args = vec!["logs", "--since", since];
    let node = f.logs_node.trim();
    if !node.is_empty() {
        args.push("--node");
        args.push(node);
    }
    let level = LOG_LEVELS[f.logs_level.min(LOG_LEVELS.len() - 1)];
    if level != "all" {
        args.push("--level");
        args.push(level);
    }
    Fetch::new("logs", &args)
}

/// The slot of `dev status --quick`: the status light's, polled on every page.
pub const QUICK_KEY: &str = "dev-quick";

/// `dev status --quick`: files and pids only, a stopped environment answers too.
pub const QUICK: [&str; 3] = ["dev", "status", "--quick"];

/// How many lines of each process's log the Local environment page shows.
pub const LOG_TAIL: &str = "12";

/// The Local environment page's keys: `dev keys`, with `--show-secrets` while they are revealed.
#[must_use]
pub fn keys_fetch(f: &Filters) -> Fetch {
    if f.dev_secrets {
        Fetch::new("dev-keys", &["dev", "keys", "--show-secrets"])
    } else {
        Fetch::new("dev-keys", &["dev", "keys"])
    }
}

/// The `--since` choices of the Logs page.
pub const LOG_SINCE: [&str; 4] = ["1h", "24h", "3d", "30d"];

/// The `--level` choices of the Logs page (`all`: none given).
pub const LOG_LEVELS: [&str; 3] = ["all", "warn", "error"];

/// The tabs of the Customers page.
pub const CUSTOMER_TABS: [&str; 8] = [
    "Content reports",
    "Incidents",
    "Link blocks",
    "Payments",
    "Authority requests",
    "Cash by post",
    "Vouchers",
    "Bans",
];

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
    /// Every payment event, not only the reversals.
    pub payments_all: bool,
    /// Every authority request, the answered ones too.
    pub authority_all: bool,
    /// The test drives' secrets are shown (`dev keys --show-secrets`).
    pub dev_secrets: bool,
    /// An index into [`crate::finance::TABS`].
    pub finance_tab: usize,
    /// The UStVA's month and the OSS return's quarter the Returns tab shows.
    pub finance_month: String,
    pub finance_quarter: String,
    /// `finance project`'s flags (the Projection tab's Apply).
    pub finance_project: Vec<String>,
    /// The calculator's flags after `finance costs --model` (its Calculate).
    pub finance_model: Vec<String>,
    /// The year the Books tab shows (four digits).
    pub finance_year: String,
    /// The jurisdiction whose checklist the Abroad tab shows; "" for none.
    pub finance_code: String,
    /// An index into [`crate::prices::TABS`].
    pub prices_tab: usize,
    /// `prices compute`'s flags (the Compute tab's Compute).
    pub prices_compute: Vec<String>,
    /// An index into [`crate::servers::STEPS`]: the Add-server wizard's step.
    pub servers_step: usize,
    /// The server whose report and check the wizard shows (`server status <id>`); "" for none.
    pub servers_server: String,
    /// The next fetch of the Health page runs `check` (set by "Is everything OK?" for that one
    /// fetch: the check reads from every disk, so refreshes do not repeat it).
    pub health_check: bool,
    /// The check reads every chunk of its sampled groups (`check --deep`).
    pub health_deep: bool,
}

impl Default for Filters {
    fn default() -> Self {
        let now = crate::format::now();
        let (month, quarter) = crate::finance::default_periods(now);
        Self {
            logs_since: 1,
            logs_level: 0,
            logs_node: String::new(),
            reports_all: false,
            customers_tab: 0,
            incident_days: 7,
            payments_all: false,
            authority_all: false,
            dev_secrets: false,
            finance_tab: 0,
            finance_month: month,
            finance_quarter: quarter,
            finance_project: Vec::new(),
            finance_model: Vec::new(),
            finance_year: crate::finance::default_year(now),
            finance_code: String::new(),
            prices_tab: 0,
            prices_compute: Vec::new(),
            servers_step: 0,
            servers_server: String::new(),
            health_check: false,
            health_deep: false,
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
        Self {
            key: key.to_string(),
            args: args.iter().map(|a| (*a).to_string()).collect(),
        }
    }
}

/// How old a slot's document may be before showing its page fetches it again, seconds.
pub const STALE_SECS: i64 = 30;

/// How old `key`'s document may get before its page fetches it again: [`STALE_SECS`], or a day
/// for the pinned inputs (each read asks kernel.org and the CVE feed).
#[must_use]
pub fn max_age(key: &str) -> i64 {
    if key == crate::health::INPUTS_KEY {
        86_400
    } else {
        STALE_SECS
    }
}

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
        self.running = Some(job);
        self.args = args;
    }

    /// Job `job` answered `parsed` at `now`; an answer of an older job than the one running is
    /// dropped. `true` when it was taken.
    pub fn finish(&mut self, job: u64, parsed: Parsed, now: i64) -> bool {
        if self.running != Some(job) {
            return false;
        }
        self.running = None;
        match parsed {
            Parsed::Doc(doc) => {
                self.doc = Some(doc);
                self.error = None;
                self.fetched_at = Some(now);
            }
            Parsed::Error(f) => self.error = Some(f),
            Parsed::Bad(why) => {
                self.error = Some(Failure {
                    kind: "failed".to_string(),
                    message: why,
                    ..Failure::default()
                });
            }
        }
        true
    }

    /// The job ended without an answer (it was cancelled, or never started): the slot waits for
    /// the next fetch.
    pub fn abandon(&mut self, job: u64) {
        if self.running == Some(job) {
            self.running = None;
        }
    }

    /// Whether showing the slot's page should fetch it (never fetched, or older than
    /// [`STALE_SECS`], and no fetch running).
    #[must_use]
    pub fn stale(&self, now: i64) -> bool {
        self.stale_after(now, STALE_SECS)
    }

    /// [`Slot::stale`] with its own age limit, seconds ([`max_age`]).
    #[must_use]
    pub fn stale_after(&self, now: i64, max_age: i64) -> bool {
        if self.running.is_some() {
            return false;
        }
        match (self.fetched_at, &self.error) {
            (Some(at), _) => now - at > max_age,
            // tried and failed: the operator refreshes by hand (no retry loop)
            (None, Some(_)) => false,
            (None, None) => true,
        }
    }
}

#[cfg(test)]
#[path = "tests/pages_tests.rs"]
mod tests;
