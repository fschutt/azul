//! The sessions of an account: who is signed in as it, and whatever was started there.
//!
//! ```text
//! /user.slice/user-1001.slice/session-12.scope           systemd has a name for each sign-in. What is started there stays in it, also `nohup ./run &`
//! /user.slice/user-1001.slice/user@1001.service/...      what systemd runs for the account as long as somebody is signed in
//! /system.slice/ssh.service                              on a server without that part of systemd everything stays below the program that listens
//! ```
//!
//! When a key goes out of an account, all of them end. Whoever has the key can also have signed in with a second one, with a password, or with a key that
//! was in the file for a minute, and no line of a journal proves whose session it is. So nobody asks that here.
//!
//! The session of the order stays. It is known by the process of sshd above this program, and never by a name.

use std::{
    collections::{BTreeMap, BTreeSet},
    iter,
    path::Path,
    time::Duration,
};

use azlin_known::{bytes_of, Read, Why};
use azlin_orders::server::{
    processes::{all, Process, Signal, State},
    Boot, CameBy,
};
use serde::{Deserialize, Serialize};

use super::{
    connections::{self, is_sshd},
    runs::{lingers, Lingers, TO_STOP},
    Person, Server,
};
use crate::{
    accounts::{KeyPrint, Login, No, OldSession},
    Shown,
};

const FILE_MOST: u64 = 1 << 20;
/// The time between two signals, and so the time that a program has to close its files.
const ROUND: Duration = Duration::from_secs(1);

/// Where systemd keeps a process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Within {
    /// A sign-in of the user, for example `session-12.scope`. Whoever runs a program there as somebody else, for example with `sudo`, is still in it.
    Session { user: u32, name: String },
    /// What systemd runs for the user while somebody is signed in, or always when the account lingers.
    Services { user: u32 },
    /// The service that sshd listens in.
    Sshd,
    Elsewhere,
}

impl Within {
    /// The user whose sign-in it belongs to.
    fn user(&self) -> Option<u32> {
        match self {
            Within::Session { user, name: _ } | Within::Services { user } => Some(*user),
            Within::Sshd | Within::Elsewhere => None,
        }
    }
}

/// The groups of a process, for example `0::/user.slice/user-1001.slice/session-12.scope`. An older kernel has a line for each kind of group.
pub(super) fn groups(proc: &Path, process: u32) -> Read<String> {
    let folder = proc.join(process.to_string());
    match bytes_of(&folder.join("cgroup"), FILE_MOST) {
        Read::Known(bytes) => Read::Known(String::from_utf8_lossy(&bytes).into_owned()),
        // the kernel says "no such process" instead of "no such file" when it ends while the file is open
        Read::NotKnown(Why::Failed(_)) if matches!(folder.try_exists(), Ok(false)) => Read::NotThere,
        Read::NotThere => Read::NotThere,
        Read::NotKnown(why) => Read::NotKnown(why),
    }
}

/// A user can make groups with any name below the services of its own. So the first name that fits counts, and what stands behind it does not.
fn read(groups: &str) -> Within {
    let paths = || groups.lines().filter_map(|line| line.splitn(3, ':').nth(2));
    for path in paths() {
        let mut parts = path.split('/').skip_while(|part| *part != "user.slice").skip(1);
        let user = parts.next().and_then(|slice| slice.strip_prefix("user-")?.strip_suffix(".slice")?.parse().ok());
        let Some(user) = user else { continue };
        return match parts.next() {
            Some(name) if name.starts_with("session-") && name.ends_with(".scope") => Within::Session { user, name: name.to_string() },
            Some(_) | None => Within::Services { user },
        };
    }
    let service = |path: &'_ str| path.split('/').find_map(|part| part.strip_suffix(".service")).map(str::to_string);
    // `ssh@3-192.0.2.1:22-192.0.2.7:50412.service`: systemd listens itself, and starts sshd for each connection
    let is_sshd = |name: String| matches!(name.split('@').next(), Some("ssh" | "sshd"));
    if paths().filter_map(service).any(is_sshd) { Within::Sshd } else { Within::Elsewhere }
}

pub(super) fn within(proc: &Path, process: u32) -> Read<Within> {
    groups(proc, process).map(|groups| read(&groups))
}

