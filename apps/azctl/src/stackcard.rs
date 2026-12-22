//! The Local page's Local stack card - plain Rust, no azul types: the whole local stack as one
//! thing (the databases, the relay, the storage servers and their services, the Workers), started
//! and stopped from one card. Its checkboxes follow Settings > Local testing until the person
//! changes one; Start all asks for the page's shape (a preset or Custom, processes or VMs) with the
//! changed parts on top; each part shows its state, its address, its log and a restart; "Check it
//! works" buys storage through the payment sandbox and says in plain words whether it worked;
//! "Open AzDrive" starts AzDrive as test profile A or B, whose secrets stay in the profile's own
//! keyring file. Wipe goes ahead only once the person typed the word.
//!
//! Every button is a command line of the linked azctl library (`dev stack ...`), run as the page's
//! other local changes are; the plan the checkboxes make comes from the library too
//! ([`StackCard::plan`]), so the card says before a start which part this computer cannot run.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use azctl::api::{
    CheckOutcome, Component, CustomStart, LocalStack, PartState, Preset, StackRequest, StackState,
    TestProfile,
};
use azctl::localcfg::LocalConfig;

use crate::l10n::{t, t_args, Arg};
use crate::local::{self, StartChoice};

/// The slot of the stack's status.
pub const STATUS_KEY: &str = "dev-stack";

/// `dev stack status`: each part's state from its processes.
pub const STATUS: [&str; 3] = ["dev", "stack", "status"];

/// How many lines of a part's log the card shows.
pub const LOG_LINES: usize = 30;

/// A button of the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackAct {
    /// A part's checkbox.
    Toggle(Component),
    Start,
    Stop,
    /// Wipe: the typed confirmation opens.
    WipeAsk,
    WipeCancel,
    /// Wipe once the word is typed.
    WipeConfirm,
    Restart(Component),
    /// A part's log shows (or hides again).
    Log(Component),
    Check,
    OpenAzdrive(TestProfile),
}

/// A plan made: of which request, under which settings, and what it came to.
type Planned = (StackRequest, LocalConfig, Result<LocalStack, String>);

/// What the card keeps between layouts.
#[derive(Debug, Default)]
pub struct StackCard {
    /// The checkboxes the person changed; a part not here follows Local testing.
    pub chosen: BTreeMap<Component, bool>,
    /// Wipe's typed confirmation is open.
    pub wiping: bool,
    /// The part whose log shows.
    pub log: Option<Component>,
    /// The last plan: of which request, under which settings. A plan looks at this computer
    /// (what each part needs), so it is made once per change, not on every layout.
    planned: RefCell<Option<Planned>>,
}

impl StackCard {
    /// The plan of `req` under the settings `cfg`: each part on or off, and why one this computer
    /// cannot run is left out; or why the start cannot go ahead.
    pub fn plan(&self, cfg: &LocalConfig, req: &StackRequest) -> Result<LocalStack, String> {
        if let Some((r, c, p)) = self.planned.borrow().as_ref() {
            if r == req && c == cfg {
                return p.clone();
            }
        }
        let io = azctl::Io::new(Vec::new(), Vec::new()).with_local(cfg.clone());
        let p = azctl::api::stack_plan(io, req).map_err(|f| f.message);
        *self.planned.borrow_mut() = Some((req.clone(), cfg.clone(), p.clone()));
        p
    }
}

/// The parts the stack does not run without: their checkboxes stay on.
#[must_use]
pub fn is_fixed(c: Component) -> bool {
    c.required()
}

/// Whether Local testing turns `c` on.
#[must_use]
pub fn default_on(cfg: &LocalConfig, c: Component) -> bool {
    if is_fixed(c) {
        return true;
    }
    match c.role() {
        Some(r) => cfg.services.on(r),
        None => match c {
            Component::AppsDb => cfg.stack.apps_db_on(),
            Component::Watcher => cfg.stack.watcher_on(),
            Component::Meet => cfg.stack.meet_on(),
            _ => true,
        },
    }
}

/// Whether `c`'s checkbox is ticked: the person's choice, else what the running stack runs
/// (`running`), else Local testing's.
#[must_use]
pub fn checked(
    cfg: &LocalConfig,
    chosen: &BTreeMap<Component, bool>,
    running: Option<&LocalStack>,
    c: Component,
) -> bool {
    if is_fixed(c) {
        return true;
    }
    if let Some(on) = chosen.get(&c) {
        return *on;
    }
    running.map_or_else(|| default_on(cfg, c), |s| s.on(c))
}

