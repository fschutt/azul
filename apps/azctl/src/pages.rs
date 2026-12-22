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
    Images,
    /// The watcher's alerts: what it found and what to do, the mutes, a test alert.
    Alerts,
    /// The local test environment: start and stop it, its processes and logs, its access keys,
    /// test drives, the apps on this computer pointed at it.
    Local,
    /// Azlin's own VAT (iso/docs/PRICES.md): revenue and VAT, the returns, the DATEV export,
    /// the projection against merchants of record.
    Finance,
    /// The price ladders: the active one and the capacity it sells against, drafts, the ladder
    /// function with its charts, apply (signed), changes for existing customers.
    Prices,
    /// Setting a new environment up: the checklist of everything it needs, each line read from its
    /// real state, and the screens that do the steps (crate::setup).
    Setup,
    Settings,
    /// How to use AzCtl, the runbooks, what can happen: Markdown, read-only.
    Runbooks,
    Help,
}

impl Page {
    /// Every page, in the sidebar's order: a page the sidebar lists as a part of another one
    /// ([`Page::host`]) right after it, the Local environment page (the light opens it) before
    /// the last group.
    pub const ALL: [Page; 21] = [
        Page::Overview,
        Page::Servers,
        Page::Disks,
        Page::Network,
        Page::Connections,
        Page::Capacity,
        Page::Customers,
        Page::Prices,
        Page::Finance,
        Page::Images,
        Page::Releases,
        Page::Keys,
        Page::Health,
        Page::SelfTest,
        Page::Alerts,
        Page::Logs,
        Page::Runbooks,
        Page::Local,
        Page::Setup,
        Page::Settings,
        Page::Help,
    ];

    /// The pages the sidebar lists, in its order ([`NAV`]): Mod+1 .. Mod+0 open the first ten.
    #[must_use]
    pub fn listed() -> Vec<Page> {
        NAV.iter().flat_map(|g| g.pages.iter().copied()).collect()
    }

    /// The listed page this one is a part of in the sidebar: Disks of Servers & disks,
    /// Connections of Network, Self-test of Health. None for a listed page and for the Local
    /// environment page, which the light in the sidebar's head opens.
    #[must_use]
    pub fn host(self) -> Option<Page> {
        match self {
            Page::Disks => Some(Page::Servers),
            Page::Connections => Some(Page::Network),
            Page::SelfTest => Some(Page::Health),
            _ => None,
        }
    }

