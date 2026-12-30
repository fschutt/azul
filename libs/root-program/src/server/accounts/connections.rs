//! The open SSH connections, and which key opened each of them.
//!
//! ```text
//! systemd (1) -> sshd (700), listens -> sshd-session (4711), root's -> sshd-session (4712), deploy's -> sh
//! journal:  _PID=4711  "Accepted publickey for deploy from 192.0.2.7 port 50412 ssh2: ED25519 SHA256:..."
//! ```
//!
//! Only lines that the journal has from a process of root with the name of sshd count. Every account can write a line that looks the same (`logger -t
//! sshd`), and the journal keeps the user of the process that really sent it.

use std::{collections::BTreeSet, path::Path, time::Duration};

use azlin_known::{bytes_of, Read, Why};
use azlin_orders::server::{
    kernel::of_ticks,
    processes::{all, Process, Signal, State},
    Boot, CameBy, Moment,
};
use serde::Deserialize;

use super::{sessions::Id, Person, Server};
use crate::{
    accounts::{By, Connection, KeyPrint},
    server::system::{Answered, System},
    Shown,
};

/// More open connections than a server of a team has. With more of them nothing is said about any.
const MOST: usize = 1000;
/// The account under which sshd reads the first bytes of somebody who has not signed in yet.
const BEFORE_SIGN_IN: &str = "sshd";
/// How exact the two clocks agree: a process begins with a clock tick, and the journal counts in microseconds.
const EXACT: u64 = 1000;

/// A connection, and the processes that sshd has for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Open {
    pub(super) process: Process,
    below: Vec<Process>,
    /// The number of the account that is signed in.
    pub(super) user: u32,
    login: Shown,
    pub(super) by: By,
}

impl Open {
    fn shown(&self, session: Shown) -> Connection {
        Connection { process: self.process.number, session, login: self.login.clone(), by: self.by.clone() }
    }
}

/// These connections, as an answer has them. One that ended in the meantime is not among them.
pub(super) fn shown(proc: &Path, boot: &Boot, open: &[Open]) -> Read<Vec<Connection>> {
    let mut all = Vec::with_capacity(open.len());
    for one in open {
        match Id::of_connection(proc, &one.process) {
            Read::Known(id) => all.push(one.shown(id.shown(boot))),
            Read::NotThere => {}
            Read::NotKnown(why) => return Read::NotKnown(why),
        }
    }
    Read::Known(all)
}

pub(super) fn is_sshd(process: &Process) -> bool {
    process.name.starts_with("sshd") && process.state == State::Runs
}

/// The words that sshd writes in the place of its command line, for example `sshd-session: deploy [priv]`.
fn title(server: Server<'_>, process: &Process) -> Read<String> {
    let words = bytes_of(&server.proc.join(process.number.to_string()).join("cmdline"), 1 << 16);
    words.map(|words| String::from_utf8_lossy(&words).replace('\0', " ").trim().to_string())
}

/// Whether the process belongs to one connection. The other ones listen for all of them.
fn is_connection(title: &str) -> bool {
    let own = title.strip_prefix("sshd: ").or_else(|| title.strip_prefix("sshd-session: "));
    own.is_some_and(|own| !own.contains("[listener]") && !own.starts_with("[accepted]"))
}

/// One line of `journalctl --output=json`.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "MESSAGE")]
    message: serde_json::Value,
    #[serde(rename = "_PID")]
    process: String,
    #[serde(rename = "__MONOTONIC_TIMESTAMP")]
    at: String,
}

/// `Accepted publickey for deploy from 192.0.2.7 port 50412 ssh2: ED25519 SHA256:...`
///
/// With a certificate its name stands at the end, and whoever has it signed can write there what he wants, also ` ssh2: ED25519 SHA256:...`. So only the
/// first two words behind the first ` ssh2: ` count, and a certificate is no key of a key file.
fn accepted(message: &str) -> Option<By> {
    let how = message.strip_prefix("Accepted ")?.split(' ').next()?;
    if how != "publickey" {
        return Some(By::NoKey);
    }
    let mut key = message.split_once(" ssh2: ").map(|(_, key)| key.split(' ')).into_iter().flatten();
    Some(match (key.next(), key.next()) {
        (Some(kind), Some(print)) if !kind.ends_with("-CERT") => KeyPrint::try_from(print.to_string()).map_or(By::NotKnown, By::Key),
        (Some(_) | None, _) => By::NotKnown,
    })
}

/// The lines that sshd wrote about these processes since the machine was started. One that cannot be read says nothing.
fn journal(system: &dyn System, processes: &[u32]) -> Read<Vec<(u32, Moment, By)>> {
    let numbers: Vec<String> = processes.iter().map(|number| format!("_PID={number}")).collect();
    let mut words = vec!["--boot", "--no-pager", "--quiet", "--output=json", "--output-fields=MESSAGE,_PID", "_UID=0", "_COMM=sshd", "_COMM=sshd-session"];
    words.extend(numbers.iter().map(String::as_str));
    let Answered::Well(text) = system.ask("journalctl", &words) else { return Read::NotKnown(Why::NoAnswer) };
    let read = |line: &str| {
        let line: Line = serde_json::from_str(line).ok()?;
        // microseconds
        let at = Moment(line.at.parse::<u64>().ok()? / 1000);
        Some((line.process.parse().ok()?, at, accepted(line.message.as_str()?)?))
    };
    Read::Known(text.lines().filter_map(read).collect())
}