/// The start the card asks for: the page's shape (`choice`; Custom's `nodes` and `layout`), the
/// servers as VMs or processes, and the parts whose checkbox differs from Local testing.
///
/// # Errors
/// Custom's fields as the Start checks them.
pub fn request(
    cfg: &LocalConfig,
    chosen: &BTreeMap<Component, bool>,
    choice: StartChoice,
    vms: bool,
    nodes: &str,
    layout: &str,
) -> Result<StackRequest, String> {
    let (preset, custom) = match choice {
        StartChoice::Preset(p) => (p, None),
        StartChoice::Custom => {
            let r = local::custom_request(vms, nodes, layout)?;
            (
                Preset::Stage0,
                Some(CustomStart {
                    nodes: r.nodes,
                    layout: r.layout,
                    disks_per_node: r.disks_per_node,
                }),
            )
        }
    };
    let differs = |on: bool| -> Vec<Component> {
        Component::ALL
            .into_iter()
            .filter(|c| !is_fixed(*c))
            .filter(|c| chosen.get(c) == Some(&on) && default_on(cfg, *c) != on)
            .collect()
    };
    Ok(StackRequest {
        preset,
        custom,
        vms,
        with: differs(true),
        without: differs(false),
        check: false,
        token_worker: None,
    })
}

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn keys(parts: &[Component]) -> String {
    parts.iter().map(|c| c.key()).collect::<Vec<_>>().join(",")
}

/// Start all: `dev stack up` with the request's shape and parts.
#[must_use]
pub fn start_args(r: &StackRequest) -> Vec<String> {
    let mut a = words(&[
        "dev",
        "stack",
        "up",
        if r.vms { "--vms" } else { "--processes" },
    ]);
    match &r.custom {
        Some(c) => {
            if let Some(n) = c.nodes {
                a.extend(["--nodes".to_string(), n.to_string()]);
            }
            if let Some(l) = &c.layout {
                a.extend(["--layout".to_string(), l.clone()]);
            }
            if let Some(d) = c.disks_per_node {
                a.extend(["--disks-per-node".to_string(), d.to_string()]);
            }
        }
        None => a.extend(["--preset".to_string(), r.preset.name().to_string()]),
    }
    if !r.with.is_empty() {
        a.extend(["--with".to_string(), keys(&r.with)]);
    }
    if !r.without.is_empty() {
        a.extend(["--without".to_string(), keys(&r.without)]);
    }
    if r.check {
        a.push("--check".to_string());
    }
    a
}

/// Stop: every part; the data stays.
#[must_use]
pub fn stop_args() -> Vec<String> {
    words(&["dev", "stack", "down"])
}

/// Wipe, after the typed word: every part, and its data.
#[must_use]
pub fn wipe_args() -> Vec<String> {
    words(&["dev", "stack", "wipe", "--yes"])
}

#[must_use]
pub fn restart_args(c: Component) -> Vec<String> {
    words(&["dev", "stack", "restart", c.key()])
}

#[must_use]
pub fn check_args() -> Vec<String> {
    words(&["dev", "stack", "check"])
}

#[must_use]
pub fn open_args(p: TestProfile) -> Vec<String> {
    words(&["dev", "stack", "open-azdrive", "--profile", p.key()])
}

/// The word Wipe asks for, in the window's language.
#[must_use]
pub fn wipe_word() -> String {
    t("azctl-stack-wipe-word")
}

/// Whether `typed` is the word (case and spaces aside).
#[must_use]
pub fn wipe_ready(typed: &str) -> bool {
    let word = wipe_word().to_lowercase();
    !word.is_empty() && typed.trim().to_lowercase() == word
}

/// Why Start all cannot act: a stack runs already, or the plan's reason (`problems`).
#[must_use]
pub fn start_blocked(state: StackState, problems: Option<&str>) -> Option<String> {
    if matches!(
        state,
        StackState::Running | StackState::Starting | StackState::Degraded
    ) {
        return Some(t("azctl-stack-runs-already"));
    }
    problems.map(|why| t_args("azctl-stack-cannot-start", &[("why", Arg::from(why))]))
}

/// Why Stop cannot act: nothing runs.
#[must_use]
pub fn stop_blocked(state: StackState) -> Option<String> {
    (state == StackState::Stopped).then(|| t("azctl-stack-nothing-runs"))
}

