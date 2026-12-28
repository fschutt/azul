//! The filter of system calls (seccomp) of a process that runs the code of strangers, compiled here to the small language that the kernel runs (classic
//! BPF), for x86-64 and ARM64.
//!
//! It is a list of what is open: a call that the list does not name does not exist for the process, and one that a newer kernel brings is closed until
//! somebody writes it down. `calls.txt` has the numbers, and the list for the box of a native job in azci ([`Who::Job`]). `engine.txt` has the
//! smaller one for the engine of an app in azrun ([`Who::Engine`], [`Who::Host`]): only what that program calls itself.
//!
//! Some calls look at their arguments: `clone` makes no namespace, `socket` opens a few families, `socketpair` one (for an engine only
//! streams: a socket of a pair of datagrams can send to any socket of this machine by its path), `personality` cannot switch the random addresses of a program off,
//! `prlimit64` is for the process itself, `prctl` has the operations that kernel.txt names, and `ioctl` cannot type words into a
//! terminal or change its driver; an engine may ask it five things (how large is the terminal, for example).
//! `fallocate` says that the disk cannot do it, as some disks do: it would take the whole disk between two looks of azci, and programs write their
//! files without it. Programs of 32 bit, which count their calls in another way, end.
//!
//! What an engine is refused can be told to another process ([`Told::ToTheWatch`]): the kernel gives that one the call, and it answers and counts
//! ([`linux::watch`]). When nobody listens, the kernel says ENOSYS by itself, so the wall stands also without the watch.

pub mod kernel;
#[cfg(target_os = "linux")]
pub mod linux;

/// One instruction: `struct sock_filter`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub code: u16,
    pub yes: u8,
    pub no: u8,
    pub k: u32,
}

/// Whose calls are looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    /// A native job of azci: any program of a Linux. `bound`: the box is held to its processors by their names, and no program may choose others.
    Job { bound: bool },
    /// The engine that runs one app.
    Engine,
    /// The process that has the engine of the server functions and splits off a process for each sandbox. It speaks to the runner and to the
    /// doors of the proxy through unix sockets, and has no others.
    Host,
}

/// Who hears of a call that an engine may not make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    Nobody,
    ToTheWatch,
}

static CALLS: &str = include_str!("calls.txt");
static ENGINE: &str = include_str!("engine.txt");

/// What the numbers of the calls belong to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
    X86_64,
    Arm64,
}

impl Machine {
    pub fn here() -> Option<Machine> {
        if cfg!(target_arch = "x86_64") {
            Some(Machine::X86_64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Machine::Arm64)
        } else {
            None
        }
    }

    /// `AUDIT_ARCH_*`: the way into the kernel that a call came by.
    pub fn way(self) -> u32 {
        match self {
            Machine::X86_64 => 0xC000_003E,
            Machine::Arm64 => 0xC000_00B7,
        }
    }
}

