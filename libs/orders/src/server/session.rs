//! The SSH connection over which an order came: when it began, and at which port it came in.
//!
//! After a change of the rules for signing in, the app has to show that it still gets in. A connection from before the change shows nothing: sshd
//! keeps it open under the old rules. So the moment at which the connection began is read from the processes above this one.
//!
//! ```text
//! systemd (1) -> sshd (700), listens -> sshd (4711), this connection -> sh (4720) -> azlin-root order (4721)
//! ```
//!
//! A firewall that is about to close the ports of the machine has to leave that one port open. What the settings of sshd say is not enough for it,
//! because systemd can listen in its place, at a port that only its own settings name.

use std::{collections::BTreeSet, path::Path};

use azlin_known::{text_of, Read, Why};

use super::{
    kernel::Moment,
    processes::process,
    sockets::{held_by, sockets, Protocol, Socket, Use},
};

/// What `/proc/PID/stat` says of a process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Above {
    pub number: u32,
    pub name: String,
    pub parent: u32,
    /// Clock ticks since the machine was started.
    pub began: u64,
}

/// Reads the line `4711 (sshd) S 700 ...`. The name can hold spaces and brackets, so the numbers follow the last bracket.
pub(crate) fn above(stat: &str) -> Option<Above> {
    let (front, numbers) = stat.rsplit_once(')')?;
    let (number, name) = front.split_once('(')?;
    let mut numbers = numbers.split_whitespace();
    // the state of the process stands in front of the number of its parent
    let parent = numbers.nth(1)?.parse().ok()?;
    let began = numbers.nth(17)?.parse().ok()?;
    Some(Above { number: number.trim().parse().ok()?, name: name.to_string(), parent, began })
}

fn is_ssh(process: &&Above) -> bool {
    process.name.starts_with("sshd") || process.name == "dropbear"
}

/// The process of the connection in the row of processes above this one, the nearest first.
///
/// sshd starts a process for each connection. The one that listens is above it, and with a login that is not root there is a second one below it, which
/// begins only after the sign-in. So it is the second one from the top, or the only one when systemd listens instead of sshd.
pub(crate) fn connection(row: &[Above]) -> Option<&Above> {
    let ssh: Vec<&Above> = row.iter().skip_while(|process| !is_ssh(process)).take_while(is_ssh).collect();
    match ssh[..] {
        [] => None,
        [only] => Some(only),
        [.., connection, _] => Some(connection),
    }
}

/// The connection over which an order came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CameBy {
    /// The number of the process that sshd has for it.
    pub process: u32,
    /// The user who signed in. With `sudo` in between the program runs as root, and this is another one.
    pub user: u32,
}

/// [`Read::NotThere`] when the program was not started over SSH.
pub fn came_by() -> Read<CameBy> {
    came_by_above(Path::new("/proc"), std::os::unix::process::parent_id())
}

fn came_by_above(proc: &Path, start: u32) -> Read<CameBy> {
    row(proc, start).and_then(|row| match (connection(&row), row.iter().find(is_ssh)) {
        // for a user who is not root, the nearest one runs as that user. For root it is the connection itself
        (Some(connection), Some(nearest)) => match process(proc, nearest.number) {
            Read::Known(nearest) => Read::Known(CameBy { process: connection.number, user: nearest.user }),
            // it was above this process a moment ago
            Read::NotThere => Read::NotKnown(Why::NoAnswer),
            Read::NotKnown(why) => Read::NotKnown(why),
        },
        (Some(_) | None, _) => Read::NotThere,
    })
}

/// The processes above `process`, the nearest first. `proc` is `/proc`.
fn row(proc: &Path, process: u32) -> Read<Vec<Above>> {
    let mut row = Vec::new();
    let mut at = process;
    // process 1 is the first of the machine. The count ends a row that goes in a circle, because processes ended and their numbers were given again
    while at > 1 && row.len() < 64 {
        match text_of(&proc.join(at.to_string()).join("stat"), 4096) {
            Read::Known(stat) => match above(&stat) {
                Some(process) => {
                    at = process.parent;
                    row.push(process);
                }
                None => return Read::NotKnown(Why::Unreadable),
            },
            // it ended while we looked
            Read::NotThere => return Read::NotKnown(Why::NoAnswer),
            Read::NotKnown(why) => return Read::NotKnown(why),
        }
    }
    Read::Known(row)
}

/// When the connection above this process began.
pub fn connected() -> Read<Moment> {
    row(Path::new("/proc"), std::os::unix::process::parent_id()).and_then(|row| match connection(&row) {
        Some(process) => super::kernel::of_ticks(process.began),
        None => Read::NotThere,
    })
}

/// At which port of this machine it came in.
pub fn way_in() -> Read<BTreeSet<u16>> {
    way_in_above(Path::new("/proc"), std::os::unix::process::parent_id())
}

fn way_in_above(proc: &Path, process: u32) -> Read<BTreeSet<u16>> {
    row(proc, process).and_then(|row| match connection(&row) {
        Some(process) => held_by(proc, process.number).and_then(|held| sockets(proc).and_then(|all| came_in(&all, &held))),
        None => Read::NotThere,
    })
}

/// The port of the connection among the sockets of its process. The process can have more connections open, for example one that it forwards. Those
/// begin here and not at a port where something listens.
fn came_in(all: &[Socket], held: &BTreeSet<u64>) -> Read<BTreeSet<u16>> {
    let ports = |does: Use| all.iter().filter(move |socket| socket.protocol == Protocol::Tcp && socket.does == does);
    let listens: BTreeSet<u16> = ports(Use::Listens).map(|socket| socket.port).collect();
    let found: BTreeSet<u16> = ports(Use::Connected).filter(|socket| held.contains(&socket.inode) && listens.contains(&socket.port)).map(|socket| socket.port).collect();
    if found.is_empty() { Read::NotKnown(Why::NoAnswer) } else { Read::Known(found) }
}

#[cfg(test)]
#[path = "session_test.rs"]
mod session_test;
