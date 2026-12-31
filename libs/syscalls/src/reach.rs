//! Which files and ports a program of our own reaches (Landlock): the second lock that a program closes on itself, beside the filter of [`crate::node`]. The
//! filter says which calls it makes, and this says on what.
//!
//! [`Reach`] names each folder and each port, and everything else is closed. There is no value for "everything", and no field that may be left out. Making the
//! list for the kernel ([`plan`]) calls nothing, so it can be tested on every machine and for every version; [`close`] gives it to the kernel.

use std::path::{Path, PathBuf};

/// What a program reaches. Everything that is not named here is closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    pub places: Vec<Place>,
    pub tcp: Tcp,
    pub udp: Udp,
}

impl Reach {
    /// No file and no port: for a program that works with what it had when it started.
    #[must_use]
    pub fn nothing() -> Reach {
        Reach { places: vec![], tcp: Tcp { listens: vec![], connects: Connects::To(vec![]) }, udp: Udp { listens: vec![], sends: Sends::To(vec![]) } }
    }
}

/// One file, or one folder with all that is below it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    pub may: Files,
    pub missing: Missing,
}

/// What a program does with a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    /// It reads the files and lists the folders.
    Read,
    /// It makes, changes, moves and removes files, folders and links. It makes no devices and no sockets.
    Write,
    /// It reads this file and starts it as a program. For a file and not for a folder: what lies beside it, or comes there later, would start too.
    Run,
    /// It reads and writes this device, and makes the calls of the device, for example to ask for its size. For the device itself and not for `/dev`.
    Device,
}

/// What it means when a place is not there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The lock is not closed, and the program ends.
    IsAFault,
    /// The place gets no rule, and stays closed when it comes later: a file of /sys that another kernel does not have.
    IsPassedOver,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tcp {
    /// The ports it opens. 0: one that the system picks.
    pub listens: Vec<u16>,
    pub connects: Connects,
}

/// To which ports it connects, on any computer. Which computers is a matter of the firewall.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Connects {
    To(Vec<u16>),
    /// Only for a cluster on one computer, for tests: each node there has ports of its own, and nodes come later. The kernel does not look at the ports then.
    ToAnyPort,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Udp {
    /// The ports it opens. 0: one that the system picks.
    pub listens: Vec<u16>,
    pub sends: Sends,
}

/// To which ports it sends datagrams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sends {
    To(Vec<u16>),
    /// A server for QUIC answers to the port of its client, which is any. The kernel does not look at the ports then.
    ToAnyPort,
}

/// The first version of Landlock that looks at UDP (Linux 7.2). Before it, [`Udp`] is not held, and [`close`] says which version stands.
pub const WITH_UDP: u32 = 10;
/// The first version that looks at signals and at sockets without a path (Linux 6.12).
pub const WITH_SIGNALS: u32 = 6;

const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_FOLDER: u64 = 1 << 3;
/// Cutting a file short, from version 3.
const CUT: u64 = 1 << 14;
/// The calls of a device, from version 5.
const DEVICE: u64 = 1 << 15;
/// Connecting to a socket of this machine by its path, from version 9.
const SOCKET: u64 = 1 << 16;
const EXECUTE: u64 = 1;
const READ: u64 = READ_FILE | READ_FOLDER;
/// To remove a folder and a file, to make a folder, a file, a pipe and a link, and to move something to another folder. Not a device (bits 6 and 11), not a
/// socket (bit 9), and nothing is started.
const WRITE: u64 = READ | WRITE_FILE | 1 << 4 | 1 << 5 | 1 << 7 | 1 << 8 | 1 << 10 | 1 << 12 | 1 << 13 | CUT;
/// What a rule for something that is no folder can hold.
const OF_A_FILE: u64 = EXECUTE | WRITE_FILE | READ_FILE | CUT | DEVICE | SOCKET;

const LISTEN: u64 = 1;
const CONNECT: u64 = 1 << 1;
const LISTEN_UDP: u64 = 1 << 2;
const SEND_UDP: u64 = 1 << 3;

