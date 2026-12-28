//! The locks round the jobs of this machine, as a person reads them: how each one stands, and the one line that `azci check --machine` begins with.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    lock_cases::{missing, stands, Act, Case, Kind, Lane, Stands, Tried, Up, Wall, CASES},
    lock_tries, lock_try,
};

/// The file of a job with the locks round it, in the folder of the job. azci writes it, and no step of the job sees that folder.
const FILE: &str = "locks.json";
const MOST_BYTES: u64 = 4096;

/// The locks round one job, as they stood when it started. Its page shows them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Locks {
    pub kind: Kind,
    pub walls: Vec<(Wall, Up)>,
}

impl Locks {
    /// How the locks round a native job stand here.
    pub fn native(root: &Path) -> Locks {
        Locks { kind: Kind::Native, walls: Kind::Native.walls().into_iter().map(|wall| (wall, one(root, wall))).collect() }
    }

    /// The one line for a person. A lock that the list does not name counts as one that was not tried.
    pub fn line(&self) -> String {
        line(self.kind, &|wall| self.walls.iter().find(|(one, _)| *one == wall).map_or(Up::Untried, |(_, up)| *up))
    }

    /// Notes them in the folder of the job.
    pub fn keep(&self, job: &Path) -> Result<(), String> {
        let (file, text) = (job.join(FILE), serde_json::to_string(self).map_err(|e| e.to_string())?);
        crate::private::write(&file, text).map_err(|e| crate::fsio::io_error(&file, &e))
    }

    /// Those that were noted for a job; `None` for a job without the note, or with one that this azci does not know.
    pub fn of_job(job: &Path) -> Option<Locks> {
        serde_json::from_str(&crate::fsio::read_text_capped(&job.join(FILE), MOST_BYTES).ok()?).ok()
    }
}

fn one(root: &Path, wall: Wall) -> Up {
    match wall {
        // it is round WASM jobs only
        Wall::Engine => Up::NotOffered,
        Wall::Box => lock_try::key().map_or(Up::Untried, |now| lock_tries::up(root, wall, &now, &lock_try::wanted(Lane::LinuxBox))),
        Wall::Account => account(&crate::native_setup::credentials_here(), &groups()),
        // the one who builds the machines keeps their try; its key is not known here
        Wall::VirtualMachine if Path::new("/dev/kvm").exists() => Up::Untried,
        Wall::VirtualMachine => Up::NotOffered,
    }
}

/// Groups whose members get to root without a password of somebody else.
static OF_ROOT: [&str; 7] = ["root", "sudo", "wheel", "docker", "lxd", "libvirt", "disk"];

/// The account of azci is a lock when nothing of a person is in it and no way leads from it to root.
fn account(keys: &[String], groups: &[String]) -> Up {
    let own = keys.is_empty() && !groups.iter().any(|group| OF_ROOT.contains(&group.as_str()));
    if own { Up::Stands } else { Up::NotOffered }
}

/// The names of the groups of this process.
fn groups() -> Vec<String> {
    let read = |path: &str| crate::fsio::read_text_capped(Path::new(path), 1 << 20).unwrap_or_default();
    let (status, all) = (read("/proc/self/status"), read("/etc/group"));
    let held: Vec<&str> = status.lines().find_map(|line| line.strip_prefix("Groups:")).unwrap_or("").split_whitespace().collect();
    let named = |line: &str| {
        let mut parts = line.split(':');
        let (name, id) = (parts.next()?, parts.nth(1)?);
        held.contains(&id).then(|| name.to_string())
    };
    all.lines().filter_map(named).collect()
}

/// The first line: how many of the locks stand, and why the others do not.
fn line(kind: Kind, up: &dyn Fn(Wall) -> Up) -> String {
    let all = kind.walls().len();
    let missing = missing(kind, up);
    let why: Vec<&str> = missing.iter().filter_map(|(wall, up)| words(*wall, *up)).collect();
    let count = format!("{} of {all} locks", all - missing.len());
    if why.is_empty() { count } else { format!("{count}: {}", why.join("; ")) }
}

fn words(wall: Wall, up: Up) -> Option<&'static str> {
    match (wall, up) {
        (_, Up::Stands) => None,
        (Wall::Engine, Up::NotOffered) => Some("there is no engine here"),
        (Wall::Engine, Up::Untried) => Some("the engine was not tried here"),
        (Wall::Engine, Up::Fault) => Some("the engine let something through"),
        (Wall::Box, Up::NotOffered) => Some("this system has no box for jobs"),
        (Wall::Box, Up::Untried) => Some("the box was not tried here"),
        (Wall::Box, Up::Fault) => Some("the box let something through"),
        (Wall::Account, Up::NotOffered) => Some("azci has no account of its own here"),
        (Wall::Account, Up::Untried) => Some("the account of azci was not tried here"),
        (Wall::Account, Up::Fault) => Some("the account of azci has too many rights"),
        (Wall::VirtualMachine, Up::NotOffered) => Some("this server offers no virtualization"),
        (Wall::VirtualMachine, Up::Untried) => Some("the virtual machine was not tried here"),
        (Wall::VirtualMachine, Up::Fault) => Some("the virtual machine let something through"),
    }
}

/// What `azci check --machine` says of the locks round native jobs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    pub locks: Locks,
    /// When this azci tried the box since the machine started. `None`: it did not.
    pub tried_ms: Option<u64>,
    pub cases: Vec<(Case, Stands)>,
}

/// The locks round native jobs here, with what the last try of the box says of each case. An act that got through counts whichever azci tried it, one
/// that was refused only for this azci and this start of the machine.
pub fn told(root: &Path) -> Told {
    let trial = lock_tries::read(root, Wall::Box).ok().flatten();
    let now = lock_try::key().ok();
    let counts = trial.as_ref().filter(|trial| Some(&trial.key) == now.as_ref());
    let said = |act: Act| {
        let got_out = trial.as_ref().and_then(|trial| trial.acts.get(&act)).copied().filter(|tried| *tried == Tried::GotOut);
        got_out.or_else(|| counts?.acts.get(&act).copied())
    };
    Told { locks: Locks::native(root), tried_ms: counts.map(|trial| trial.tried_ms), cases: CASES.into_iter().map(|case| (case, stands(Lane::LinuxBox, case, &said))).collect() }
}

/// The cases that the last try of the box saw go through, whatever azci or kernel it was made with. While there is one, no native job runs here.
pub fn faults(root: &Path) -> Vec<Case> {
    let Ok(Some(trial)) = lock_tries::read(root, Wall::Box) else { return Vec::new() };
    let out = |act: &Act| trial.acts.get(act) == Some(&Tried::GotOut);
    CASES.into_iter().filter(|case| case.acts(Lane::LinuxBox.system()).iter().any(out)).collect()
}

#[cfg(test)]
#[path = "lock_told_test.rs"]
mod tests;
