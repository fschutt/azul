//! Which ports of the machine are in use, read from `/proc`.
//!
//! ```text
//! /proc/net/tcp        sl  local_address rem_address   st ... inode
//!                       0: 00000000:0016 00000000:0000 0A ... 12398        port 22, listens, socket 12398
//! /proc/4711/fd/3  ->  socket:[12398]                                      process 4711 has it open
//! ```

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::Path,
};

use azlin_known::{text_of, Read, Why};
use serde::{Deserialize, Serialize};

/// A busy server has some ten thousand connections, with 180 bytes for each.
const TABLE_MOST: u64 = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    Tcp,
    Udp,
}

/// What a socket does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// Anybody who reaches the address can send to it.
    Listens,
    /// It talks to one other address.
    Connected,
    /// It is being opened or closed.
    Between,
}

/// One line of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Socket {
    pub protocol: Protocol,
    pub address: IpAddr,
    pub port: u16,
    /// Whom it talks to. A socket that listens has zeros here.
    pub there: SocketAddr,
    pub does: Use,
    /// The user of the process that opened it.
    pub user: u32,
    /// The number of the socket, by which `/proc` names it. 0: no process has it.
    pub inode: u64,
}

/// The kernel writes an address as numbers of 32 bits, as they lie in its memory: `0100007F` for 127.0.0.1.
fn address(text: &str) -> Option<(IpAddr, u16)> {
    let (address, port) = text.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let part = |at: usize| u32::from_str_radix(address.get(at..at + 8)?, 16).ok().map(u32::to_ne_bytes);
    let address = match address.len() {
        8 => IpAddr::V4(Ipv4Addr::from(part(0)?)),
        32 => {
            let mut bytes = [0_u8; 16];
            for (at, four) in bytes.chunks_exact_mut(4).enumerate() {
                four.copy_from_slice(&part(at * 8)?);
            }
            Ipv6Addr::from(bytes).to_canonical()
        }
        _ => return None,
    };
    Some((address, port))
}

fn socket(protocol: Protocol, line: &str) -> Option<Socket> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let [_, here, there, state, _, _, _, user, _, inode, ..] = words[..] else { return None };
    let (address_here, port) = address(here)?;
    let (there, there_port) = address(there)?;
    let does = match (protocol, state) {
        (Protocol::Tcp, "0A") => Use::Listens,
        (Protocol::Udp, _) if there.is_unspecified() && there_port == 0 => Use::Listens,
        (Protocol::Tcp | Protocol::Udp, "01") => Use::Connected,
        (Protocol::Tcp | Protocol::Udp, _) => Use::Between,
    };
    Some(Socket { protocol, address: address_here, port, there: SocketAddr::new(there, there_port), does, user: user.parse().ok()?, inode: inode.parse().ok()? })
}

/// All sockets of the machine. `proc` is `/proc`.
pub fn sockets(proc: &Path) -> Read<Vec<Socket>> {
    let mut all = Vec::new();
    for (file, protocol) in [("tcp", Protocol::Tcp), ("tcp6", Protocol::Tcp), ("udp", Protocol::Udp), ("udp6", Protocol::Udp)] {
        let text = match text_of(&proc.join("net").join(file), TABLE_MOST) {
            Read::Known(text) => text,
            // a machine without IPv6 has no such table
            Read::NotThere if file.ends_with('6') => continue,
            Read::NotThere => return Read::NotKnown(Why::NoAnswer),
            Read::NotKnown(why) => return Read::NotKnown(why),
        };
        for line in text.lines().skip(1) {
            match socket(protocol, line) {
                Some(socket) => all.push(socket),
                None => return Read::NotKnown(Why::Unreadable),
            }
        }
    }
    Read::Known(all)
}

/// Who has the other end of a connection inside of this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherEnd {
    /// A process of this user.
    User(u32),
    /// The kernel made the connection, and no process has taken it yet. Nobody has read anything from it.
    Waits,
}

/// Asks the kernel who has the end `there` of our connection from `here`. [`Read::NotThere`]: that end is gone.
///
/// This is a better question than who listens at a port. The one who listens can end, and another program can listen in its place between the answer and
/// the first byte. A connection that is open stays with the one who has it.
pub fn other_end(proc: &Path, here: SocketAddr, there: SocketAddr) -> Read<OtherEnd> {
    sockets(proc).and_then(|all| {
        let mut ends = all.iter().filter(|socket| socket.protocol == Protocol::Tcp && SocketAddr::new(socket.address, socket.port) == there && socket.there == here);
        match (ends.next(), ends.next()) {
            (None, _) => Read::NotThere,
            (Some(_), Some(_)) => Read::NotKnown(Why::Unreadable),
            (Some(end), None) if end.inode == 0 => Read::Known(OtherEnd::Waits),
            (Some(end), None) => Read::Known(OtherEnd::User(end.user)),
        }
    })
}

/// The numbers of the sockets that a process has open.
pub fn held_by(proc: &Path, process: u32) -> Read<BTreeSet<u64>> {
    let failed = |error: &io::Error| match error.kind() {
        io::ErrorKind::NotFound => Read::NotThere,
        io::ErrorKind::PermissionDenied => Read::NotKnown(Why::Refused),
        kind => Read::NotKnown(Why::Failed(kind)),
    };
    let entries = match fs::read_dir(proc.join(process.to_string()).join("fd")) {
        Ok(entries) => entries,
        Err(error) => return failed(&error),
    };
    let mut held = BTreeSet::new();
    for entry in entries {
        let link = match entry.and_then(|entry| fs::read_link(entry.path())) {
            Ok(link) => link,
            // the process closed this one while we looked
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return failed(&error),
        };
        if let Some(inode) = link.to_str().and_then(|link| link.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok()) {
            held.insert(inode);
        }
    }
    Read::Known(held)
}

/// The processes of the machine, by number.
pub fn processes(proc: &Path) -> Read<Vec<u32>> {
    match fs::read_dir(proc).and_then(Iterator::collect::<io::Result<Vec<_>>>) {
        Ok(entries) => Read::Known(entries.iter().filter_map(|entry| entry.file_name().to_str()?.parse().ok()).collect()),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Read::NotKnown(Why::Refused),
        Err(error) => Read::NotKnown(Why::Failed(error.kind())),
    }
}

/// The name of the program that has each socket. A socket whose process cannot be looked into is not in the list, and one of the kernel itself is not
/// either.
pub fn holders(proc: &Path) -> Read<BTreeMap<u64, String>> {
    processes(proc).map(|processes| {
        let mut names = BTreeMap::new();
        for process in processes {
            // a process that ended while we looked, or that nobody may look into, adds nothing. The caller sees the socket without a name
            if let (Read::Known(held), Read::Known(name)) = (held_by(proc, process), text_of(&proc.join(process.to_string()).join("comm"), 256)) {
                for inode in held {
                    names.entry(inode).or_insert_with(|| name.trim_end().to_string());
                }
            }
        }
        names
    })
}

#[cfg(test)]
#[path = "sockets_test.rs"]
mod sockets_test;
