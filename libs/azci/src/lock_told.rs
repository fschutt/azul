//! The locks round the jobs of this machine, in the words that a person reads. Example: "2 of 3 locks: this server offers no virtualization".

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    lock_cases::{missing, Act, Case, Kind, Tried, Up, Wall, CASES},
    lock_tries, lock_try,
};

/// This file in the folder of a job says which locks it had. The steps of the job cannot see that folder.
const FILE: &str = "locks.json";
const MOST_BYTES: u64 = 4096;

/// The locks round one job at the time it started. The page of the job shows them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Locks {
    pub kind: Kind,
    pub walls: Vec<(Wall, Up)>,
}

impl Locks {
    /// The locks that a native job has on this machine now.
    pub fn native(root: &Path) -> Locks {
        Locks { kind: Kind::Native, walls: Kind::Native.walls().into_iter().map(|wall| (wall, one(root, wall))).collect() }
    }

    /// The locks as one line. A lock that is missing in the list counts as untested.
    pub fn line(&self) -> String {
        line(self.kind, &|wall| self.walls.iter().find(|(one, _)| *one == wall).map_or(Up::Untried, |(_, up)| *up))
    }

    /// Writes them into the folder of the job.
    pub fn keep(&self, job: &Path) -> Result<(), String> {
        let (file, text) = (job.join(FILE), serde_json::to_string(self).map_err(|e| e.to_string())?);
        crate::private::write(&file, text).map_err(|e| crate::fsio::io_error(&file, &e))
    }

    /// Reads the locks of a job. `None`: the job has no such file, or one that this azci cannot read.
    pub fn of_job(job: &Path) -> Option<Locks> {
        serde_json::from_str(&crate::fsio::read_text_capped(&job.join(FILE), MOST_BYTES).ok()?).ok()
    }
}

fn one(root: &Path, wall: Wall) -> Up {
    match wall {
        // a native job runs outside of the engine
        Wall::Engine => Up::NotOffered,
        Wall::Box => lock_try::key().map_or(Up::Untried, |now| lock_tries::up(root, wall, &now, &lock_try::wanted_here())),
        Wall::Account if cfg!(target_os = "macos") => match crate::mac_box::gaps_here() {
            Ok(gaps) if gaps.iter().any(|gap| matches!(gap, crate::mac_box::Gap::NoUser(_))) => Up::NotOffered,
            Ok(_) => Up::Stands,
            Err(_) => Up::NotOffered,
        },
        Wall::Account => account(&crate::native_setup::credentials_here(), &groups()),
        // azci does not test the virtual machine itself yet, so the most it can say is "untested"
        Wall::VirtualMachine if Path::new("/dev/kvm").exists() => Up::Untried,
        Wall::VirtualMachine => Up::NotOffered,
    }
}

/// Whoever is in one of these groups can become root without the password of another person. Example: `docker` can start a container that writes
/// to the whole disk.
static OF_ROOT: [&str; 7] = ["root", "sudo", "wheel", "docker", "lxd", "libvirt", "disk"];

/// The account of azci counts as a lock when it has no keys of a person and no way to become root.
fn account(keys: &[String], groups: &[String]) -> Up {
    let own = keys.is_empty() && !groups.iter().any(|group| OF_ROOT.contains(&group.as_str()));
    if own { Up::Stands } else { Up::NotOffered }
}

/// The names of the groups that this process is in.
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

/// The line with the count, and the reason for each lock that is missing.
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

/// The cases where the last test of the box got through. This box starts no job while the list has an entry, also after an update of azci or of
/// the kernel, until a new test finds the lock closed.
pub fn faults(root: &Path) -> Vec<Case> {
    let Ok(Some(trial)) = lock_tries::read(root, Wall::Box) else { return Vec::new() };
    let out = |act: &Act| trial.acts.get(act) == Some(&Tried::GotOut);
    CASES.into_iter().filter(|case| case.acts(lock_try::lane_here().system()).iter().any(out)).collect()
}

#[cfg(test)]
#[path = "lock_told_test.rs"]
mod tests;
