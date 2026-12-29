//! The lock of an engine on Linux: what is made before the fork, and what the new process puts on itself before it becomes the engine.

use std::{
    ffi::CString,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{ffi::OsStrExt, process::CommandExt},
    },
    path::Path,
    process::Command,
};

use azlin_syscalls::{
    linux::{self, Ear, Watching},
    ways::{self, Internet, Ways},
    Local, Signals, Sockets, Who,
};

use super::{Lock, Net, Reach, Refusal};

/// What loads the libraries of a program: the system starts it in front of an engine that is not static.
static LOADERS: [&str; 4] = ["/lib64/ld-linux-x86-64.so.2", "/lib/ld-linux-aarch64.so.1", "/lib/ld-musl-x86_64.so.1", "/lib/ld-musl-aarch64.so.1"];

/// What an engine reads of the system. Of `/proc` the numbers of the machine only: the folders of the processes hold their environments.
static SYSTEM: [&str; 16] = [
    "/lib",
    "/lib64",
    "/usr/lib",
    "/usr/lib64",
    "/etc/ld.so.cache",
    "/etc/localtime",
    "/etc/hosts",
    "/etc/resolv.conf",
    "/etc/nsswitch.conf",
    "/etc/ssl/certs",
    "/usr/share/zoneinfo",
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/proc/stat",
    "/proc/sys/vm/overcommit_memory",
    "/sys/devices/system/cpu",
];

static DEVICES: [&str; 4] = ["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom"];

/// `struct landlock_ruleset_attr`, `struct landlock_path_beneath_attr`, `struct landlock_net_port_attr`.
#[repr(C)]
struct Handled {
    files: u64,
    net: u64,
    scoped: u64,
}
#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    parent: RawFd,
}

const EXECUTE: u64 = 1;
const READ_FILE: u64 = 1 << 2;
const READ: u64 = READ_FILE | 1 << 3;
const RUN: u64 = EXECUTE | READ_FILE;
/// All but devices (6 and 11) and starting a program.
const WRITE: u64 = READ | 1 << 1 | 1 << 4 | 1 << 5 | 1 << 7 | 1 << 8 | 1 << 9 | 1 << 10 | 1 << 12 | 1 << 13 | 1 << 14 | 1 << 15;
/// What a rule for one file can hold: start, write, read, cut, and the calls of a device.
const OF_A_FILE: u64 = EXECUTE | 1 << 1 | READ_FILE | 1 << 14 | 1 << 15;
/// Listening on a TCP port and connecting to one.
const TCP: u64 = 0b11;

pub fn lock() -> Result<Lock, Refusal> {
    crate::landlock::abi_version().map(|landlock| Lock::Linux { landlock }).ok_or(Refusal::NoLandlock)
}

/// Every right on files that a version knows.
fn rights(version: u32) -> u64 {
    (1u64 << match version {
        0 | 1 => 13,
        2 => 14,
        3 | 4 => 15,
        _ => 16,
    }) - 1
}

/// An empty rule set, which refuses all files, from version 4 on also TCP, and from version 6 on signals to processes outside. `allow` opens single
/// folders in it.
fn begun(version: u32) -> io::Result<OwnedFd> {
    let handled = Handled { files: rights(version), net: TCP, scoped: 0b11 };
    let size = match version {
        0..=3 => 8usize,
        4 | 5 => 16,
        _ => 24,
    };
    // SAFETY: the call reads `size` bytes of `handled`, whose layout is the one of linux/landlock.h; the descriptor is new and nobody else's.
    unsafe {
        let fd = libc::syscall(libc::SYS_landlock_create_ruleset, &raw const handled, size, 0u32);
        if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(OwnedFd::from_raw_fd(fd as RawFd)) }
    }
}

