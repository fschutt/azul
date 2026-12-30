//! What the process of an app may touch of the machine. The engine keeps an app in its folders. Behind it stand walls of the kernel, for the day the
//! engine has a fault, and no app starts on a system without them ([`crate::engine::may_start`]): on Linux Landlock for files and ports, and a filter
//! of the calls of the system for unix sockets, which Landlock does not look at (the one of the runner leads to the files of every site). A Mac has
//! walls of its own ([`crate::walls_mac`]).
//!
//! - **Starts:** the engine, once. No other program of the machine.
//! - **Reads:** its version, its runtime with the compiled code of it, and the libraries of the system.
//! - **Writes:** the folders that it keeps, and the one of its process, where the code is that it compiles ([`crate::compiled`]).
//! - **Unix sockets:** none with a name. A pair of joined ones is given.
//! - **Ports:** it listens on its own port on 127.0.0.1, and connects to the doors that the proxy has for it there. The runner makes both calls for it after a
//!   look at the address ([`azlin_syscalls::ways`]), on every kernel, and the engine asks the same before that ([`crate::ways`]). From Landlock 4 on (Linux 6.7)
//!   the kernel has a rule for the ports as well, for the case that the filter of the calls fails.
//! - **Signals:** to itself. Landlock keeps them inside from its version 6 on (Linux 6.12), and a second filter of the calls does it before that. The host of
//!   the server functions has no such filter on an older kernel, because it ends its sandboxes with a signal; each sandbox has one.
//!
//! On a kernel before Linux 6.2 (Landlock 1 and 2) nothing is said when a file is cut short by its path, so that call is closed on every kernel; an open
//! file is cut as before. Before 5.19 (Landlock 1) a file is not moved from one folder to another: the app gets the error of another disk and copies, as
//! every program has to.

use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
};

use azlin_sdt::sitemeta_run::Program;

use crate::{
    engine::package_file,
    mounts::{self, MountPath},
    plan::Plan,
    ways,
};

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
pub fn of(program: &Path, tools: &Path, plan: &Plan, mounts: &[MountPath], run_dir: &Path, port: Option<u16>) -> Walls {
    let mut read = vec![plan.tree.clone()];
    if let Program::Package { sha256, .. } = &plan.run.program {
        read.push(package_file(tools, sha256));
    }
    // Both lie in a folder of the runner. Nothing inside of `own` has a rule of its own: the app may put a link in its place, and the rule would be for
    // the folder it leads to.
    let mut write = vec![mounts::own(run_dir)];
    read.push(mounts::given(run_dir));
    for mount in mounts {
        if mount.persist.is_some() { write.push(mount.host.clone()) } else { read.push(mount.host.clone()) }
    }
    read.dedup();
    Walls { run: vec![program.to_path_buf()], read, write, bind: port.into_iter().collect(), connect: ways::doors(plan) }
}

/// The file and the words that start `program`: on a Mac behind `walls`. On Linux the child puts them on itself, before its program begins
/// ([`crate::sys::own_group`]).
///
/// # Errors
///
/// The error of the system for a path that is not there.
pub fn line(program: &str, args: &[String], walls: Option<&Walls>) -> io::Result<(PathBuf, Vec<OsString>)> {
    #[cfg(target_os = "macos")]
    if let Some(walls) = walls {
        return crate::walls_mac::line(Path::new(program), args, walls);
    }
    let _ = walls;
    Ok((PathBuf::from(program), args.iter().map(OsString::from).collect()))
}

#[cfg(all(test, target_os = "linux"))]
#[path = "walls_test.rs"]
mod tests;
