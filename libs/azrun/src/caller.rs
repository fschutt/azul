//! Who calls the runner. Its socket leads to every site, and it belongs to the user that the apps run as: a guest that got out of its engine is a process
//! of that user. The filter of the system calls gives an engine no socket for it ([`azlin_syscalls`]), and this is the second wall: a process that the
//! runner started gets no answer.

use std::os::unix::net::UnixStream;

use crate::unit::Began;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Caller {
    /// The runner, which asks itself whether it still answers.
    Itself,
    /// Another user, whom the rights of the socket let in: the proxy, or root.
    Another,
    /// The user of the runner, and no process of its apps: a person who runs both by hand.
    ByHand,
    /// A process of an app, or one that nobody can tell from it.
    OfAnApp,
    /// The system does not say who it is.
    NotKnown,
}

/// A process: its user, its number, and how many filters of system calls stand around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Process {
    user: u32,
    number: u32,
    filters: Option<u32>,
}

impl Caller {
    /// Whether it gets an answer.
    #[must_use]
    pub fn may_ask(self) -> bool {
        match self {
            Caller::Itself | Caller::Another | Caller::ByHand => true,
            Caller::OfAnApp => false,
            // Another system than Linux: there a person tries a site of his own.
            Caller::NotKnown => !cfg!(target_os = "linux"),
        }
    }

    /// As a service the runner has a user for itself and its apps. By hand it shares him with the proxy: then the filters tell them apart, which each
    /// process of an app has over the ones of the runner and cannot take off.
    fn told_from(own: Process, other: Process, began: Began) -> Caller {
        if other.user != own.user {
            return Caller::Another;
        }
        if other.number == own.number {
            return Caller::Itself;
        }
        match (began, own.filters, other.filters) {
            (Began::ByHand, Some(own), Some(other)) if other <= own => Caller::ByHand,
            (Began::ByHand | Began::Service, _, _) => Caller::OfAnApp,
        }
    }

    #[cfg(target_os = "linux")]
    pub fn of(stream: &UnixStream, began: Began) -> Caller {
        let Ok(peer) = rustix::net::sockopt::socket_peercred(stream) else { return Caller::NotKnown };
        let number = |pid: rustix::process::Pid| u32::try_from(pid.as_raw_nonzero().get()).unwrap_or(0);
        let process = |user: rustix::process::Uid, pid: u32| Process { user: user.as_raw(), number: pid, filters: filters(pid) };
        Caller::told_from(process(rustix::process::getuid(), std::process::id()), process(peer.uid, number(peer.pid)), began)
    }

    #[cfg(not(target_os = "linux"))]
    pub fn of(_stream: &UnixStream, _began: Began) -> Caller {
        Caller::NotKnown
    }
}

/// How many filters stand around a process; `None` for one that has ended.
#[cfg(target_os = "linux")]
fn filters(pid: u32) -> Option<u32> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    text.lines().find_map(|line| line.strip_prefix("Seccomp_filters:"))?.trim().parse().ok()
}

#[cfg(test)]
#[path = "caller_test.rs"]
mod tests;
