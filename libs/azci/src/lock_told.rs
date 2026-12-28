//! The locks round the jobs of this machine, as a person reads them: how each one stands, and the one line that `azci check --machine` begins with.

use std::path::Path;

use crate::{
    lock_cases::{missing, Act, Case, Kind, Tried, Up, Wall, CASES},
    lock_tries, lock_try,
};

/// How the locks round a native job stand here.
pub fn native(root: &Path) -> Vec<(Wall, Up)> {
    Kind::Native.walls().into_iter().map(|wall| (wall, one(root, wall))).collect()
}

fn one(root: &Path, wall: Wall) -> Up {
    match wall {
        // it is round WASM jobs only
        Wall::Engine => Up::NotOffered,
        Wall::Box => lock_try::key().map_or(Up::Untried, |now| lock_tries::up(root, wall, &now, &lock_try::wanted_here())),
        Wall::Account if cfg!(target_os = "macos") => match crate::mac_box::gaps_here() {
            Ok(gaps) if gaps.iter().any(|gap| matches!(gap, crate::mac_box::Gap::NoUser(_))) => Up::NotOffered,
            Ok(_) => Up::Stands,
            Err(_) => Up::NotOffered,
        },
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
pub fn line(kind: Kind, up: &dyn Fn(Wall) -> Up) -> String {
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

/// The cases that the last try of the box saw go through, whatever azci or kernel it was made with. While there is one, no native job runs here.
pub fn faults(root: &Path) -> Vec<Case> {
    let Ok(Some(trial)) = lock_tries::read(root, Wall::Box) else { return Vec::new() };
    let out = |act: &Act| trial.acts.get(act) == Some(&Tried::GotOut);
    CASES.into_iter().filter(|case| case.acts(lock_try::lane_here().system()).iter().any(out)).collect()
}

#[cfg(test)]
#[path = "lock_told_test.rs"]
mod tests;