const LOAD: u16 = 0x20; // BPF_LD | BPF_W | BPF_ABS
const EQUAL: u16 = 0x15; // BPF_JMP | BPF_JEQ | BPF_K
const ABOVE: u16 = 0x35; // BPF_JMP | BPF_JGE | BPF_K
const ANY_BIT: u16 = 0x45; // BPF_JMP | BPF_JSET | BPF_K
const AND: u16 = 0x54; // BPF_ALU | BPF_AND | BPF_K
const ANSWER: u16 = 0x06; // BPF_RET | BPF_K
pub const OPEN: u32 = 0x7FFF_0000;
pub const END: u32 = 0x8000_0000;
/// `SECCOMP_RET_USER_NOTIF`: another process answers.
pub const TELL: u32 = 0x7FC0_0000;
const ERROR: u32 = 0x0005_0000;
pub const PRETEND: u32 = ERROR;
pub const NOT_THERE: u32 = ERROR | 38;
pub const REFUSED: u32 = ERROR | 1;
/// `EACCES`: what Landlock says of an address too.
pub const NOT_ALLOWED: u32 = ERROR | 13;
/// `EAFNOSUPPORT`: this kernel has no such sockets. Programs that can do without one go on after it, and end after a refusal: `groupadd` asks for the
/// kernel's audit socket that way, and with it every package that brings a group.
pub const NO_SUCH_SOCKET: u32 = ERROR | 97;
/// `EINVAL`: what an older kernel says of an operation of `prctl` that it does not know.
pub const NO_SUCH_SETTING: u32 = ERROR | 22;
/// `ENOTTY`: this file knows no such request.
pub const NO_SUCH_REQUEST: u32 = ERROR | 25;
/// `EOPNOTSUPP`: the C library then writes the file instead.
pub const NOT_ON_THIS_DISK: u32 = ERROR | 95;
/// Calls with this bit are those of x32, which count in another way under the same `AUDIT_ARCH`.
const X32: u32 = 0x4000_0000;
/// The flags of `clone` that ask for a namespace: cgroup, uts, ipc, user, pid, net, mount.
const NAMESPACES: u32 = 0x7E02_0000;
/// `AF_UNIX`: sockets of this machine.
const LOCAL: u32 = 1;
/// The bits of the second argument of `socket` and `socketpair` that are its type, and one of them. The others are flags.
const TYPE: u32 = 0xF;
const STREAM: u32 = 1;
const DATAGRAM: u32 = 2;
/// `SOCK_CLOEXEC` and `SOCK_NONBLOCK`.
const FLAGS_OF_A_TYPE: u32 = 0o200_0000 | 0o4000;
/// What an engine asks `clone` for: a thread as the C libraries make it (`CLONE_VM`, `FS`, `FILES`, `SIGHAND`, `THREAD`, `SYSVSEM`, `SETTLS`, `PARENT_SETTID`,
/// `CHILD_CLEARTID`, `DETACHED`), a process (`VFORK`, `CHILD_SETTID`), and the signal at its end in the low byte.
const PLAIN_CLONE: u32 = 0x017D_4FFF;
/// `AF_NETLINK` with protocol 0: how a program asks for the list of the interfaces.
const INTERFACES: u32 = 16;
/// The usual one, and those that programs ask with or for: 32 bit addresses in `uname`, and "what is it".
static PERSONALITIES: [u32; 5] = [0, 8, 0x2_0000, 0x2_0008, 0xFFFF_FFFF];
/// `TIOCSTI` and `TIOCLINUX`: words typed into a terminal in the name of its person. `TIOCSETD`: another driver of the kernel for a terminal, and the
/// old ones among them had holes.
static TYPING: [u32; 3] = [0x5412, 0x541C, 0x5423];
/// `FS_IOC_RESVSP`, `FS_IOC_RESVSP64` and `FS_IOC_ZERO_RANGE`: `fallocate` under older names.
static RESERVING: [u32; 3] = [0x4030_5828, 0x4030_582A, 0x4030_5839];

/// What an engine asks of a file by `ioctl`: is it a terminal (`TCGETS`), how large is it (`TIOCGWINSZ`), how much is there to read (`FIONREAD`), do not
/// wait (`FIONBIO`), close it at exec (`FIOCLEX`).
static REQUESTS: [u32; 5] = [0x5401, 0x5413, 0x541B, 0x5421, 0x5451];

/// The lines of the part `part` of a list.
fn part_of<'a, 'b>(list: &'a str, part: &'b str) -> impl Iterator<Item = &'a str> + use<'a, 'b> {
    let mut inside = false;
    list.lines().filter(|line| !line.starts_with('#')).filter(move |line| {
        if let Some(name) = line.strip_prefix('[').and_then(|line| line.strip_suffix(']')) {
            inside = name == part;
            return false;
        }
        inside && !line.is_empty()
    })
}

/// The names in one part of `engine.txt`.
fn named(part: &str) -> impl Iterator<Item = &'static str> + use<'_> {
    part_of(ENGINE, part).filter_map(|line| line.split(' ').next())
}

/// The calls of an engine that are open with every kind that a kernel has (`*` in engine.txt), such as each command of `fcntl`.
#[must_use]
pub fn without_kinds() -> Vec<&'static str> {
    ["open", "asked", "host"].into_iter().flat_map(|part| part_of(ENGINE, part)).filter_map(|line| line.strip_suffix(" *")).collect()
}

/// The numbers of the calls of one part of `calls.txt`.
pub fn calls(part: &str, machine: Machine) -> Vec<(&'static str, u32)> {
    part_of(CALLS, part).filter_map(|line| read(line, machine)).collect()
}