/// Why "Check it works" cannot act: the stack does not run.
#[must_use]
pub fn check_blocked(state: StackState) -> Option<String> {
    (!matches!(state, StackState::Running | StackState::Degraded))
        .then(|| t("azctl-stack-check-needs-running"))
}

/// Why "Open AzDrive" cannot act: the stack does not run.
#[must_use]
pub fn open_blocked(state: StackState) -> Option<String> {
    (!matches!(state, StackState::Running | StackState::Degraded))
        .then(|| t("azctl-stack-open-needs-running"))
}

/// The check in plain words: whether it worked, and what it did or where it stopped.
#[must_use]
pub fn check_words(c: &CheckOutcome) -> (bool, String) {
    match c.first_failure() {
        None if c.steps.is_empty() => (false, t("azctl-stack-check-nothing")),
        None => (
            true,
            t_args(
                "azctl-stack-check-works",
                &[("n", Arg::from(i64::try_from(c.steps.len()).unwrap_or(0)))],
            ),
        ),
        Some(f) => (
            false,
            t_args(
                "azctl-stack-check-fails",
                &[
                    ("step", Arg::from(f.name.as_str())),
                    ("why", Arg::from(f.detail.as_str())),
                ],
            ),
        ),
    }
}

/// A part's name.
#[must_use]
pub fn part_name(c: Component) -> String {
    t(match c {
        Component::ControlDb => "azctl-stack-part-control-db",
        Component::Relay => "azctl-stack-part-relay",
        Component::FaultProxy => "azctl-stack-part-fault-proxy",
        Component::Storage => "azctl-stack-part-storage",
        Component::LoadBalancer => "azctl-stack-part-load-balancer",
        Component::LocalCa => "azctl-stack-part-local-ca",
        Component::PaymentSandbox => "azctl-stack-part-payment-sandbox",
        Component::TokenServer => "azctl-stack-part-token-server",
        Component::AppsDb => "azctl-stack-part-apps-db",
        Component::Watcher => "azctl-stack-part-watcher",
        Component::Meet => "azctl-stack-part-meet",
    })
}

/// What a part is for, in a sentence: its checkbox's tooltip.
#[must_use]
pub fn part_tip(c: Component) -> String {
    t(match c {
        Component::ControlDb => "azctl-stack-part-control-db-tip",
        Component::Relay => "azctl-stack-part-relay-tip",
        Component::FaultProxy => "azctl-stack-part-fault-proxy-tip",
        Component::Storage => "azctl-stack-part-storage-tip",
        Component::LoadBalancer => "azctl-stack-part-load-balancer-tip",
        Component::LocalCa => "azctl-stack-part-local-ca-tip",
        Component::PaymentSandbox => "azctl-stack-part-payment-sandbox-tip",
        Component::TokenServer => "azctl-stack-part-token-server-tip",
        Component::AppsDb => "azctl-stack-part-apps-db-tip",
        Component::Watcher => "azctl-stack-part-watcher-tip",
        Component::Meet => "azctl-stack-part-meet-tip",
    })
}

/// A part's state in a word.
#[must_use]
pub fn part_state_words(s: PartState) -> String {
    t(match s {
        PartState::Off => "azctl-stack-part-state-off",
        PartState::Stopped => "azctl-stack-part-state-stopped",
        PartState::Starting => "azctl-stack-part-state-starting",
        PartState::Running => "azctl-stack-part-state-running",
        PartState::Failed => "azctl-stack-part-state-failed",
    })
}

/// The whole stack's state in words.
#[must_use]
pub fn stack_state_words(s: StackState) -> String {
    t(match s {
        StackState::Stopped => "azctl-stack-state-stopped",
        StackState::Starting => "azctl-stack-state-starting",
        StackState::Running => "azctl-stack-state-running",
        StackState::Degraded => "azctl-stack-state-degraded",
        StackState::Failed => "azctl-stack-state-failed",
    })
}

/// The last `n` lines of the log at `path` (its last 64 KiB looked at); none when there is no
/// log yet.
#[must_use]
pub fn tail(path: &Path, n: usize) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    const WINDOW: u64 = 64 * 1024;
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(WINDOW);
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(from)).is_err() || f.read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().collect();
    // a window that starts mid-file starts mid-line
    if from > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    lines[lines.len().saturating_sub(n)..]
        .iter()
        .map(|l| (*l).to_string())
        .collect()
}

#[cfg(test)]
#[path = "tests/stackcard_tests.rs"]
mod tests;