fn allow(rules: &OwnedFd, version: u32, path: &Path, wanted: u64) -> io::Result<()> {
    let name = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: the name lives until the call returns, and the descriptor is new and nobody else's.
    let place = unsafe {
        let fd = libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
        if fd < 0 { return Err(io::Error::last_os_error()) } else { std::fs::File::from_raw_fd(fd) }
    };
    let of_it = if place.metadata()?.is_dir() { u64::MAX } else { OF_A_FILE };
    let rule = Beneath { allowed: wanted & of_it & rights(version), parent: place.as_raw_fd() };
    // SAFETY: the call reads one rule for files (kind 1); `place` is open until it returns.
    if unsafe { libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), 1u32, &raw const rule, 0u32) } != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn rules_of(program: &Path, version: u32, reach: &Reach) -> Result<OwnedFd, String> {
    let rules = begun(version).map_err(|e| format!("the lock of the engine: {e}"))?;
    let of_the_job: [(&[std::path::PathBuf], u64); 4] = [(&[program.to_path_buf()], RUN), (&reach.read, READ), (&reach.write, WRITE), (reach.loopback.as_slice(), WRITE)];
    for (paths, wanted) in of_the_job {
        for path in paths {
            allow(&rules, version, path, wanted).map_err(|e| format!("the lock of the engine: {}", crate::fsio::io_error(path, &e)))?;
        }
    }
    if let Some(cache) = &reach.cache {
        allow(&rules, version, cache, WRITE).map_err(|e| format!("the lock of the engine: {}", crate::fsio::io_error(cache, &e)))?;
    }
    for (paths, wanted) in [(LOADERS.as_slice(), RUN), (SYSTEM.as_slice(), READ), (DEVICES.as_slice(), WRITE)] {
        for path in paths {
            match allow(&rules, version, Path::new(path), wanted) {
                Ok(()) => {}
                // no system has all of them
                Err(why) if why.kind() == io::ErrorKind::NotFound => {}
                Err(why) => return Err(format!("the lock of the engine: {path}: {why}")),
            }
        }
    }
    Ok(rules)
}

/// The answering side of the lock: it makes the connections of the engine once that runs.
pub struct Watch {
    ear: Ear,
    ways: Ways,
}

impl Watch {
    pub fn over(self, child: u32) -> io::Result<Watching> {
        let listener = self.ear.listener()?.ok_or_else(|| io::Error::other("the lock of the engine: the kernel gave no watch over its calls (another one stands above this azci)"))?;
        let mut told = 0u32;
        ways::serve(listener, child, self.ways, move |refused| {
            // the first ones say what it was
            if told < 5 {
                eprintln!("AzCI: the engine was refused {refused}");
            }
            told = told.saturating_add(1);
        })
    }
}

/// Puts the lock on the process that `command` starts.
pub fn put(command: &mut Command, program: &Path, version: u32, reach: &Reach) -> Result<Watch, String> {
    let rules = rules_of(program, version, reach)?;
    // the engine asks the DNS by itself only where no door does it
    let (sockets, internet) = match &reach.net {
        Net::Closed => (azlin_syscalls::Internet::Closed, Internet::Closed),
        Net::Door(door) => (azlin_syscalls::Internet::Tcp, Internet::Only(vec![*door])),
        Net::Ports(ports) => (azlin_syscalls::Internet::TcpAndUdp, Internet::Ports(ports.iter().copied().chain([53]).collect())),
    };
    let local = if reach.loopback.is_some() { Local::Open } else { Local::Closed };
    let (calls, ear) = linux::ready(Who::CiEngine(Sockets { local, internet: sockets }), Signals::of_landlock(version)).map_err(|e| format!("the lock of the engine: {e}"))?;
    // SAFETY: the closure runs between fork and exec, takes no lock, allocates nothing and makes calls of the system only.
    unsafe {
        command.pre_exec(move || {
            // files that somebody left open in azci: closed when the engine begins
            libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 4u32);
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) != 0 {
                return Err(io::Error::last_os_error());
            }
            // what the process may read of itself: its number is known from here on
            let own = libc::open(c"/proc/self".as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
            if own >= 0 {
                let rule = Beneath { allowed: READ, parent: own };
                libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), 1u32, &raw const rule, 0u32);
                libc::close(own);
            }
            if libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0u32) != 0 {
                return Err(io::Error::last_os_error());
            }
            calls.enter()
        });
    }
    Ok(Watch { ear, ways: Ways { internet, listen: Vec::new(), local: reach.loopback.clone() } })
}
