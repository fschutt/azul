//! The second filter of system calls over a program of another machine. The first one is that of a native box (`own_filter.rs`): a box has a network,
//! a user list and a process list of its own, and this program has none of that, it runs as the user of azci. So these go as well:
//!
//! - every socket (a service of the user, asked over one, would do for the program what it may not do itself), but a connected pair of streams;
//! - signals to a process that is not the first one of the program or its group, unless the kernel holds them back itself (Landlock from ABI 6);
//! - the owner of a file or a socket, who gets a signal when something arrives there;
//! - the limits and the turn of other processes;
//! - what changes the mode, the times and the attributes of a file by its path: Landlock does not look at these;
//! - the message queues and the shared memory that all programs of a user have together.
//!
//! The kernel takes the harder answer of two filters.

use crate::own_filter::{self, Machine, Step, NOT_ON_THIS_DISK, NOT_THERE, NO_SUCH_SOCKET, OPEN, REFUSED};

const LOAD: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
const EQUAL: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
const ONLY_BITS: u16 = 0x54; // BPF_ALU | BPF_AND | BPF_K
const ANSWER: u16 = 0x06; // BPF_RET | BPF_K

/// What is asked about a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    /// Never, with this answer.
    No(u32),
    /// Only for process 0 (the caller, or its group) or the first process of the program, named by this argument.
    Own(u32),
    /// Only for the first process, named by the first argument.
    First,
    /// `socketpair` of a stream: a pair of datagram sockets can still send to any other.
    Stream,
    /// `fcntl` without the numbers that name who gets a signal.
    NoOwner,
    /// `ioctl` without the same.
    NoOwnerOfSocket,
    /// Only for an open file: the path (this argument) is null.
    OpenFile(u32),
}

/// `signals`: whether the program may send signals by number, because the kernel keeps them inside.
fn rules(signals: bool) -> Vec<(&'static str, Rule)> {
    let mut rules = vec![("socket", Rule::No(NO_SUCH_SOCKET)), ("socketpair", Rule::Stream)];
    rules.extend(["chmod", "fchmodat", "utime", "utimes", "futimesat"].map(|name| (name, Rule::No(REFUSED))));
    rules.push(("utimensat", Rule::OpenFile(1)));
    rules.extend(["setxattr", "lsetxattr", "removexattr", "lremovexattr"].map(|name| (name, Rule::No(NOT_ON_THIS_DISK))));
    rules.extend(["mq_open", "mq_unlink", "msgget", "msgctl", "msgsnd", "msgrcv", "semget", "semctl", "semop", "semtimedop", "shmget", "shmctl", "shmat"].map(|name| (name, Rule::No(NOT_THERE))));
    rules.extend([("prlimit64", Rule::Own(0)), ("setpriority", Rule::Own(1)), ("ioprio_set", Rule::Own(1))]);
    rules.extend(["sched_setaffinity", "sched_setattr", "sched_setparam", "sched_setscheduler"].map(|name| (name, Rule::Own(0))));
    // Landlock holds back such a signal only when it is sent. The number is refused at once on every kernel, so a program behaves the same everywhere.
    rules.extend([("fcntl", Rule::NoOwner), ("ioctl", Rule::NoOwnerOfSocket)]);
    if !signals {
        rules.extend([("kill", Rule::Own(0)), ("tgkill", Rule::First), ("rt_sigqueueinfo", Rule::First), ("rt_tgsigqueueinfo", Rule::First)]);
        rules.extend(["tkill", "pidfd_send_signal"].map(|name| (name, Rule::No(REFUSED))));
    }
    rules
}

fn answer(k: u32) -> Step {
    Step { code: ANSWER, yes: 0, no: 0, k }
}

/// `then` when the number that is loaded is `k`.
fn when(k: u32, then: u32) -> [Step; 2] {
    [Step { code: EQUAL, yes: 0, no: 1, k }, answer(then)]
}

/// The low half of an argument, or the high one.
fn argument(number: u32, high: bool) -> Step {
    Step { code: LOAD, yes: 0, no: 0, k: 16 + 8 * number + if high { 4 } else { 0 } }
}

/// The end of the filter for one call; `first` is the number of the first process.
fn asked(rule: Rule, first: u32) -> Vec<Step> {
    let mut out = Vec::new();
    match rule {
        Rule::No(no) => out.push(answer(no)),
        Rule::Own(at) => {
            out.push(argument(at, false));
            out.extend(when(0, OPEN));
            out.extend(when(first, OPEN));
            out.push(answer(REFUSED));
        }
        Rule::First => {
            out.push(argument(0, false));
            out.extend(when(first, OPEN));
            out.push(answer(REFUSED));
        }
        Rule::Stream => {
            out.push(argument(1, false));
            // the kind stands in the low four bits, flags above them
            out.push(Step { code: ONLY_BITS, yes: 0, no: 0, k: 0xF });
            out.extend(when(1, OPEN));
            out.push(answer(NO_SUCH_SOCKET));
        }
        // F_SETOWN, F_SETOWN_EX
        Rule::NoOwner => {
            out.push(argument(1, false));
            out.extend(when(8, REFUSED));
            out.extend(when(15, REFUSED));
            out.push(answer(OPEN));
        }
        // FIOSETOWN, SIOCSPGRP
        Rule::NoOwnerOfSocket => {
            out.push(argument(1, false));
            out.extend(when(0x8901, REFUSED));
            out.extend(when(0x8902, REFUSED));
            out.push(answer(OPEN));
        }
        Rule::OpenFile(at) => {
            out.push(argument(at, false));
            out.extend([Step { code: EQUAL, yes: 1, no: 0, k: 0 }, answer(REFUSED), argument(at, true)]);
            out.extend(when(0, OPEN));
            out.push(answer(REFUSED));
        }
    }
    out
}

/// The number of a call that the first filter leaves open; one that it closes needs no rule here.
fn number(name: &str, machine: Machine) -> Option<u32> {
    ["open", "asked"].iter().flat_map(|part| own_filter::calls(part, machine)).find(|(there, _)| *there == name).map(|(_, number)| number)
}

/// The whole filter. Another machine than `machine` is ended by the first filter.
fn compiled(machine: Machine, signals: bool, first: u32) -> Vec<Step> {
    let mut out = vec![Step { code: LOAD, yes: 0, no: 0, k: 0 }];
    for (name, rule) in rules(signals) {
        if let Some(number) = number(name, machine) {
            let then = asked(rule, first);
            out.push(Step { code: EQUAL, yes: 0, no: u8::try_from(then.len()).unwrap_or(u8::MAX), k: number });
            out.extend(then);
        }
    }
    out.push(answer(OPEN));
    out
}

/// Puts both filters over this process and all that it starts. `no_new_privs` is set already.
pub fn install(signals: bool) -> std::io::Result<()> {
    let filter = compiled(Machine::here().ok_or(std::io::ErrorKind::Unsupported)?, signals, std::process::id());
    let program = libc::sock_fprog { len: u16::try_from(filter.len()).map_err(|_| std::io::ErrorKind::InvalidInput)?, filter: filter.as_ptr().cast_mut().cast() };
    // SAFETY: the struct and the instructions behind it live until the call returns, `Step` has the layout of `sock_filter`, and the kernel copies them.
    if unsafe { libc::syscall(libc::SYS_seccomp, 1u64, 0u64, &raw const program) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    own_filter::install(false)
}

#[cfg(test)]
#[path = "exe_filter_test.rs"]
mod tests;