/// What sshd wrote about this process. `None`: there is no line. The number of a process can have belonged to another one before, so only lines from after
/// its beginning count.
fn signed_in(process: &Process, lines: &[(u32, Moment, By)]) -> Option<By> {
    let Read::Known(Moment(began)) = of_ticks(process.began) else { return None };
    let own = lines.iter().filter(|(number, Moment(at), _)| *number == process.number && at.saturating_add(EXACT) >= began);
    own.max_by_key(|(_, at, _)| *at).map(|(_, _, by)| by.clone())
}

/// The connections among these processes, but the one with the process `own`. How they were signed in is not asked here.
pub(super) fn listed(server: Server<'_>, processes: &[Process], people: &[Person], own: u32) -> Read<Vec<Open>> {
    let mut found = Vec::new();
    let before_sign_in = people.iter().find(|person| person.login.as_str() == BEFORE_SIGN_IN).map(|person| person.account.user);
    for process in processes.iter().filter(|process| is_sshd(process) && process.user == 0 && process.number != own) {
        match title(server, process) {
            Read::Known(title) if is_connection(&title) => {}
            Read::Known(_) => continue,
            // it ended while we looked
            Read::NotThere => continue,
            Read::NotKnown(why) => return Read::NotKnown(why),
        }
        let below: Vec<Process> = processes.iter().filter(|other| other.parent == process.number && is_sshd(other)).cloned().collect();
        if below.iter().any(|other| Some(other.user) == before_sign_in) {
            continue;
        }
        let user = below.iter().map(|other| other.user).find(|user| *user != 0).unwrap_or(0);
        let name = people.iter().find(|person| person.account.user == user).map(|person| person.login.as_str().to_string());
        let login = name.unwrap_or_else(|| user.to_string());
        found.push(Open { process: process.clone(), below, user, login: login.into(), by: By::NotKnown });
        if found.len() > MOST {
            return Read::NotKnown(Why::TooLong { most: MOST as u64 });
        }
    }
    Read::Known(found)
}

/// All open connections but the one of this order.
///
/// Not known when the journal has no line about the connection of this order: then lines are missing, and nobody knows which.
pub(super) fn open(server: Server<'_>, people: &[Person], own: CameBy) -> Read<Vec<Open>> {
    let Read::Known(processes) = all(server.proc) else { return Read::NotKnown(Why::NoAnswer) };
    let mut found = match listed(server, &processes, people, own.process) {
        Read::Known(found) => found,
        other => return other,
    };
    let Some(ours) = processes.iter().find(|process| process.number == own.process) else { return Read::NotKnown(Why::NoAnswer) };
    let numbers: Vec<u32> = found.iter().map(|open| open.process.number).chain([ours.number]).collect();
    journal(server.system, &numbers).and_then(|lines| {
        if signed_in(ours, &lines).is_none() {
            return Read::NotKnown(Why::NoAnswer);
        }
        for open in &mut found {
            open.by = signed_in(&open.process, &lines).unwrap_or(By::NotKnown);
        }
        Read::Known(found)
    })
}

/// How the connection of this order was signed in. The journal can have the line a moment later than the connection begins.
pub(super) fn own(server: Server<'_>, own: CameBy) -> By {
    let Read::Known(processes) = all(server.proc) else { return By::NotKnown };
    let Some(ours) = processes.iter().find(|process| process.number == own.process) else { return By::NotKnown };
    for _ in 0..3 {
        if let Read::Known(lines) = journal(server.system, &[ours.number]) {
            if let Some(by) = signed_in(ours, &lines) {
                return by;
            }
        }
        server.system.wait(Duration::from_secs(1));
    }
    By::NotKnown
}

/// Ends the connections that these keys opened. The answer has the ones that stay, and the ones of which nobody knows the key.
pub(super) fn end(server: Server<'_>, people: &[Person], own: CameBy, keys: &BTreeSet<KeyPrint>) -> Read<Vec<Open>> {
    let is_theirs = |open: &Open| matches!(&open.by, By::Key(print) if keys.contains(print));
    for signal in [Signal::End, Signal::End, Signal::Kill] {
        let now = match open(server, people, own) {
            Read::Known(now) => now,
            other => return other,
        };
        let theirs: Vec<&Open> = now.iter().filter(|open| is_theirs(open)).collect();
        if theirs.is_empty() {
            return Read::Known(now.into_iter().filter(|open| open.by == By::NotKnown).collect());
        }
        for process in theirs.iter().flat_map(|open| open.below.iter().chain([&open.process])) {
            // drop: the next look says whether it is gone
            let _ = server.system.end(server.proc, process, signal);
        }
        server.system.wait(Duration::from_secs(1));
    }
    open(server, people, own).map(|now| now.into_iter().filter(|open| is_theirs(open) || open.by == By::NotKnown).collect())
}

#[cfg(test)]
#[path = "connections_test.rs"]
mod connections_test;