    /// The pages the sidebar lists as parts of this one, after its own sub-pages: the page, and
    /// the one sub-page of it the row opens (none: the page itself). Disks lists only Locate:
    /// its list of disks is this page's own Disks ([`Page::alias`]).
    #[must_use]
    pub fn guests(self) -> &'static [(Page, Option<usize>)] {
        match self {
            Page::Servers => &[(Page::Disks, Some(place::DISKS_LOCATE))],
            Page::Network => &[(Page::Connections, None)],
            Page::Health => &[(Page::SelfTest, None)],
            _ => &[],
        }
    }

    /// Where a page's sub-page `section` really shows when another page shows the same: the
    /// Disks page's list of disks is Servers & disks' Disks, with the disks' tests, health and
    /// removals beside it.
    #[must_use]
    pub fn alias(self, section: usize) -> Option<(Page, usize)> {
        match (self, section) {
            (Page::Disks, place::DISKS_DISKS) => Some((Page::Servers, place::SERVERS_DISKS)),
            _ => None,
        }
    }

    /// The row of the sidebar that is marked while this page shows: its own, or its host's.
    #[must_use]
    pub fn row(self) -> Page {
        self.host().unwrap_or(self)
    }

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
            Page::Images => "images",
            Page::Alerts => "alerts",
            Page::Local => "local",
            Page::Finance => "finance",
            Page::Prices => "prices",
            Page::Setup => "setup",
            Page::Settings => "settings",
            Page::Runbooks => "runbooks",
            Page::Help => "help",
        }
    }

    /// The sidebar's label: a key of the resources (`l10n::tr` for the DOM, `l10n::t` for a
    /// title).
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Page::Overview => "azctl-page-overview",
            Page::Connections => "azctl-page-connections",
            Page::Capacity => "azctl-page-capacity",
            Page::Logs => "azctl-page-logs",
            Page::Disks => "azctl-page-disks",
            Page::Servers => "azctl-page-servers",
            Page::Health => "azctl-page-health",
            Page::Network => "azctl-page-network",
            Page::SelfTest => "azctl-page-selftest",
            Page::Keys => "azctl-page-keys",
            Page::Customers => "azctl-page-customers",
            Page::Releases => "azctl-page-releases",
            Page::Images => "azctl-page-images",
            Page::Alerts => "azctl-page-alerts",
            Page::Local => "azctl-page-local",
            Page::Finance => "azctl-page-finance",
            Page::Prices => "azctl-page-prices",
            Page::Setup => "azctl-page-setup",
            Page::Settings => "azctl-page-settings",
            Page::Runbooks => "azctl-page-runbooks",
            Page::Help => "azctl-page-help",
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
            Page::Images => "archive",
            Page::Alerts => "notifications_active",
            Page::Local => "computer",
            Page::Finance => "account_balance",
            Page::Prices => "sell",
            Page::Setup => "task_alt",
            Page::Settings => "settings",
            Page::Runbooks => "checklist",
            Page::Help => "help",
        }
    }

    /// The page's sub-pages, in the sidebar's order (none: the page is one piece).
    #[must_use]
    pub fn sections(self) -> &'static [Section] {
        match self {
            Page::Capacity => &CAPACITY_SECTIONS,
            Page::Logs => &LOGS_SECTIONS,
            Page::Servers => &SERVERS_SECTIONS,
            Page::Keys => &KEYS_SECTIONS,
            Page::Help => &HELP_SECTIONS,
            Page::Network => &NETWORK_SECTIONS,
            Page::Settings => &SETTINGS_SECTIONS,
            Page::Customers => &CUSTOMER_SECTIONS,
            Page::Finance => &FINANCE_SECTIONS,
            Page::Prices => &PRICES_SECTIONS,
            Page::Disks => &DISKS_SECTIONS,
            Page::Images => &IMAGES_SECTIONS,
            Page::Setup => &crate::setup::SECTIONS,
            _ => &[],
        }
    }

    /// The id stem of the sidebar's group of sub-pages (`customers-tab`: the scripts click
    /// a sub-page by its words inside it).
    #[must_use]
    pub fn tab_id(self) -> String {
        format!("{}-tab", self.name())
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
            Page::Capacity => {
                let mut v = vec![
                    Fetch::new(CAPACITY_MAP_KEY, &["map", "show"]),
                    Fetch::new("capacity", &["capacity"]),
                ];
                if f.providers {
                    v.push(Fetch::new("providers", &["providers", "status"]));
                }
                v.push(Fetch::new("buckets", &["bucket", "list"]));
                v
            }
            Page::Logs => {
                let mut v = vec![logs_fetch(f), Fetch::new("audit", &["audit", "--days", "30"])];
                let node = f.logs_node.trim();
                if !node.is_empty() {
                    v.push(Fetch::new("node-logs", &["node", "logs", node]));
                    v.push(Fetch::new("node-boots", &["node", "logs", node, "--boot"]));
                }
                v
            }
            Page::Disks => vec![
                Fetch::new("disks", &["disks"]),
                Fetch::new(crate::servers::LIFE_KEY, &["disk", "life"]),
            ],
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
                place::CUSTOMERS_INCIDENTS => {
                    let days = f.incident_days.max(1).to_string();
                    vec![Fetch::new(
                        "incidents",
                        &["incident", "list", "--days", days.as_str()],
                    )]
                }
                place::CUSTOMERS_LINKS => vec![Fetch::new("links", &["link", "list"])],
                place::CUSTOMERS_PAYMENTS if f.payments_all => {
                    vec![Fetch::new("payments", &["payments", "list", "--all"])]
                }
                place::CUSTOMERS_PAYMENTS => vec![Fetch::new("payments", &["payments", "list"])],
                place::CUSTOMERS_AUTHORITY if f.authority_all => {
                    vec![Fetch::new("authority", &["authority", "list", "--all"])]
                }
                place::CUSTOMERS_AUTHORITY => vec![Fetch::new("authority", &["authority", "list"])],
                // cash by post: the checkouts waiting; a code is checked on demand
                place::CUSTOMERS_CASH => vec![Fetch::new("cash-list", &["payments", "cash", "list"])],
                place::CUSTOMERS_VOUCHERS => vec![Fetch::new("vouchers", &["voucher", "list"])],
                place::CUSTOMERS_BANS => vec![Fetch::new("bans", &["drives", "bans"])],
                _ if f.reports_all => vec![Fetch::new("reports", &["reports", "all"])],
                _ => vec![Fetch::new("reports", &["reports"])],
            },
            Page::Releases => vec![Fetch::new("rollout", &["rollout", "status"])],
            Page::Alerts => vec![
                Fetch::new("alerts", &["alerts", "list"]),
                Fetch::new("silences", &["alerts", "silence", "list"]),
            ],
            Page::Local => vec![
                Fetch::new(QUICK_KEY, &QUICK),
                keys_fetch(f),
                Fetch::new("dev-logs", &["dev", "logs", "--lines", LOG_TAIL]),
                // the storage view: polled while the page shows a running environment
                Fetch::new(crate::moves::REBALANCE_KEY, &crate::moves::REBALANCE),
                // the Local stack card: each part's state
                Fetch::new(crate::stackcard::STATUS_KEY, &crate::stackcard::STATUS),
            ],
            Page::Finance => crate::finance::fetches(f),
            Page::Prices => crate::prices::fetches(f),
            Page::Settings => {
                let mut v = vec![
                    Fetch::new("config", &["config", "show"]),
                    Fetch::new("dev-status", &["dev", "status"]),
                    Fetch::new("node-config", &["node-config"]),
                    // Local testing: what the local settings find on this machine
                    Fetch::new(crate::localtest::REPORT_KEY, &["dev", "settings"]),
                ];
                // Setup: the checklist reads what the Setup page's checklist reads
                if f.section(Page::Settings) == SETTINGS_SETUP {
                    v.extend(crate::setup::checklist_fetches(f));
                }
                v
            }
            Page::Setup => crate::setup::fetches(f),
            Page::Images => vec![
                Fetch::new("images", &["image", "list"]),
                Fetch::new("profiles", &["profile", "list"]),
                Fetch::new("release-key", &["release", "key", "status"]),
                Fetch::new("approvers", &["approvers", "list"]),
            ],
            Page::Help | Page::Runbooks => Vec::new(),
        }
    }
}

