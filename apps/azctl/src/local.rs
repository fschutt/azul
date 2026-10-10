//! The local test environment as AzCtl shows it - plain Rust, no azul types: the status light
//! (always in the sidebar) from `dev status --quick` and the start or stop running now, and the
//! arguments of the buttons that need no confirm (Start, Stop, Create test drive, Open AzDrive).
//! Teardown with its data, deleting a test drive and pointing the apps on this computer at the
//! local environment (or back) are plans with a confirm ([`crate::actions`]).

use crate::model::{DevStatusDoc, Failure};

/// What the light says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalState {
    /// Not asked yet.
    Unknown,
    /// AzCtl has no azctl to ask.
    NoAzctl,
    Stopped,
    Starting,
    Stopping,
    Running,
    /// It runs, but a process of it is down.
    Degraded,
    /// The last start failed (or azctl could not tell).
    Failed,
}

impl LocalState {
    /// The word scripts read (`AZCTL_LOCAL <word> <up>/<total>`).
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            LocalState::Unknown => "unknown",
            LocalState::NoAzctl => "no-azctl",
            LocalState::Stopped => "stopped",
            LocalState::Starting => "starting",
            LocalState::Stopping => "stopping",
            LocalState::Running => "running",
            LocalState::Degraded => "degraded",
            LocalState::Failed => "failed",
        }
    }

    /// Whether the environment is up (its keys, its drives, "use local" make sense).
    #[must_use]
    pub fn runs(self) -> bool {
        matches!(self, LocalState::Running | LocalState::Degraded)
    }

    /// Whether Start is the button to offer (else Stop).
    #[must_use]
    pub fn startable(self) -> bool {
        matches!(
            self,
            LocalState::Stopped | LocalState::Failed | LocalState::Unknown
        )
    }

    /// Whether a start or a stop runs now (neither button acts).
    #[must_use]
    pub fn busy(self) -> bool {
        matches!(self, LocalState::Starting | LocalState::Stopping)
    }
}

/// The status light.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Light {
    pub state: LocalState,
    pub nodes_up: i64,
    pub nodes_total: i64,
    /// "Local environment: running (3 of 3 nodes)" (the status bar, the Local environment page).
    pub text: String,
    /// "Running, 3 of 3 nodes": the sidebar's words under its caption.
    pub short: String,
    /// Why it failed, what is down.
    pub detail: Option<String>,
}

impl Light {
    /// The marker line's rest: `<word> <up>/<total>`.
    #[must_use]
    pub fn marker(&self) -> String {
        format!("{} {}/{}", self.state.word(), self.nodes_up, self.nodes_total)
    }
}

/// The light from the latest `dev status --quick` (`quick`), the error of its latest fetch
/// (`error`), whether AzCtl runs a start (`starting`) or a stop (`stopping`) now, and whether it
/// has an azctl at all.
#[must_use]
pub fn light(
    quick: Option<&DevStatusDoc>,
    error: Option<&Failure>,
    starting: bool,
    stopping: bool,
    azctl: bool,
) -> Light {
    let (up, total) = quick.map_or((0, 0), nodes_of);
    let (state, detail) = if !azctl {
        (
            LocalState::NoAzctl,
            Some("AzCtl found no azctl to start it with (Settings)".to_string()),
        )
    } else if stopping {
        (LocalState::Stopping, None)
    } else if starting {
        (LocalState::Starting, None)
    } else {
        match (quick, error) {
            (Some(d), _) => match d.state.as_str() {
                "running" => (LocalState::Running, None),
                "degraded" => (LocalState::Degraded, Some(down_words(d))),
                "starting" => (LocalState::Starting, None),
                "failed" => (LocalState::Failed, d.failure.clone()),
                "stopped" => (LocalState::Stopped, None),
                // an azctl from before the light: the environment runs when it has nodes
                _ if total > 0 && up == total => (LocalState::Running, None),
                _ if total > 0 => (LocalState::Degraded, Some(down_words(d))),
                _ => (LocalState::Stopped, None),
            },
            (None, Some(f)) if f.kind == "no_environment" => (LocalState::Stopped, None),
            (None, Some(f)) => (LocalState::Failed, Some(f.message.clone())),
            (None, None) => (LocalState::Unknown, None),
        }
    };
    let short = match state {
        LocalState::Unknown => "Checking\u{2026}".to_string(),
        LocalState::NoAzctl => "No azctl".to_string(),
        LocalState::Stopped => "Stopped".to_string(),
        LocalState::Starting => "Starting\u{2026}".to_string(),
        LocalState::Stopping => "Stopping\u{2026}".to_string(),
        LocalState::Running => format!("Running, {up} of {total} nodes"),
        LocalState::Degraded => format!("{up} of {total} nodes up"),
        LocalState::Failed => "Failed".to_string(),
    };
    let text = match state {
        LocalState::Unknown => "Local environment: checking\u{2026}".to_string(),
        LocalState::NoAzctl => "Local environment: no azctl".to_string(),
        LocalState::Stopped => "Local environment: stopped".to_string(),
        LocalState::Starting => "Local environment: starting\u{2026}".to_string(),
        LocalState::Stopping => "Local environment: stopping\u{2026}".to_string(),
        LocalState::Running => format!("Local environment: running ({up} of {total} nodes)"),
        LocalState::Degraded => format!("Local environment: {up} of {total} nodes up"),
        LocalState::Failed => "Local environment: failed".to_string(),
    };
    Light {
        state,
        nodes_up: up,
        nodes_total: total,
        text,
        short,
        detail,
    }
}