fn read(line: &'static str, machine: Machine) -> Option<(&'static str, u32)> {
    let mut words = line.split(' ');
    let name = words.next()?;
    let number = match machine {
        Machine::X86_64 => words.next(),
        Machine::Arm64 => words.nth(1),
    };
    Some((name, number?.parse().ok()?))
}

static PARTS: [&str; 4] = ["open", "asked", "pretend", "closed"];

/// The number of a call; `None` for one that this machine does not have.
#[must_use]
pub fn number_of(name: &str, machine: Machine) -> Option<u32> {
    PARTS.iter().flat_map(|part| calls(part, machine)).find(|(there, _)| *there == name).map(|(_, number)| number)
}

/// The name of a call; `None` for one that `calls.txt` does not have.
#[must_use]
pub fn name_of(number: u32, machine: Machine) -> Option<&'static str> {
    PARTS.iter().flat_map(|part| calls(part, machine)).find(|(_, there)| *there == number).map(|(name, _)| name)
}

/// The numbers of the calls of one part of the list for `who`.
pub fn list(part: &str, who: Who, machine: Machine) -> Vec<(&'static str, u32)> {
    match who {
        Who::Job { bound } => calls(part, machine).into_iter().filter(|(name, _)| !(bound && *name == "sched_setaffinity")).collect(),
        Who::Engine | Who::Host => named(part).filter_map(|name| Some((name, number_of(name, machine)?))).collect(),
    }
}

fn when(k: u32, then: &[Step]) -> Vec<Step> {
    let mut out = vec![Step { code: EQUAL, yes: 0, no: u8::try_from(then.len()).unwrap_or(u8::MAX), k }];
    out.extend_from_slice(then);
    out
}

fn answer(k: u32) -> Step {
    Step { code: ANSWER, yes: 0, no: 0, k }
}

/// The low half of the argument `number`. The kernel reads the arguments that are asked for here as numbers of 32 bit; both machines are little endian.
fn argument(number: u32) -> Step {
    Step { code: LOAD, yes: 0, no: 0, k: 16 + 8 * number }
}

/// The types and protocols of a socket, after its family was looked at: each with its answer. Every other one, and every flag of the type but the two that
/// exist, meets `refused`.
fn kinds(named: &[(u32, &[u32], u32)], refused: u32) -> Vec<Step> {
    let mut out = vec![argument(1), Step { code: ANY_BIT, yes: 0, no: 1, k: !(TYPE | FLAGS_OF_A_TYPE) }, answer(refused), Step { code: AND, yes: 0, no: 0, k: TYPE }];
    for (kind, protocols, word) in named {
        let mut then = vec![argument(2)];
        protocols.iter().for_each(|protocol| then.extend(when(*protocol, &[answer(*word)])));
        then.push(answer(refused));
        out.extend(when(*kind, &then));
    }
    out.push(answer(refused));
    out
}