/// A group of the sidebar: its heading (a key of the resources; none: no heading) and its
/// pages.
#[derive(Debug, Clone, Copy)]
pub struct NavGroup {
    pub title: Option<&'static str>,
    pub pages: &'static [Page],
}

/// The sidebar, in the usual order of an admin console: the overview, the infrastructure, the
/// customers and their money, the software, security, operations, then setup, settings and help
/// at the bottom. Disks, Connections and Self-test are parts of the page they belong to
/// ([`Page::guests`]); the Local environment page opens from the light in the sidebar's head.
pub const NAV: [NavGroup; 7] = [
    NavGroup { title: None, pages: &[Page::Overview] },
    NavGroup { title: Some("azctl-nav-infrastructure"), pages: &[Page::Servers, Page::Network, Page::Capacity] },
    NavGroup { title: Some("azctl-nav-money"), pages: &[Page::Customers, Page::Prices, Page::Finance] },
    NavGroup { title: Some("azctl-nav-software"), pages: &[Page::Images, Page::Releases] },
    NavGroup { title: Some("azctl-nav-security"), pages: &[Page::Keys] },
    NavGroup { title: Some("azctl-nav-operations"), pages: &[Page::Health, Page::Alerts, Page::Logs, Page::Runbooks] },
    NavGroup { title: None, pages: &[Page::Setup, Page::Settings, Page::Help] },
];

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
/// The slot keys of the local environment's own commands (`azctl dev ...`): `dev-status`,
/// `dev-logs`, `dev-keys`, [`QUICK_KEY`].
pub const LOCAL_SLOT_PREFIX: &str = "dev-";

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