/// Whether the process has the rights of the user, or is in a sign-in of the user. A program that was started there with `sudo` has the rights of root.
pub(super) fn is_of(proc: &Path, process: &Process, user: u32) -> Read<bool> {
    if process.is_of(user) {
        return Read::Known(true);
    }
    match within(proc, process.number) {
        // it ended while we looked
        Read::NotThere => Read::Known(false),
        within => within.map(|within| within.user() == Some(user)),
    }
}

/// How a session is known again a moment later.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Id {
    /// For example `session-12.scope`. The next sign-in has another number.
    Scope(String),
    /// The process of a connection, or a program without one. A process with the number of an old one began at another time.
    Process { number: u32, began: u64 },
}

impl Id {
    fn of(process: &Process) -> Id {
        Id::Process { number: process.number, began: process.began }
    }

    /// The session that the process of a connection belongs to.
    pub(super) fn of_connection(proc: &Path, process: &Process) -> Read<Id> {
        within(proc, process.number).map(|within| match within {
            Within::Session { user: _, name } => Id::Scope(name),
            Within::Services { .. } | Within::Sshd | Within::Elsewhere => Id::of(process),
        })
    }

    /// As an answer has it. After a start of the server systemd counts from the beginning, so the start stands in front.
    pub(super) fn shown(&self, boot: &Boot) -> Shown {
        let Boot(boot) = boot;
        match self {
            Id::Scope(name) => format!("{boot}/{name}").into(),
            Id::Process { number, began } => format!("{boot}/{number}@{began}").into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    SignIn,
    /// Something that systemd runs for the account while somebody is signed in.
    Service,
    /// A program whose connection is gone, on a server where systemd has no name for a sign-in. Nobody can say which sign-in it is from.
    Alone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Session {
    pub(super) login: Login,
    pub(super) id: Id,
    kind: Kind,
    processes: Vec<Process>,
}

impl Session {
    /// As an answer has it. `keys` went out of the account.
    pub(super) fn shown(&self, boot: &Boot, keys: BTreeSet<KeyPrint>) -> OldSession {
        let name = match &self.id {
            Id::Scope(name) => name.clone(),
            Id::Process { number, began: _ } => number.to_string(),
        };
        OldSession { login: self.login.clone(), id: self.id.shown(boot), name: name.into(), programs: self.processes.iter().map(|process| process.name.as_str().into()).collect(), keys }
    }
}

/// The session that carries the order.
pub(super) struct Own {
    process: u32,
    within: Within,
}

impl Own {
    /// # Errors
    ///
    /// [`No::Runs`]: nobody can say which session it is, so none may end.
    pub(super) fn find(server: Server<'_>, own: CameBy) -> Result<Own, No> {
        match within(server.proc, own.process) {
            Read::Known(within) => Ok(Own { process: own.process, within }),
            Read::NotThere | Read::NotKnown(_) => Err(No::Runs),
        }
    }
}

/// All processes of the machine, and where each of them belongs.
struct Table {
    processes: Vec<Process>,
    /// By the number of the process: its place in the list, and where it belongs.
    rows: BTreeMap<u32, (usize, Within)>,
}

impl Table {
    fn read(proc: &Path) -> Read<Table> {
        all(proc).and_then(|found| {
            let mut table = Table { processes: Vec::with_capacity(found.len()), rows: BTreeMap::new() };
            for process in found.into_iter().filter(|process| process.state == State::Runs) {
                match within(proc, process.number) {
                    Read::Known(within) => {
                        table.rows.insert(process.number, (table.processes.len(), within));
                        table.processes.push(process);
                    }
                    // it ended while we looked
                    Read::NotThere => {}
                    Read::NotKnown(why) => return Read::NotKnown(why),
                }
            }
            Read::Known(table)
        })
    }

    /// The process and the ones above it. The count ends a row that goes in a circle, because processes ended and their numbers were given again.
    fn up<'a>(&'a self, process: &'a Process) -> impl Iterator<Item = &'a Process> {
        iter::successors(Some(process), move |at| self.rows.get(&at.parent).map(|(place, _)| &self.processes[*place])).take(64)
    }

    fn is_own(&self, process: &Process, within: &Within, own: &Own) -> bool {
        let is_in_its_scope = matches!(within, Within::Session { .. }) && *within == own.within;
        is_in_its_scope || self.up(process).any(|one| one.number == own.process)
    }

    /// The session of the account that the process is a part of.
    fn session_of(&self, process: &Process, within: &Within, open: &[connections::Open], user: u32, lingers: Lingers) -> Option<(Id, Kind)> {
        match within {
            Within::Session { user: of, name } => (*of == user).then(|| (Id::Scope(name.clone()), Kind::SignIn)),
            // with the mark they go on without anybody. Then they are in the list of what runs for the account, and a person decides
            Within::Services { user: of } => (*of == user && lingers == Lingers::No).then(|| (Id::of(process), Kind::Service)),
            Within::Sshd | Within::Elsewhere => match self.up(process).find_map(|above| open.iter().find(|open| open.process == *above)) {
                Some(connection) => (connection.user == user).then(|| (Id::of(&connection.process), Kind::SignIn)),
                None => (*within == Within::Sshd && process.is_of(user) && !is_sshd(process)).then(|| (Id::of(process), Kind::Alone)),
            },
        }
    }
}

/// All sessions of these accounts but the one of the order.
pub(super) fn of(server: Server<'_>, people: &[Person], accounts: &[&Person], own: &Own) -> Read<Vec<Session>> {
    // a mark that cannot be read counts as one that is there: then nothing of a service that has to go on is stopped, and the look says that it could not
    // read what runs for the account
    let accounts: Vec<(&Person, Lingers)> = accounts.iter().map(|person| (*person, lingers(server.place, person).unwrap_or(Lingers::Yes))).collect();
    Table::read(server.proc).and_then(|table| {
        connections::listed(server, &table.processes, people, own.process).map(|open| {
            let mut found: BTreeMap<(&str, Id), Session> = BTreeMap::new();
            for (place, within) in table.rows.values() {
                let process = &table.processes[*place];
                if table.is_own(process, within, own) {
                    continue;
                }
                for (person, lingers) in &accounts {
                    let Some((id, kind)) = table.session_of(process, within, &open, person.account.user, *lingers) else { continue };
                    let new = || Session { login: person.login.clone(), id: id.clone(), kind, processes: Vec::new() };
                    found.entry((person.login.as_str(), id.clone())).or_insert_with(new).processes.push(process.clone());
                }
            }
            found.into_values().collect()
        })
    })
}

/// Ends every session for which `ends` says yes and that these accounts have at this moment, but never the one of the order. The answer has the ones that
/// are still there.
///
/// Somebody who signs in again in the meantime has a new session, and that one stays.
pub(super) fn end(server: Server<'_>, people: &[Person], accounts: &[&Person], own: &Own, ends: &dyn Fn(&Session) -> bool) -> Read<Vec<Session>> {
    let first: Vec<Session> = match of(server, people, accounts, own) {
        Read::Known(first) => first.into_iter().filter(|session| ends(session)).collect(),
        other => return other,
    };
    if first.is_empty() {
        return Read::Known(first);
    }
    let ids: BTreeSet<&Id> = first.iter().map(|session| &session.id).collect();
    let left = || of(server, people, accounts, own).map(|now| now.into_iter().filter(|session| session.kind == Kind::Alone || ids.contains(&session.id)).collect::<Vec<Session>>());
    for person in accounts.iter().filter(|person| first.iter().any(|session| session.kind == Kind::Service && session.login == person.login)) {
        // drop: what goes on is found below
        let _ = server.system.run("systemctl", &["stop", "--quiet", "--", &format!("user@{}.service", person.account.user)], "", TO_STOP);
    }
    for signal in [Signal::End, Signal::End, Signal::Kill, Signal::Kill, Signal::Kill] {
        let now = match left() {
            Read::Known(now) => now,
            other => return other,
        };
        if now.is_empty() {
            return Read::Known(now);
        }
        // two accounts can have the same number, and then each process is in the list twice
        let processes: BTreeMap<u32, &Process> = now.iter().flat_map(|session| &session.processes).map(|process| (process.number, process)).collect();
        for process in processes.into_values() {
            // drop: the next look says whether it is gone
            let _ = server.system.end(server.proc, process, signal);
        }
        server.system.wait(ROUND);
    }
    left()
}

#[cfg(test)]
#[path = "sessions_test.rs"]
mod sessions_test;
