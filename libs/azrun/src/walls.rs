//! What the process of an app may touch of the machine. The engine keeps an app in its folders. Behind it stand walls of the kernel, for the day the
//! engine has a fault: Landlock for files and ports, and a filter of the calls of the system for unix sockets, which Landlock does not look at (the
//! one of the runner leads to the files of every site).
//!
//! - **Starts:** the engine, once. No other program of the machine.
//! - **Reads:** its version, its runtime and the libraries of the system.
//! - **Writes:** the folders that it keeps, the one of its process, and the compiled code of the engine, which all apps share.
//! - **Unix sockets:** none with a name. A pair of joined ones is given.
//! - **Ports (from Landlock 4, Linux 6.7):** it listens on its own port, and connects to that and to the door of its database.
//!
//! What stays open: the compiled code is one folder for all apps, so what a broken engine writes there another app may run; and before Linux 6.12
//! a process may send signals to others of the same user.
//!
//! On a kernel before Linux 6.2 (Landlock 1 and 2) nothing is said when a file is cut short; before 5.19 (Landlock 1) a file is not moved from one
//! folder to another: the app gets the error of another disk and copies, as every program has to.

use std::path::{Path, PathBuf};

use azlin_sdt::sitemeta_run::Program;

use crate::{engine::package_file, mounts::MountPath, plan::Plan};

/// The walls of one process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Walls {
    pub run: Vec<PathBuf>,
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
    pub bind: Vec<u16>,
    pub connect: Vec<u16>,
}

/// What loads the libraries of a program: the system starts it in front of an engine that is not static.
pub static SYSTEM_RUN: &[&str] = &["/lib64/ld-linux-x86-64.so.2", "/lib/ld-linux-aarch64.so.1", "/lib/ld-musl-x86_64.so.1", "/lib/ld-musl-aarch64.so.1"];

/// What an engine reads of the system. Of `/proc` the numbers of the machine only: the folders of the processes hold their environments, and with
/// them the secrets of the other sites.
pub static SYSTEM_READ: &[&str] = &[
    "/lib",
    "/lib64",
    "/usr/lib",
    "/usr/lib64",
    "/etc/ld.so.cache",
    "/etc/localtime",
    "/etc/hosts",
    "/etc/resolv.conf",
    "/etc/nsswitch.conf",
    "/etc/ssl",
    "/usr/share/zoneinfo",
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/proc/stat",
    "/proc/sys/vm/overcommit_memory",
    "/sys/devices/system/cpu",
];

/// The devices that every program may use.
pub static SYSTEM_WRITE: &[&str] = &["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom"];

/// The walls of the engine `program` that runs `plan`. `port` is `None` for a job.
#[must_use]
pub fn of(program: &Path, tools: &Path, cache: &Path, plan: &Plan, mounts: &[MountPath], run_dir: &Path, port: Option<u16>) -> Walls {
    let mut read = vec![plan.tree.clone()];
    if let Program::Package { sha256, .. } = &plan.run.program {
        read.push(package_file(tools, sha256));
    }
    let mut write = vec![run_dir.to_path_buf(), cache.to_path_buf()];
    for mount in mounts {
        if mount.persist.is_some() { write.push(mount.host.clone()) } else { read.push(mount.host.clone()) }
    }
    read.dedup();
    let door = plan.relay.as_ref().and_then(|relay| relay.port);
    Walls { run: vec![program.to_path_buf()], read, write, bind: port.into_iter().collect(), connect: port.into_iter().chain(door).collect() }
}

/// What the kernel of this machine keeps, in a word for `azrun state` and `azproxy status`.
#[must_use]
pub const fn kept(version: u32) -> &'static str {
    match version {
        0 => "none",
        1..=3 => "files",
        _ => "files and ports",
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "walls_test.rs"]
mod tests;