/// The Capacity page's own copy of the map (the stage ladder): a slot of its own, so the Servers
/// page's map keeps its own fetch and marker.
pub const CAPACITY_MAP_KEY: &str = "capacity-map";

/// The Images page: the images, the hardware profiles, the release key and the approvers.
pub const IMAGES_SECTIONS: [Section; 3] = [
    section("images", "azctl-images-section-images"),
    section("profiles", "azctl-images-section-profiles"),
    section("keys", "azctl-images-section-keys"),
];

/// The Disks page: the disks, and Locate (where an object's chunks or a disk's shards lie).
pub const DISKS_SECTIONS: [Section; 2] = [
    section("disks", "azctl-disks-section-disks"),
    section("locate", "azctl-disks-section-locate"),
];

/// What the Disks page's boxes show: every disk, the problems, the burn-ins, the drains.
pub const DISK_FILTERS: [&str; 4] = [
    "azctl-disks-filter-all",
    "azctl-disks-filter-problems",
    "azctl-disks-filter-burn-in",
    "azctl-disks-filter-draining",
];

/// The Disks page's views: boxes, the sortable table.
pub const DISK_VIEWS: [&str; 2] = ["azctl-disks-view-boxes", "azctl-disks-view-table"];

/// The place of the sub-page `name` among `sections`, worked out when the program is built: a
/// sub-page that was renamed or removed does not compile, and one moved by an insertion before it
/// is still found. Everything that opens a sub-page by its place (a button, a runbook step, a
/// key) takes it from [`place`], never from a number (A1-12).
///
/// # Panics
/// At build time, when no sub-page of `sections` has that name.
#[must_use]
pub const fn index_of(sections: &[Section], name: &str) -> usize {
    let wanted = name.as_bytes();
    let mut i = 0;
    while i < sections.len() {
        let have = sections[i].name.as_bytes();
        if have.len() == wanted.len() {
            let mut j = 0;
            let mut same = true;
            while j < have.len() {
                if have[j] != wanted[j] {
                    same = false;
                    break;
                }
                j += 1;
            }
            if same {
                return i;
            }
        }
        i += 1;
    }
    panic!("no sub-page of that name")
}

/// A sub-page: the sidebar lists it under its page, and the page shows only its part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Section {
    /// The name in the row's id (`nav-customers-payments`).
    pub name: &'static str,
    /// The row's words: a key of the resources.
    pub title: &'static str,
}

const fn section(name: &'static str, title: &'static str) -> Section {
    Section { name, title }
}

/// The Capacity & orders page's sub-pages (`Filters::capacity_tab`).
pub const CAPACITY_SECTIONS: [Section; 4] = [
    section("fill", "azctl-capacity-section-fill"),
    section("growth", "azctl-capacity-section-orders"),
    section("providers", "azctl-capacity-section-providers"),
    section("buckets", "azctl-capacity-section-buckets"),
];

/// The Logs page's sub-pages (`Filters::logs_tab`).
pub const LOGS_SECTIONS: [Section; 3] = [
    section("events", "azctl-logs-section-events"),
    section("node", "azctl-logs-section-node"),
    section("audit", "azctl-logs-section-audit"),
];

/// The Servers & disks page's sub-pages (`Filters::servers_tab`).
pub const SERVERS_SECTIONS: [Section; 3] = [
    section("map", "azctl-servers-section-map"),
    section("disks", "azctl-servers-section-disks"),
    section("add", "azctl-servers-section-add"),
];

/// The Help page's parts (`Filters::help_tab`).
pub const HELP_SECTIONS: [Section; 3] = [
    section("using", "azctl-help-section-using"),
    section("happen", "azctl-help-section-happen"),
    section("architecture", "azctl-help-section-architecture"),
];