/// The rest of the filter for one of the calls that look at their arguments. `refused` is what a call meets that nobody makes by accident.
fn asked(name: &str, who: Who, refused: impl Fn(u32) -> u32) -> Vec<Step> {
    let mut out = Vec::new();
    match name {
        "clone" => {
            out.push(argument(0));
            let closed = match who {
                Who::Job { .. } => NAMESPACES,
                Who::Engine | Who::Host => !PLAIN_CLONE,
            };
            out.push(Step { code: ANY_BIT, yes: 0, no: 1, k: closed });
            out.extend([answer(refused(REFUSED)), answer(OPEN)]);
        }
        "socket" => {
            out.push(argument(0));
            match who {
                Who::Job { .. } => {
                    [LOCAL, 2, 10].iter().for_each(|family| out.extend(when(*family, &[answer(OPEN)])));
                    out.extend(when(INTERFACES, &[argument(2), Step { code: EQUAL, yes: 0, no: 1, k: 0 }, answer(OPEN)]));
                }
                // The C library looks for a name service on this machine and for the addresses that the machine has, and tries the addresses of a name with
                // a datagram socket. That is refused like the others and not told: each app that looks up a name does it.
                Who::Engine => {
                    let tcp = kinds(&[(STREAM, &[0, 6], OPEN), (DATAGRAM, &[0], NO_SUCH_SOCKET)], refused(NO_SUCH_SOCKET));
                    [2, 10].iter().for_each(|family| out.extend(when(*family, &tcp)));
                    out.extend(when(LOCAL, &[answer(NO_SUCH_SOCKET)]));
                    out.extend(when(INTERFACES, &[argument(2), Step { code: EQUAL, yes: 0, no: 1, k: 0 }, answer(NO_SUCH_SOCKET)]));
                }
                // the socket of the runner, with the files of every site behind it, belongs to the user that the apps run as: so only the host has these
                Who::Host => out.extend(when(LOCAL, &kinds(&[(STREAM, &[0], OPEN)], refused(NO_SUCH_SOCKET)))),
            }
            out.push(answer(refused(NO_SUCH_SOCKET)));
        }
        // by the operations that kernel.txt names: one of a newer kernel is not there
        "prctl" => {
            out.push(argument(0));
            kernel::settings(who).into_iter().for_each(|setting| out.extend(when(setting, &[answer(OPEN)])));
            out.push(answer(match who {
                Who::Job { .. } => NO_SUCH_SETTING,
                Who::Engine | Who::Host => refused(NO_SUCH_SETTING),
            }));
        }
        "socketpair" => {
            out.push(argument(0));
            match who {
                Who::Job { .. } => out.extend(when(LOCAL, &[answer(OPEN)])),
                Who::Engine | Who::Host => out.extend(when(LOCAL, &kinds(&[(STREAM, &[0], OPEN)], refused(NO_SUCH_SOCKET)))),
            }
            out.push(answer(refused(NO_SUCH_SOCKET)));
        }
        // Without a `bind` before it, `listen` takes a port of the system's choice on every address, and Landlock looks at ports only in `bind`. So the
        // watch looks whether the socket has a port, also when nobody counts. The host has sockets of this machine only.
        "listen" => out.push(answer(if who == Who::Host { OPEN } else { TELL })),
        "fallocate" => out.push(answer(NOT_ON_THIS_DISK)),
        "personality" => {
            out.push(argument(0));
            PERSONALITIES.iter().for_each(|kind| out.extend(when(*kind, &[answer(OPEN)])));
            out.push(answer(REFUSED));
        }
        // the limits of another process are none of its business
        "prlimit64" => {
            out.push(argument(0));
            out.extend(when(0, &[answer(OPEN)]));
            out.push(answer(refused(REFUSED)));
        }
        "ioctl" => {
            out.push(argument(1));
            match who {
                Who::Job { .. } => {
                    TYPING.iter().for_each(|kind| out.extend(when(*kind, &[answer(REFUSED)])));
                    RESERVING.iter().for_each(|kind| out.extend(when(*kind, &[answer(NOT_ON_THIS_DISK)])));
                    out.push(answer(OPEN));
                }
                Who::Engine | Who::Host => {
                    REQUESTS.iter().for_each(|kind| out.extend(when(*kind, &[answer(OPEN)])));
                    out.push(answer(refused(NO_SUCH_REQUEST)));
                }
            }
        }
        // a name that nobody has a rule for stays closed
        _ => out.push(answer(NOT_THERE)),
    }
    out
}

/// The first steps of every filter: another way into the kernel ends the process, and the number of the call is held after them.
fn begun(machine: Machine) -> Vec<Step> {
    vec![
        Step { code: LOAD, yes: 0, no: 0, k: 4 },
        Step { code: EQUAL, yes: 1, no: 0, k: machine.way() },
        answer(END),
        Step { code: LOAD, yes: 0, no: 0, k: 0 },
        Step { code: ABOVE, yes: 0, no: 1, k: X32 },
        answer(NOT_THERE),
    ]
}

/// The whole filter.
#[must_use]
pub fn compiled(machine: Machine, who: Who, told: Told) -> Vec<Step> {
    let refused = |word: u32| match told {
        Told::Nobody => word,
        Told::ToTheWatch => TELL,
    };
    let mut out = begun(machine);
    let open_too = if who == Who::Host { list("host", who, machine) } else { Vec::new() };
    for (_, number) in list("open", who, machine).into_iter().chain(open_too.iter().copied()) {
        out.extend(when(number, &[answer(OPEN)]));
    }
    for (_, number) in list("pretend", who, machine) {
        out.extend(when(number, &[answer(PRETEND)]));
    }
    // open for the host and quiet for an engine: the first answer counts
    for (_, number) in list("quiet", who, machine) {
        out.extend(when(number, &[answer(NOT_THERE)]));
    }
    for (name, number) in list("asked", who, machine) {
        out.extend(when(number, &asked(name, who, refused)));
    }
    out.push(answer(refused(NOT_THERE)));
    out
}

