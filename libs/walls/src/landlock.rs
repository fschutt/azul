//! The rules of Landlock for a [`May`], written down as a list. Making the list calls nothing, so it can be compared and tested on every machine and for
//! every version. `sys_linux.rs` gives it to the kernel.
//!
//! What a version does not know is left out here and told by [`crate::locks`] as a [`crate::Lack`].

use std::path::{Path, PathBuf};

use crate::may::{May, Net, OwnProcess, System};

const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_FOLDER: u64 = 1 << 3;
/// Cutting a file short, from version 3.
const CUT: u64 = 1 << 14;
/// The calls of a device, from version 5.
const DEVICE: u64 = 1 << 15;
/// Connecting to a socket of this machine by its path, from version 9.
pub const SOCKET: u64 = 1 << 16;
pub const READ: u64 = READ_FILE | READ_FOLDER;
pub const RUN: u64 = EXECUTE | READ_FILE;
/// Files, folders, links, sockets and pipes are made, changed, moved and removed. Not devices (6 and 11), and nothing is started.
pub const WRITE: u64 = READ | WRITE_FILE | 1 << 4 | 1 << 5 | 1 << 7 | 1 << 8 | 1 << 9 | 1 << 10 | 1 << 12 | 1 << 13 | CUT;
const OF_A_DEVICE: u64 = READ_FILE | WRITE_FILE | CUT | DEVICE;
/// What a rule for something that is no folder can hold.
pub const OF_A_FILE: u64 = EXECUTE | WRITE_FILE | READ_FILE | CUT | DEVICE | SOCKET;

const LISTEN: u64 = 1;
const CONNECT: u64 = 1 << 1;
const LISTEN_UDP: u64 = 1 << 2;
const SEND_UDP: u64 = 1 << 3;

/// What the rules of one program are made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The rights that are closed unless a rule opens them.
    pub files: u64,
    pub ports: u64,
    /// Signals and abstract sockets to a process outside.
    pub outside: u64,
    pub rules: Vec<Rule>,
    /// The rule for `/proc/self`. The program makes it itself, because its number is not known before.
    pub own_process: OwnProcess,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    Below { path: PathBuf, rights: u64, missing: Missing },
    Port { port: u16, rights: u64 },
}

/// What a path means that is not there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The caller named it.
    IsAFault,
    /// It is in a list of this crate, and no system has all of them.
    IsPassedOver,
}

/// What loads the libraries of a program: the system starts it in front of a program that is not static.
static LOADERS: &[&str] = &["/lib64/ld-linux-x86-64.so.2", "/lib/ld-linux-aarch64.so.1", "/lib/ld-musl-x86_64.so.1", "/lib/ld-musl-aarch64.so.1"];
/// Of `/proc` the numbers of the machine only: the folders of the processes hold their words.
static LIBRARIES: &[&str] = &[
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
/// Folders of programs of the system.
static PROGRAMS: &[&str] = &["/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64"];
/// What those read besides [`LIBRARIES`]. Of `/etc` single names: the rest of it belongs to the machine.
static OF_PROGRAMS: &[&str] = &[
    "/etc/alternatives",
    "/etc/ca-certificates",
    "/etc/fonts",
    "/etc/gai.conf",
    "/etc/group",
    "/etc/host.conf",
    "/etc/ld.so.conf",
    "/etc/ld.so.conf.d",
    "/etc/locale.alias",
    "/etc/magic",
    "/etc/mime.types",
    "/etc/os-release",
    "/etc/passwd",
    "/etc/protocols",
    "/etc/services",
    "/etc/shells",
    "/etc/terminfo",
    "/etc/timezone",
    "/proc",
    "/sys/devices/system",
    "/sys/fs/cgroup",
    "/sys/kernel/mm/transparent_hugepage",
];
static DEVICES: &[&str] = &["/dev/null", "/dev/zero", "/dev/random", "/dev/urandom"];
/// A program that writes what does not fit tests itself with it.
static MORE_DEVICES: &[&str] = &["/dev/full"];

/// Every right on files that a version knows.
#[must_use]
pub fn known(version: u32) -> u64 {
    (1u64 << match version {
        0 | 1 => 13,
        2 => 14,
        3 | 4 => 15,
        5..=8 => 16,
        _ => 17,
    }) - 1
}

fn known_ports(version: u32) -> u64 {
    match version {
        0..=3 => 0,
        4..=9 => LISTEN | CONNECT,
        _ => LISTEN | CONNECT | LISTEN_UDP | SEND_UDP,
    }
}

/// How many bytes of the struct a version reads: a shorter one before it knew ports, and before it knew what is outside.
#[must_use]
pub fn length(version: u32) -> usize {
    match version {
        0..=3 => 8,
        4 | 5 => 16,
        _ => 24,
    }
}

impl Plan {
    /// The rules of `may` for the program `program` on a kernel with this version.
    #[must_use]
    pub fn of(program: &Path, may: &May, version: u32) -> Plan {
        let files = known(version);
        let mut rules = Vec::new();
        let mut add = |path: &Path, rights: u64, missing: Missing| match rights & files {
            // a rule without a right is an error for the kernel
            0 => {}
            rights => rules.push(Rule::Below { path: path.to_path_buf(), rights, missing }),
        };
        add(program, RUN, Missing::IsAFault);
        // a folder of programs is listed too: a shell looks into it. A rule for one file loses that right again
        for (paths, rights) in [(&may.files.run, RUN | READ_FOLDER), (&may.files.read, READ), (&may.files.write, WRITE), (&may.files.sockets, SOCKET)] {
            paths.iter().for_each(|path| add(path, rights, Missing::IsAFault));
        }
        let mut of_the_system = |paths: &[&str], rights: u64| paths.iter().for_each(|path| add(Path::new(path), rights, Missing::IsPassedOver));
        match may.files.system {
            System::Nothing => {}
            System::Libraries => {
                of_the_system(LOADERS, RUN);
                of_the_system(LIBRARIES, READ);
                of_the_system(DEVICES, OF_A_DEVICE);
            }
            System::Programs => {
                of_the_system(PROGRAMS, RUN | READ_FOLDER);
                of_the_system(LIBRARIES, READ);
                of_the_system(OF_PROGRAMS, READ);
                of_the_system(DEVICES, OF_A_DEVICE);
                of_the_system(MORE_DEVICES, OF_A_DEVICE);
            }
        }
        let ports = match &may.net {
            Net::OfItsBox => 0,
            Net::Closed | Net::ByTheWatch { .. } | Net::Only { .. } => known_ports(version),
        };
        if let Net::Only { listen, connect, datagrams } = &may.net {
            let mut port = |port: u16, rights: u64| match rights & ports {
                0 => {}
                rights => rules.push(Rule::Port { port, rights }),
            };
            listen.iter().for_each(|number| port(*number, LISTEN));
            connect.iter().for_each(|number| port(*number, CONNECT));
            datagrams.iter().for_each(|number| port(*number, SEND_UDP));
            if !datagrams.is_empty() {
                // the first datagram takes a port of the system's choice, and that needs this right
                port(0, LISTEN_UDP);
            }
        }
        Plan { files, ports, outside: if version >= 6 { 0b11 } else { 0 }, rules, own_process: may.files.own_process }
    }
}

#[cfg(test)]
#[path = "landlock_test.rs"]
mod tests;