/// The Network page's sub-pages (`Filters::network_tab`).
pub const NETWORK_SECTIONS: [Section; 5] = [
    section("checks", "azctl-network-section-checks"),
    section("speed", "azctl-network-section-speed"),
    section("failover", "azctl-network-section-failover"),
    section("firewalls", "azctl-network-section-firewalls"),
    section("stale", "azctl-network-section-stale"),
];

/// The Settings page's sub-pages (`Filters::settings_tab`).
pub const SETTINGS_SECTIONS: [Section; 7] = [
    section("azctl", "azctl-settings-section-azctl"),
    section("environment", "azctl-settings-section-environment"),
    section("dns", "azctl-settings-section-dns"),
    section("knobs", "azctl-settings-section-knobs"),
    section("appearance", "azctl-settings-section-appearance"),
    section("local", "azctl-settings-section-local"),
    section("setup", "azctl-settings-section-setup"),
];

/// Settings > Setup: the setup checklist ([`SETTINGS_SECTIONS`]' index).
pub const SETTINGS_SETUP: usize = place::SETTINGS_SETUP;

/// The Keys & secrets page's sub-pages (`Filters::keys_tab`).
pub const KEYS_SECTIONS: [Section; 4] = [
    section("keys", "azctl-keys-section-keys"),
    section("repo", "azctl-keys-section-repo"),
    section("certs", "azctl-keys-section-certs"),
    section("tokens", "azctl-keys-section-tokens"),
];

/// The Customers page's sub-pages (`Filters::customers_tab` indexes them).
pub const CUSTOMER_SECTIONS: [Section; 8] = [
    section("reports", "azctl-customers-reports"),
    section("incidents", "azctl-customers-incidents"),
    section("links", "azctl-customers-links"),
    section("payments", "azctl-customers-payments"),
    section("authority", "azctl-customers-authority"),
    section("cash", "azctl-customers-cash"),
    section("vouchers", "azctl-customers-vouchers"),
    section("bans", "azctl-customers-bans"),
];

/// The Finance page's sub-pages (`Filters::finance_tab`).
pub const FINANCE_SECTIONS: [Section; 7] = [
    section("overview", "azctl-finance-overview"),
    section("returns", "azctl-finance-returns"),
    section("evidence", "azctl-finance-evidence"),
    section("projection", "azctl-finance-projection"),
    section("costs", "azctl-finance-costs"),
    section("books", "azctl-finance-books"),
    section("abroad", "azctl-finance-abroad"),
];

/// The Prices page's sub-pages (`Filters::prices_tab`).
pub const PRICES_SECTIONS: [Section; 3] = [
    section("ladder", "azctl-prices-ladder"),
    section("compute", "azctl-prices-compute"),
    section("changes", "azctl-prices-changes"),
];

/// The sub-pages other code opens by their place, each found by its name ([`index_of`]).
pub mod place {
    use super::{
        index_of, CAPACITY_SECTIONS, CUSTOMER_SECTIONS, DISKS_SECTIONS, FINANCE_SECTIONS,
        HELP_SECTIONS, IMAGES_SECTIONS, KEYS_SECTIONS, LOGS_SECTIONS, NETWORK_SECTIONS,
        PRICES_SECTIONS, SERVERS_SECTIONS, SETTINGS_SECTIONS,
    };
    use crate::setup::SECTIONS as SETUP_SECTIONS;

    pub const SERVERS_MAP: usize = index_of(&SERVERS_SECTIONS, "map");
    pub const SERVERS_DISKS: usize = index_of(&SERVERS_SECTIONS, "disks");
    pub const SERVERS_ADD: usize = index_of(&SERVERS_SECTIONS, "add");

    pub const KEYS_KEYS: usize = index_of(&KEYS_SECTIONS, "keys");
    pub const KEYS_REPO: usize = index_of(&KEYS_SECTIONS, "repo");
    pub const KEYS_CERTS: usize = index_of(&KEYS_SECTIONS, "certs");
    pub const KEYS_TOKENS: usize = index_of(&KEYS_SECTIONS, "tokens");