/// A second filter for a sandbox that the host split off: what only the host needed is closed too. The kernel takes the harder answer of the two.
#[must_use]
pub fn last(machine: Machine) -> Vec<Step> {
    let mut out = begun(machine);
    for (_, number) in list("last", Who::Host, machine) {
        out.extend(when(number, &[answer(NOT_THERE)]));
    }
    // A host has sockets of this machine and no others, and a sandbox none at all: the runner gives it its connections.
    if let Some(number) = number_of("socket", machine) {
        out.extend(when(number, &[argument(0), Step { code: EQUAL, yes: 0, no: 1, k: LOCAL }, answer(NO_SUCH_SOCKET)]));
    }
    out.push(answer(OPEN));
    out
}

/// What a process asked for that its list does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Refused {
    /// A call of the system, by its number on this machine ([`name_of`]).
    Call(u32),
    /// A socket of this family (`AF_*`).
    Socket(u32),
    /// Namespaces of its own (the flags of `clone`).
    Namespace,
    /// The limits of another process.
    LimitsOfAnother,
    /// A request to a driver (`ioctl`).
    Request(u32),
    /// An operation of `prctl`.
    Setting(u32),
    /// A `listen` on a socket that was given no port.
    Address,
}

impl Refused {
    /// Reads a call that the kernel gave to the watch.
    #[must_use]
    pub fn of(number: u32, arguments: &[u64; 6], machine: Machine) -> Refused {
        let word = |at: usize| u32::try_from(arguments[at] & 0xFFFF_FFFF).unwrap_or(u32::MAX);
        match name_of(number, machine) {
            Some("socket" | "socketpair") => Refused::Socket(word(0)),
            Some("clone") => Refused::Namespace,
            Some("prlimit64") => Refused::LimitsOfAnother,
            Some("ioctl") => Refused::Request(word(1)),
            Some("prctl") => Refused::Setting(word(0)),
            Some("listen") => Refused::Address,
            Some(_) | None => Refused::Call(number),
        }
    }

    /// The number of the error that the process gets, as without a watch.
    #[must_use]
    pub fn error(self) -> i32 {
        let word = match self {
            Refused::Call(_) => NOT_THERE,
            Refused::Socket(_) => NO_SUCH_SOCKET,
            Refused::Namespace | Refused::LimitsOfAnother => REFUSED,
            Refused::Request(_) => NO_SUCH_REQUEST,
            Refused::Setting(_) => NO_SUCH_SETTING,
            Refused::Address => NOT_ALLOWED,
        };
        i32::try_from(word & 0xFFFF).unwrap_or(1)
    }

    /// The word for the kind, for programs.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Refused::Call(_) => "call",
            Refused::Socket(_) => "socket",
            Refused::Namespace => "namespace",
            Refused::LimitsOfAnother => "limits",
            Refused::Request(_) => "request",
            Refused::Setting(_) => "setting",
            Refused::Address => "address",
        }
    }

    /// The number behind the word: of the call, the family or the request.
    #[must_use]
    pub fn number(self) -> Option<u32> {
        match self {
            Refused::Call(number) | Refused::Socket(number) | Refused::Request(number) | Refused::Setting(number) => Some(number),
            Refused::Namespace | Refused::LimitsOfAnother | Refused::Address => None,
        }
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Call(number) => match Machine::here().and_then(|machine| name_of(*number, machine)) {
                Some(name) => write!(f, "the system call {name}"),
                None => write!(f, "the system call {number}"),
            },
            Refused::Socket(family) => write!(f, "a socket of the family {family}"),
            Refused::Namespace => f.write_str("a namespace"),
            Refused::LimitsOfAnother => f.write_str("the limits of another process"),
            Refused::Request(request) => write!(f, "the request {request:#x} to a driver"),
            Refused::Address => f.write_str("an address"),
            Refused::Setting(setting) => write!(f, "the operation {setting} of prctl"),
        }
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
