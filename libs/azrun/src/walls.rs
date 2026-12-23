//! What the process of an app may touch of the machine. The engine keeps an app in its folders. Behind it stand walls of the kernel, for the day the
//! engine has a fault: Landlock for files and ports, and a filter of the calls of the system for unix sockets, which Landlock does not look at (the
//! one of the runner leads to the files of every site).
//!
//! - **Starts:** the engine, once. No other program of the machine.
//! - **Reads:** its version, its runtime and the libraries of the system.
//! - **Writes:** the folders that it keeps, the one of its process, and the compiled code of the engine, which all apps share.
//! - **Unix sockets:** none with a name. A pair of joined ones is given.
//! - **Ports (from Landlock 4, Linux 6.7):** it listens on its own port, and connects to that and to the doors of its
//!   database and of its other ways out.
//!
//! What stays open: the compiled code is one folder for all apps, so what a broken engine writes there another app may run; and before Linux 6.12
//! a process may send signals to others of the same user.
//!
//! On a kernel before Linux 6.2 (Landlock 1 and 2) nothing is said when a file is cut short; before 5.19 (Landlock 1) a file is not moved from one
//! folder to another: the app gets the error of another disk and copies, as every program has to.

use std::path::{Path, PathBuf};

use azlin_sdt::sitemeta_run::Program;

use crate::{engine::package_file, mounts::MountPath, outside::Outside, plan::Plan};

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
    let doors = plan.relay.as_ref().and_then(|relay| relay.port).into_iter().chain(plan.outside.iter().flat_map(Outside::ports));
    Walls { run: vec![program.to_path_buf()], read, write, bind: port.into_iter().collect(), connect: port.into_iter().chain(doors).collect() }
}

/// What the kernel keeps each app of a runner to.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// The apps run as plain programs, without an engine: no walls are asked for.
    NotAsked,
    /// The kernel gives no Landlock: an app has the walls of its engine only.
    EngineOnly,
    /// Its own files (Landlock 1 to 3).
    Files,
    /// Its own files and its own ports (from Landlock 4 on).
    FilesAndPorts,
}

impl Kept {
    pub const ALL: [Kept; 4] = [Kept::NotAsked, Kept::EngineOnly, Kept::Files, Kept::FilesAndPorts];

    /// What a kernel with this version of Landlock keeps; 0 is a kernel without it.
    pub const fn of_landlock(version: u32) -> Kept {
        match version {
            0 => Kept::EngineOnly,
            1..=3 => Kept::Files,
            4.. => Kept::FilesAndPorts,
        }
    }

    /// The word in the state of the runner.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Kept::NotAsked => "not asked",
            Kept::EngineOnly => "engine only",
            Kept::Files => "files",
            Kept::FilesAndPorts => "files and ports",
        }
    }

    /// The one with this word; `None` is a word that this version does not know, and never a good answer.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Kept> {
        Kept::ALL.into_iter().find(|kept| kept.word() == word)
    }

    /// The sentence for the log of the runner and the status of the proxy.
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Kept::NotAsked => "none: the apps run without an engine",
            Kept::EngineOnly => "of the engine only: this kernel gives no Landlock (Linux 5.13 or newer has it)",
            Kept::Files => "the kernel keeps each app to its own files (from Linux 6.7 on to its own ports too)",
            Kept::FilesAndPorts => "the kernel keeps each app to its own files and ports",
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "walls_test.rs"]
mod tests;
