//! Who calls the runner. Its socket leads to every site, and it belongs to the user that the apps run as: a guest that got out of its engine is a process
//! of that user. The filter of the system calls gives an engine no socket for it ([`azlin_syscalls`]), and this is the second wall: a process that the
//! runner started gets no answer.

use crate::{os::net::UnixStream, unit::Began};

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

/// A process: its user, its number, and how many filters of system calls stand around it (on a Mac 1 for what the runner started, 0 for all else).
#[cfg(any(test, not(windows)))]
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
            Caller::OfAnApp | Caller::NotKnown => false,
        }
    }

    /// As a service the runner has a user for itself and its apps. By hand it shares him with the proxy: then the filters tell them apart, which each
    /// process of an app has over the ones of the runner and cannot take off.
    #[cfg(any(test, not(windows)))]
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

    /// A Mac has no filters that could be counted, so the processes above the caller are asked: when this runner is one of them, the caller is an app, else
    /// it belongs to a person. Example: a shell that a person opened has the terminal above it. A program that an app starts and that lives on after the
    /// app would count as a person's; only an app without walls can start one, and the owner has to allow that first ([`crate::engine::may_start`]).
    #[cfg(target_os = "macos")]
    pub fn of(stream: &UnixStream, began: Began) -> Caller {
        let Some(peer) = crate::sys_mac::peer(stream) else { return Caller::NotKnown };
        let own = std::process::id();
        let filters = below(own, peer.number, &crate::sys_mac::parent).map(u32::from);
        let user = rustix::process::getuid().as_raw();
        Caller::told_from(Process { user, number: own, filters: Some(0) }, Process { user: peer.user, number: peer.number, filters }, began)
    }

    /// Windows: an app runs in a container that may not open the socket, and may start no process. So whatever the runner itself started is an app, and
    /// what got through the rights of the socket and was started by somebody else is the proxy or a person.
    #[cfg(windows)]
    pub fn of(stream: &UnixStream, began: Began) -> Caller {
        let own = std::process::id();
        let Ok(number) = stream.peer_process() else { return Caller::NotKnown };
        match (crate::sys_windows::parent(number), began) {
            _ if number == own => Caller::Itself,
            (None, _) => Caller::NotKnown,
            (Some(parent), _) if parent == own => Caller::OfAnApp,
            (Some(_), Began::ByHand) => Caller::ByHand,
            (Some(_), Began::Service) => Caller::Another,
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    pub fn of(_stream: &UnixStream, _began: Began) -> Caller {
        Caller::NotKnown
    }
}

/// The most steps from a process up to the first one of the machine that are looked at.
#[cfg(any(test, target_os = "macos"))]
const MOST_STEPS: usize = 64;

/// Whether `own` started the process `number`, or one above it. `None` when a process on the way has ended, or after [`MOST_STEPS`] steps.
#[cfg(any(test, target_os = "macos"))]
fn below(own: u32, number: u32, parent: &dyn Fn(u32) -> Option<u32>) -> Option<bool> {
    let mut at = number;
    for _ in 0..MOST_STEPS {
        match parent(at)? {
            above if above == own => return Some(true),
            0 | 1 => return Some(false),
            above => at = above,
        }
    }
    None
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
