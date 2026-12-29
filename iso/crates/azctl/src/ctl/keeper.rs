//! The keeper of the local environment's process-mode nodes (`azctl node-keeper`), one process beside
//! them. It does the one thing that a server's init does for an update and that a node cannot do for
//! itself: it starts the new release.
//!
//! A node of the local environment that updates writes the version into
//! [`NEXT_RELEASE`](azinit::s3d::upgrade::NEXT_RELEASE) in its folder and ends. The node cannot start
//! a program: on Linux its locks refuse that call, as they do on a server. The keeper sees the file,
//! waits until the process of the node has ended, takes the file away and starts the node again with
//! `--release VERSION`.
//!
//! A node that a test stopped or killed stays down: it left no such file.

use std::path::Path;
use std::time::{Duration, Instant};

use azinit::s3d::upgrade::{read_next_release, NEXT_RELEASE};

use super::dev::{self, DevJson, DevNode, StartAs};

/// The word azctl runs it as.
pub const ROLE: &str = "node-keeper";

/// The name of its pid file and its log in the state folder.
pub const PROCESS: &str = "keeper";

/// How often it looks at the nodes.
const EVERY: Duration = Duration::from_millis(250);

/// How long a node that wrote its file may take to end.
const ENDS_WITHIN: Duration = Duration::from_secs(30);

/// What the keeper does about one node at one look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Look {
    /// The node left no file: it runs, or somebody stopped it.
    NoUpdate,
    /// It wrote the file and has not ended yet.
    StillEnding,
    /// It wrote the file and ended: start it as this release.
    Start(String),
    /// Somebody stopped the node after it wrote the file. It stays down, and the file goes.
    Stopped,
    /// The file does not say a release.
    Unreadable(String),
}

/// The process of a node, as its pid file and the system say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeProcess {
    Runs,
    /// The pid file is there and the process is not.
    Ended,
    /// No pid file: `dev down`, `dev node stop` and a test's stop take it away.
    Stopped,
}

/// The process of the node in `dir`.
fn process_of(dir: &Path) -> NodeProcess {
    match dev::read_pid(dir, dev::NODE_ROLE) {
        Some(pid) if dev::pid_alive(pid) => NodeProcess::Runs,
        _ if dev::pid_file_kept(dir, dev::NODE_ROLE) => NodeProcess::Ended,
        _ => NodeProcess::Stopped,
    }
}

/// What to do about the node in `dir`, whose process is `process`.
fn look(dir: &Path, process: NodeProcess) -> Look {
    let version = match read_next_release(&dir.join(NEXT_RELEASE)) {
        Ok(None) => return Look::NoUpdate,
        Ok(Some(version)) => version,
        Err(why) => return Look::Unreadable(why),
    };
    match process {
        NodeProcess::Runs => Look::StillEnding,
        NodeProcess::Ended => Look::Start(version),
        NodeProcess::Stopped => Look::Stopped,
    }
}

/// Takes the file of the node in `dir` away. A file that stays would start the node again at the next
/// look, so the caller does not go on without it.
fn take(dir: &Path) -> anyhow::Result<()> {
    let file = dir.join(NEXT_RELEASE);
    std::fs::remove_file(&file).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))
}

/// One look at `node` of `dev`, and what follows from it.
fn tend(env: &DevJson, node: &DevNode, ending: &mut Ending) -> anyhow::Result<()> {
    let dir = Path::new(&node.dir);
    match look(dir, process_of(dir)) {
        Look::NoUpdate => ending.forget(&node.name),
        Look::StillEnding => {
            anyhow::ensure!(
                ending.within(&node.name, Instant::now()),
                "{} wrote {NEXT_RELEASE} more than {} s ago and still runs",
                node.name,
                ENDS_WITHIN.as_secs()
            );
        }
        Look::Start(version) => {
            ending.forget(&node.name);
            take(dir)?;
            log::info!("{}: starting as release {version}", node.name);
            let start = StartAs {
                release: Some(version),
                ..StartAs::default()
            };
            dev::spawn_node_with(env, node, &start)?;
        }
        Look::Stopped => {
            ending.forget(&node.name);
            take(dir)?;
            log::info!("{}: stopped during its update; it stays down", node.name);
        }
        Look::Unreadable(why) => {
            take(dir)?;
            anyhow::bail!("{}: {why}", node.name);
        }
    }
    Ok(())
}

/// Since when each node that wrote its file has been ending.
#[derive(Debug, Default)]
struct Ending(std::collections::BTreeMap<String, Instant>);

impl Ending {
    /// Whether `node`, seen at `now` still running with its file written, is within its time. It says so
    /// once more after each [`ENDS_WITHIN`], so that the log gets one line in that time and not four a second.
    fn within(&mut self, node: &str, now: Instant) -> bool {
        let since = *self.0.entry(node.to_string()).or_insert(now);
        if now.saturating_duration_since(since) < ENDS_WITHIN {
            return true;
        }
        self.0.insert(node.to_string(), now);
        false
    }

    fn forget(&mut self, node: &str) {
        self.0.remove(node);
    }
}

/// `azctl node-keeper`: looks after the nodes of the environment in the state folder until `dev down`
/// stops it, or until the folder is gone.
///
/// # Errors
/// An argument (it takes none).
pub fn main(args: &[String]) -> anyhow::Result<i32> {
    if let Some(other) = args.first() {
        anyhow::bail!("{ROLE} takes no argument, and got {other}");
    }
    azinit::util::logging::init("[keeper] ", azinit::util::logging::level_from_env(), true);
    let folder = dev::state_dir();
    let mut ending = Ending::default();
    while folder.is_dir() {
        // `dev up` starts the nodes before it writes dev.json, and until then there is no list of them
        if let Ok(env) = dev::load_dev() {
            for node in &env.nodes {
                if let Err(e) = tend(&env, node, &mut ending) {
                    log::error!("{e:#}");
                }
            }
        }
        std::thread::sleep(EVERY);
    }
    log::info!("{} is gone; this keeper ends", folder.display());
    Ok(0)
}

#[cfg(test)]
#[path = "keeper_tests.rs"]
mod tests;