    pub const LOGS_EVENTS: usize = index_of(&LOGS_SECTIONS, "events");
    pub const LOGS_NODE: usize = index_of(&LOGS_SECTIONS, "node");
    pub const LOGS_AUDIT: usize = index_of(&LOGS_SECTIONS, "audit");

    pub const DISKS_DISKS: usize = index_of(&DISKS_SECTIONS, "disks");
    pub const DISKS_LOCATE: usize = index_of(&DISKS_SECTIONS, "locate");

    pub const CAPACITY_FILL: usize = index_of(&CAPACITY_SECTIONS, "fill");
    pub const CAPACITY_GROWTH: usize = index_of(&CAPACITY_SECTIONS, "growth");
    pub const CAPACITY_PROVIDERS: usize = index_of(&CAPACITY_SECTIONS, "providers");
    pub const CAPACITY_BUCKETS: usize = index_of(&CAPACITY_SECTIONS, "buckets");

    pub const NETWORK_CHECKS: usize = index_of(&NETWORK_SECTIONS, "checks");
    pub const NETWORK_SPEED: usize = index_of(&NETWORK_SECTIONS, "speed");
    pub const NETWORK_FAILOVER: usize = index_of(&NETWORK_SECTIONS, "failover");
    pub const NETWORK_FIREWALLS: usize = index_of(&NETWORK_SECTIONS, "firewalls");
    pub const NETWORK_STALE: usize = index_of(&NETWORK_SECTIONS, "stale");

    pub const IMAGES_IMAGES: usize = index_of(&IMAGES_SECTIONS, "images");
    pub const IMAGES_PROFILES: usize = index_of(&IMAGES_SECTIONS, "profiles");
    pub const IMAGES_KEYS: usize = index_of(&IMAGES_SECTIONS, "keys");

    pub const PRICES_LADDER: usize = index_of(&PRICES_SECTIONS, "ladder");
    pub const PRICES_COMPUTE: usize = index_of(&PRICES_SECTIONS, "compute");
    pub const PRICES_CHANGES: usize = index_of(&PRICES_SECTIONS, "changes");

    pub const CUSTOMERS_REPORTS: usize = index_of(&CUSTOMER_SECTIONS, "reports");
    pub const CUSTOMERS_INCIDENTS: usize = index_of(&CUSTOMER_SECTIONS, "incidents");
    pub const CUSTOMERS_LINKS: usize = index_of(&CUSTOMER_SECTIONS, "links");
    pub const CUSTOMERS_PAYMENTS: usize = index_of(&CUSTOMER_SECTIONS, "payments");
    pub const CUSTOMERS_AUTHORITY: usize = index_of(&CUSTOMER_SECTIONS, "authority");
    pub const CUSTOMERS_CASH: usize = index_of(&CUSTOMER_SECTIONS, "cash");
    pub const CUSTOMERS_VOUCHERS: usize = index_of(&CUSTOMER_SECTIONS, "vouchers");
    pub const CUSTOMERS_BANS: usize = index_of(&CUSTOMER_SECTIONS, "bans");

    pub const FINANCE_OVERVIEW: usize = index_of(&FINANCE_SECTIONS, "overview");
    pub const FINANCE_RETURNS: usize = index_of(&FINANCE_SECTIONS, "returns");
    pub const FINANCE_EVIDENCE: usize = index_of(&FINANCE_SECTIONS, "evidence");
    pub const FINANCE_PROJECTION: usize = index_of(&FINANCE_SECTIONS, "projection");
    pub const FINANCE_COSTS: usize = index_of(&FINANCE_SECTIONS, "costs");
    pub const FINANCE_BOOKS: usize = index_of(&FINANCE_SECTIONS, "books");
    pub const FINANCE_ABROAD: usize = index_of(&FINANCE_SECTIONS, "abroad");

