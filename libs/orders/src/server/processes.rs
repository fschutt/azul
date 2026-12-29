//! The processes of the machine, as `/proc` lists them, and how one of them is ended.

use std::path::Path;

use azlin_known::{bytes_of, Read, Why};

use super::{kernel, session, sockets};

/// One process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub number: u32,
    pub parent: u32,
    /// The name that it gives itself. Every program can call itself `sshd`, so the name means something only together with the user.
    pub name: String,
    pub state: State,
    /// Who started it. A program with the rights of another user, for example `passwd`, has the one who typed it here.
    pub started_by: u32,
    /// Whose rights it has.
    pub user: u32,
    /// Clock ticks since the machine was started. The number of a process that ended goes to another one later, and that one began at another time.
    pub began: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Runs,
    /// It ended, and the process that started it has not asked how yet. It does nothing any more.
    Ended,
}

impl Process {
    /// Whether it belongs to this user: it has the user's rights, or the user started it.
    #[must_use]
    pub fn is_of(&self, user: u32) -> bool {
        self.user == user || self.started_by == user
    }
}

/// How a process is told to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// The program may close its files first.
    End,
    /// The kernel ends it.
    Kill,
}

/// Reads one process. [`Read::NotThere`] when it has ended.
pub fn process(proc: &Path, number: u32) -> Read<Process> {
    let folder = proc.join(number.to_string());
    let file = |name: &str| match bytes_of(&folder.join(name), 1 << 16) {
        // a program can give itself a name that is no text. It must not hide all others by that
        Read::Known(bytes) => Read::Known(String::from_utf8_lossy(&bytes).into_owned()),
        // the kernel says "no such process" instead of "no such file" when it ends while the file is open
        Read::NotKnown(Why::Failed(_)) if matches!(folder.try_exists(), Ok(false)) => Read::NotThere,
        Read::NotThere => Read::NotThere,
        Read::NotKnown(why) => Read::NotKnown(why),
    };
    file("stat").and_then(|stat| {
        file("status").and_then(|status| {
            let line = |name: &str| status.lines().find_map(|line| line.strip_prefix(name));
            let mut users = line("Uid:").unwrap_or_default().split_whitespace().map(str::parse::<u32>);
            let state = line("State:").and_then(|state| state.trim_start().chars().next());
            match (session::above(&stat), users.next(), users.next(), state) {
                (Some(above), Some(Ok(started_by)), Some(Ok(user)), Some(state)) => Read::Known(Process {
                    number: above.number,
                    parent: above.parent,
                    name: above.name,
                    state: if matches!(state, 'Z' | 'X' | 'x') { State::Ended } else { State::Runs },
                    started_by,
                    user,
                    began: above.began,
                }),
                (Some(_) | None, _, _, _) => Read::NotKnown(Why::Unreadable),
            }
        })
    })
}

/// All processes. Not known when one of them could not be read: a list that leaves one out would say that it does not run.
pub fn all(proc: &Path) -> Read<Vec<Process>> {
    sockets::processes(proc).and_then(|numbers| {
        let mut found = Vec::with_capacity(numbers.len());
        for number in numbers {
            match process(proc, number) {
                Read::Known(process) => found.push(process),
                // it ended while we looked
                Read::NotThere => {}
                Read::NotKnown(why) => return Read::NotKnown(why),
            }
        }
        // a system can hide the processes of others. The first one is root's, and each machine has it
        if found.iter().any(|process| process.number == 1) { Read::Known(found) } else { Read::NotKnown(Why::Refused) }
    })
}

/// Tells `process` to end. [`Read::NotThere`] when it has ended already, also when its number belongs to another process by now.
pub fn end(proc: &Path, process: &Process, signal: Signal) -> Read<()> {
    // the kernel keeps the number for us from here on, so the look after it is about the one that gets the signal
    kernel::hold(process.number).and_then(|held| {
        self::process(proc, process.number).and_then(|now| if now.began == process.began { held.signal(signal) } else { Read::NotThere })
    })
}

#[cfg(test)]
#[path = "processes_test.rs"]
mod processes_test;