/// The list for the kernel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The rights on files that are closed unless a rule opens them.
    pub files: u64,
    /// The same for ports.
    pub ports: u64,
    /// Signals and sockets without a path, to a process outside.
    pub outside: u64,
    pub rules: Vec<Rule>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    Below { path: PathBuf, rights: u64, missing: Missing },
    Port { port: u16, rights: u64 },
}

/// Every right on files that a version knows.
fn known(version: u32) -> u64 {
    (1u64
        << match version {
            0 | 1 => 13,
            2 => 14,
            3 | 4 => 15,
            5..=8 => 16,
            _ => 17,
        })
        - 1
}

fn known_ports(version: u32) -> u64 {
    match version {
        0..=3 => 0,
        4..WITH_UDP => LISTEN | CONNECT,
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

/// The rights that a rule for something that is no folder can hold.
#[must_use]
pub fn of_a_file(rights: u64) -> u64 {
    rights & OF_A_FILE
}

/// The list of `reach` for a kernel with this version of Landlock.
#[must_use]
pub fn plan(reach: &Reach, version: u32) -> Plan {
    let files = known(version);
    let mut ports = known_ports(version);
    let mut rules: Vec<Rule> = Vec::new();
    for Place { path, may, missing } in &reach.places {
        let rights = match may {
            Files::Read => READ,
            Files::Write => WRITE,
            Files::Run => READ_FILE | EXECUTE,
            Files::Device => READ_FILE | WRITE_FILE | DEVICE,
        };
        rules.push(Rule::Below { path: path.clone(), rights: rights & files, missing: *missing });
    }
    let connects: &[u16] = match &reach.tcp.connects {
        Connects::To(these) => these,
        Connects::ToAnyPort => {
            ports &= !CONNECT;
            &[]
        }
    };
    let sends: &[u16] = match &reach.udp.sends {
        Sends::To(these) => these,
        Sends::ToAnyPort => {
            ports &= !SEND_UDP;
            &[]
        }
    };
    let mut port = |numbers: &[u16], right: u64| {
        // a rule with a right that the version does not know is an error for the kernel
        if ports & right != 0 {
            rules.extend(numbers.iter().map(|port| Rule::Port { port: *port, rights: right }));
        }
    };
    port(&reach.tcp.listens, LISTEN);
    port(connects, CONNECT);
    port(&reach.udp.listens, LISTEN_UDP);
    port(sends, SEND_UDP);
    if !sends.is_empty() || reach.udp.sends == Sends::ToAnyPort {
        // the first datagram of a socket takes a port of the system's choice, and that needs this right
        port(&[0], LISTEN_UDP);
    }
    Plan { files, ports, outside: if version >= WITH_SIGNALS { 0b11 } else { 0 }, rules }
}

/// Reads the place, and it has to be there.
#[must_use]
pub fn reads(path: impl AsRef<Path>) -> Place {
    Place { path: path.as_ref().to_path_buf(), may: Files::Read, missing: Missing::IsAFault }
}

/// Reads the place when it is there.
#[must_use]
pub fn reads_if_there(path: impl AsRef<Path>) -> Place {
    Place { path: path.as_ref().to_path_buf(), may: Files::Read, missing: Missing::IsPassedOver }
}

/// Writes in the place, and it has to be there.
#[must_use]
pub fn writes(path: impl AsRef<Path>) -> Place {
    Place { path: path.as_ref().to_path_buf(), may: Files::Write, missing: Missing::IsAFault }
}

/// Starts this program, and it has to be there.
#[must_use]
pub fn runs(path: impl AsRef<Path>) -> Place {
    Place { path: path.as_ref().to_path_buf(), may: Files::Run, missing: Missing::IsAFault }
}

/// Reads and writes this device, and it has to be there.
#[must_use]
pub fn uses(path: impl AsRef<Path>) -> Place {
    Place { path: path.as_ref().to_path_buf(), may: Files::Device, missing: Missing::IsAFault }
}

#[cfg(target_os = "linux")]
pub use crate::reach_linux::{close, version, NotClosed, Step};

#[cfg(test)]
#[path = "reach_test.rs"]
mod tests;