    pub const SETTINGS_AZCTL: usize = index_of(&SETTINGS_SECTIONS, "azctl");
    pub const SETTINGS_ENVIRONMENT: usize = index_of(&SETTINGS_SECTIONS, "environment");
    pub const SETTINGS_DNS: usize = index_of(&SETTINGS_SECTIONS, "dns");
    pub const SETTINGS_KNOBS: usize = index_of(&SETTINGS_SECTIONS, "knobs");
    pub const SETTINGS_APPEARANCE: usize = index_of(&SETTINGS_SECTIONS, "appearance");
    pub const SETTINGS_LOCAL: usize = index_of(&SETTINGS_SECTIONS, "local");
    pub const SETTINGS_SETUP: usize = index_of(&SETTINGS_SECTIONS, "setup");

    pub const HELP_USING: usize = index_of(&HELP_SECTIONS, "using");
    pub const HELP_HAPPEN: usize = index_of(&HELP_SECTIONS, "happen");

    pub const SETUP_CHECKLIST: usize = index_of(&SETUP_SECTIONS, "checklist");
    pub const SETUP_CONTROL: usize = index_of(&SETUP_SECTIONS, "control");
    pub const SETUP_TABLES: usize = index_of(&SETUP_SECTIONS, "tables");
    pub const SETUP_STORE: usize = index_of(&SETUP_SECTIONS, "store");
    pub const SETUP_SECRETS: usize = index_of(&SETUP_SECTIONS, "secrets");
    pub const SETUP_ENCRYPTION: usize = index_of(&SETUP_SECTIONS, "encryption");
    pub const SETUP_MAP_KEY: usize = index_of(&SETUP_SECTIONS, "map-key");
    pub const SETUP_RELEASE_KEYS: usize = index_of(&SETUP_SECTIONS, "release-keys");
    pub const SETUP_HARDWARE: usize = index_of(&SETUP_SECTIONS, "hardware");
    pub const SETUP_ALERTS: usize = index_of(&SETUP_SECTIONS, "alerts");
    pub const SETUP_BOOT_MEDIA: usize = index_of(&SETUP_SECTIONS, "boot-media");
    pub const SETUP_CERTIFICATES: usize = index_of(&SETUP_SECTIONS, "certificates");
    pub const SETUP_CLOUD: usize = index_of(&SETUP_SECTIONS, "cloud");
    pub const SETUP_BACKUPS: usize = index_of(&SETUP_SECTIONS, "backups");
    pub const SETUP_RESTORE_DRILL: usize = index_of(&SETUP_SECTIONS, "restore-drill");
    pub const SETUP_DNS: usize = index_of(&SETUP_SECTIONS, "dns");
    pub const SETUP_PAYMENTS: usize = index_of(&SETUP_SECTIONS, "payments");
    pub const SETUP_VOUCHERS: usize = index_of(&SETUP_SECTIONS, "vouchers");
    pub const SETUP_PROVIDERS: usize = index_of(&SETUP_SECTIONS, "providers");
}

