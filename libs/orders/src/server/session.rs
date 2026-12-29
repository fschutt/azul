//! When the SSH connection began over which an order came.
//!
//! After a change of the rules for signing in, the app has to show that it still gets in. A connection from before the change shows nothing: sshd
//! keeps it open under the old rules. So the moment at which the connection began is read from the processes above this one.
//!
//! ```text
//! systemd (1) -> sshd (700), listens -> sshd (4711), this connection -> sh (4720) -> azlin-root order (4721)
//! ```

use azlin_known::Read;

use super::kernel::Moment;

/// What `/proc/PID/stat` says of a process.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct Above {
    pub name: String,
    pub parent: u32,
    /// Clock ticks since the machine was started.
    pub began: u64,
}

/// Reads the line `4711 (sshd) S 700 ...`. The name can hold spaces and brackets, so the numbers follow the last bracket.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn above(stat: &str) -> Option<Above> {
    let (front, numbers) = stat.rsplit_once(')')?;
    let (_, name) = front.split_once('(')?;
    let mut numbers = numbers.split_whitespace();
    // the state of the process stands in front of the number of its parent
    let parent = numbers.nth(1)?.parse().ok()?;
    let began = numbers.nth(17)?.parse().ok()?;
    Some(Above { name: name.to_string(), parent, began })
}

/// The process of the connection in the row of processes above this one, the nearest first.
///
/// sshd starts a process for each connection. The one that listens is above it, and with a login that is not root there is a second one below it, which
/// begins only after the sign-in. So it is the second one from the top, or the only one when systemd listens instead of sshd.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn connection(row: &[Above]) -> Option<&Above> {
    let is_ssh = |process: &&Above| process.name.starts_with("sshd") || process.name == "dropbear";
    let ssh: Vec<&Above> = row.iter().skip_while(|process| !is_ssh(process)).take_while(is_ssh).collect();
    match ssh[..] {
        [] => None,
        [only] => Some(only),
        [.., connection, _] => Some(connection),
    }
}

#[cfg(target_os = "linux")]
pub fn connected() -> Read<Moment> {
    use azlin_known::{text_of, Why};
    let mut row = Vec::new();
    let mut at = std::os::unix::process::parent_id();
    // process 1 is the first of the machine. The count ends a row that goes in a circle, because processes ended and their numbers were given again
    while at > 1 && row.len() < 64 {
        match text_of(std::path::Path::new(&format!("/proc/{at}/stat")), 4096) {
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
    match connection(&row) {
        Some(process) => super::kernel::of_ticks(process.began),
        None => Read::NotThere,
    }
}

#[cfg(not(target_os = "linux"))]
pub fn connected() -> Read<Moment> {
    Read::NotKnown(azlin_known::Why::Failed(std::io::ErrorKind::Unsupported))
}

#[cfg(test)]
#[path = "session_test.rs"]
mod session_test;
