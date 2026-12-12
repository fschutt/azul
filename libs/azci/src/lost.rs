//! Why a node stopped answering in the middle of a step. AzCI asks it again and compares
//! what the node says about itself with what it said when the run started.

use std::{thread, time::Duration};

use crate::{
    job::Status,
    node::{self, Node},
};

/// A disk with less than this free counts as full.
const FULL_KB: u64 = 100 * 1024;
/// How often AzCI tries to reach a lost node, and how long it waits in between.
const TRIES: u32 = 3;
const BETWEEN: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Unreachable,
    Rebooted,
    OutOfMemory,
    DiskFull,
    ProcessDied,
    ConnectionDropped,
    Unknown,
}

impl Reason {
    pub fn words(self) -> &'static str {
        match self {
            Reason::Unreachable => "unreachable",
            Reason::Rebooted => "rebooted",
            Reason::OutOfMemory => "out of memory",
            Reason::DiskFull => "disk full",
            Reason::ProcessDied => "the AzCI process of the step died",
            Reason::ConnectionDropped => "the connection dropped, the node is fine",
            Reason::Unknown => "unknown",
        }
    }
}

/// What a node says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Health {
    /// A new one with every start of the machine.
    pub boot: String,
    /// Processes the kernel has killed for lack of memory since the machine started.
    pub oom_kills: Option<u64>,
    /// Free space where the jobs are.
    pub free_kb: Option<u64>,
}

/// A script for the node's shell that prints its health, one `key=value` a line. Nothing in
/// it needs root.
pub const ASK: &str = "echo boot=$(cat /proc/sys/kernel/random/boot_id 2>/dev/null); \
     echo oom=$(awk '$1 == \"oom_kill\" { print $2 }' /proc/vmstat 2>/dev/null); \
     echo free=$(df -Pk \"$HOME\" 2>/dev/null | awk 'NR == 2 { print $4 }')";

impl Health {
    pub fn parse(text: &str) -> Health {
        let value = |key: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .map(str::trim)
        };
        Health {
            boot: value("boot").unwrap_or_default().to_string(),
            oom_kills: value("oom").and_then(|v| v.parse().ok()),
            free_kb: value("free").and_then(|v| v.parse().ok()),
        }
    }
}

/// `before`: the node when the run started. `now`: the node after it was lost, `None` when
/// it does not answer. `job`: the state of the step's job on the node.
pub fn reason(before: Option<&Health>, now: Option<&Health>, job: Option<Status>) -> Reason {
    let Some(now) = now else {
        return Reason::Unreachable;
    };
    if let Some(before) = before {
        if !before.boot.is_empty() && !now.boot.is_empty() && before.boot != now.boot {
            return Reason::Rebooted;
        }
        if matches!((before.oom_kills, now.oom_kills), (Some(was), Some(is)) if is > was) {
            return Reason::OutOfMemory;
        }
    }
    if now.free_kb.is_some_and(|free| free < FULL_KB) {
        return Reason::DiskFull;
    }
    match job {
        Some(Status::Lost) => Reason::ProcessDied,
        Some(_) => Reason::ConnectionDropped,
        None => Reason::Unknown,
    }
}

/// Asks the node. A step that still runs there is cancelled: it has been given to another
/// node, and two of them must not do its work.
pub fn find_out(node: &Node, before: Option<&Health>, job: Option<&str>) -> Reason {
    let mut now = None;
    for attempt in 0..TRIES {
        if attempt > 0 {
            thread::sleep(BETWEEN);
        }
        now = node::health(node);
        if now.is_some() {
            break;
        }
    }
    let status = match (&now, job) {
        (Some(_), Some(job)) => node::job_status(node, job),
        _ => None,
    };
    let reason = reason(before, now.as_ref(), status);
    if let Some(job) = job {
        if status.is_some_and(|s| !s.is_final()) {
            node::cancel(node, job);
        }
    }
    reason
}

#[cfg(test)]
#[path = "lost_test.rs"]
mod tests;