/// What the pages' own controls choose (the arguments of their fetches).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filters {
    /// An index into [`LOG_SINCE`].
    pub logs_since: usize,
    /// An index into [`LOG_LEVELS`].
    pub logs_level: usize,
    /// One node's events and its live ring ("" = every node).
    pub logs_node: String,
    /// An index into [`LOGS_SECTIONS`].
    pub logs_tab: usize,
    /// An index into [`CAPACITY_SECTIONS`].
    pub capacity_tab: usize,
    /// An index into [`KEYS_SECTIONS`].
    pub keys_tab: usize,
    /// An index into [`NETWORK_SECTIONS`].
    pub network_tab: usize,
    /// An index into [`SETTINGS_SECTIONS`].
    pub settings_tab: usize,
    /// The Disks page's sub-page: 0 the disks, 1 Locate.
    pub disks_tab: usize,
    /// The Images page's sub-page: 0 images, 1 profiles, 2 the key and approvers.
    pub images_tab: usize,
    /// The Disks page: 0 all, 1 problems, 2 burn-in, 3 draining.
    pub disks_filter: usize,
    /// The Disks page: 0 boxes, 1 the table.
    pub disks_view: usize,
    /// An index into [`HELP_SECTIONS`].
    pub help_tab: usize,
    /// Every report, not only the open ones.
    pub reports_all: bool,
    /// An index into [`CUSTOMER_SECTIONS`].
    pub customers_tab: usize,
    /// The days `incident list` looks back.
    pub incident_days: u32,
    /// Every payment event, not only the reversals.
    pub payments_all: bool,
    /// Every authority request, the answered ones too.
    pub authority_all: bool,
    /// The test drives' secrets are shown (`dev keys --show-secrets`).
    pub dev_secrets: bool,
    /// An index into [`FINANCE_SECTIONS`].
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
    /// An index into [`PRICES_SECTIONS`].
    pub prices_tab: usize,
    /// An index into [`crate::setup::SECTIONS`]: the checklist, or a setup screen.
    pub setup_tab: usize,
    /// `prices compute`'s flags (the Compute tab's Compute).
    pub prices_compute: Vec<String>,
    /// An index into [`SERVERS_SECTIONS`].
    pub servers_tab: usize,
    /// An index into [`crate::servers::STEPS`]: the Add-server wizard's step.
    pub servers_step: usize,
    /// The server whose report and check the wizard shows (`server status <id>`); "" for none.
    pub servers_server: String,
    /// The next fetch of the Health page runs `check` (set by "Is everything OK?" for that one
    /// fetch: the check reads from every disk, so refreshes do not repeat it).
    pub health_check: bool,
    /// The check reads every chunk of its sampled groups (`check --deep`).
    pub health_deep: bool,
    /// The environment has a provider with an API set up (`netops::providers_set_up`): its
    /// servers are asked for and its cards show. Without one, asking would only fail.
    pub providers: bool,
}

impl Default for Filters {
    fn default() -> Self {
        let now = crate::format::now();
        let (month, quarter) = crate::finance::default_periods(now);
        Self {
            logs_since: 1,
            logs_level: 0,
            logs_node: String::new(),
            logs_tab: 0,
            capacity_tab: 0,
            keys_tab: 0,
            network_tab: 0,
            settings_tab: 0,
            disks_tab: 0,
            images_tab: 0,
            disks_filter: 0,
            disks_view: 0,
            help_tab: 0,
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
            setup_tab: 0,
            prices_compute: Vec::new(),
            servers_tab: 0,
            servers_step: 0,
            servers_server: String::new(),
            providers: false,
            health_check: false,
            health_deep: false,
        }
    }
}

impl Filters {
    /// The sub-page of `page` shown now (0 for a page without any).
    #[must_use]
    pub fn section(&self, page: Page) -> usize {
        let n = page.sections().len();
        let i = match page {
            Page::Capacity => self.capacity_tab,
            Page::Keys => self.keys_tab,
            Page::Network => self.network_tab,
            Page::Settings => self.settings_tab,
            Page::Help => self.help_tab,
            Page::Logs => self.logs_tab,
            Page::Servers => self.servers_tab,
            Page::Customers => self.customers_tab,
            Page::Finance => self.finance_tab,
            Page::Prices => self.prices_tab,
            Page::Disks => self.disks_tab,
            Page::Images => self.images_tab,
            Page::Setup => self.setup_tab,
            _ => 0,
        };
        i.min(n.saturating_sub(1))
    }

    /// Shows sub-page `index` of `page` (past the end: the last).
    pub fn set_section(&mut self, page: Page, index: usize) {
        let n = page.sections().len();
        if n == 0 {
            return;
        }
        let i = index.min(n - 1);
        match page {
            Page::Capacity => self.capacity_tab = i,
            Page::Keys => self.keys_tab = i,
            Page::Network => self.network_tab = i,
            Page::Settings => self.settings_tab = i,
            Page::Help => self.help_tab = i,
            Page::Logs => self.logs_tab = i,
            Page::Servers => self.servers_tab = i,
            Page::Customers => self.customers_tab = i,
            Page::Finance => self.finance_tab = i,
            Page::Prices => self.prices_tab = i,
            Page::Disks => self.disks_tab = i,
            Page::Images => self.images_tab = i,
            Page::Setup => self.setup_tab = i,
            _ => {}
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
                    kind: azctl::api::kinds::FAILED.to_string(),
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