/// The nodes up and in all (an azctl from before the counts: counted from its nodes).
fn nodes_of(d: &DevStatusDoc) -> (i64, i64) {
    if d.nodes_total > 0 || d.nodes.is_empty() {
        return (d.nodes_up, d.nodes_total);
    }
    let up = d.nodes.iter().filter(|n| n.alive).count();
    (
        i64::try_from(up).unwrap_or(0),
        i64::try_from(d.nodes.len()).unwrap_or(0),
    )
}

/// "n3 and the token server are down".
fn down_words(d: &DevStatusDoc) -> String {
    let mut down: Vec<String> = d
        .nodes
        .iter()
        .filter(|n| !n.alive)
        .map(|n| n.name.clone())
        .collect();
    down.extend(
        d.services
            .iter()
            .filter(|s| s.pid.is_some() && !s.alive)
            .map(|s| service_title(&s.name).to_string()),
    );
    match down.as_slice() {
        [] => "a process is down".to_string(),
        [one] => format!("{one} is down"),
        [rest @ .., last] => format!("{} and {last} are down", rest.join(", ")),
    }
}

/// A service's name for people.
#[must_use]
pub fn service_title(name: &str) -> &str {
    match name {
        "sqld" => "the control plane (sqld)",
        "lb" => "the load balancer",
        "token" => "the token server",
        "proxy" => "the fault proxy",
        other => other,
    }
}

/// The most nodes a local environment takes.
pub const MAX_NODES: u32 = 12;

/// Start: `dev up --processes|--vms --nodes N --layout k+m`.
///
/// # Errors
/// A node count that is not a whole number from 1 to [`MAX_NODES`], a layout that is not `k+m`,
/// a layout whose `k+m` is not the node count.
pub fn up_args(vms: bool, nodes: &str, layout: &str) -> Result<Vec<String>, String> {
    let n: u32 = nodes
        .trim()
        .parse()
        .map_err(|_| format!("the node count {nodes:?} is not a whole number"))?;
    if !(1..=MAX_NODES).contains(&n) {
        return Err(format!("1 to {MAX_NODES} nodes, not {n}"));
    }
    let layout = layout.trim();
    let (k, m) = layout
        .split_once('+')
        .and_then(|(k, m)| Some((k.trim().parse::<u32>().ok()?, m.trim().parse::<u32>().ok()?)))
        .ok_or_else(|| format!("the layout {layout:?} is not k+m (2+1, 4+2)"))?;
    if k == 0 {
        return Err("a layout needs at least one data piece (k)".to_string());
    }
    if k + m != n {
        return Err(format!("a {k}+{m} block has {} nodes, not {n}", k + m));
    }
    let mode = if vms { "--vms" } else { "--processes" };
    Ok(vec![
        "dev".to_string(),
        "up".to_string(),
        mode.to_string(),
        "--nodes".to_string(),
        n.to_string(),
        "--layout".to_string(),
        format!("{k}+{m}"),
    ])
}

/// Stop (the data stays until the next start): `dev down`.
#[must_use]
pub fn down_args() -> Vec<String> {
    vec!["dev".to_string(), "down".to_string()]
}

/// Create test drive: `dev drive create --tier T --name N`.
///
/// # Errors
/// A missing tier or name.
pub fn drive_create_args(tier: &str, name: &str) -> Result<Vec<String>, String> {
    let (tier, name) = (tier.trim(), name.trim());
    if tier.is_empty() {
        return Err("the tier is missing (100GB, 1TB)".to_string());
    }
    if name.is_empty() {
        return Err("the drive needs a name".to_string());
    }
    Ok(["dev", "drive", "create", "--tier", tier, "--name", name]
        .iter()
        .map(|s| (*s).to_string())
        .collect())
}

/// Open AzDrive: `dev open-azdrive`.
#[must_use]
pub fn open_azdrive_args() -> Vec<String> {
    vec!["dev".to_string(), "open-azdrive".to_string()]
}

/// Whether a job's label is the local environment's start (`dev up ...`).
#[must_use]
pub fn is_start(label: &str) -> bool {
    label == "dev up" || label.starts_with("dev up ")
}

/// Whether a job's label is the local environment's stop (`dev down ...`).
#[must_use]
pub fn is_stop(label: &str) -> bool {
    label == "dev down" || label.starts_with("dev down ")
}

/// Whether "Use local everywhere" is on: AzCtl works on dev and the shared config names the local
/// environment (the apps' built-in default being local is not enough: use-local still has
/// something to write, and the way back nothing to undo).
#[must_use]
pub fn everywhere(env: Option<&str>, quick: Option<&DevStatusDoc>) -> bool {
    env == Some("dev")
        && quick
            .and_then(|d| d.apps_config.as_ref())
            .is_some_and(|a| a.names_local)
}

#[cfg(test)]
#[path = "tests/local_tests.rs"]
mod tests;
