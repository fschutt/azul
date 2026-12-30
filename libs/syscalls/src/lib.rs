//! The filter of system calls (seccomp) of a process that runs the code of strangers, compiled here to the small language that the kernel runs (classic
//! BPF), for x86-64 and ARM64.
//!
//! It is a list of what is open: a call that the list does not name does not exist for the process, and one that a newer kernel brings is closed until
//! somebody writes it down. `calls.txt` has the numbers, and the list for the box of a native job in azci ([`Who::Job`]). `engine.txt` has the
//! smaller one for the engine of an app in azrun ([`Who::Engine`], [`Who::Host`]): only what that program calls itself.
//!
//! Some calls look at their arguments: `clone` makes no namespace, `socket` opens a few families, types and protocols, `socketpair` one family (for an engine only
//! streams: a socket of a pair of datagrams can send to any socket of this machine by its path), `personality` cannot switch the random addresses of a program off,
//! `prlimit64` is for the process itself, `prctl` has the operations that kernel.txt names, and `ioctl` cannot type words into a
//! terminal or change its driver; an engine may ask it five things (how large is the terminal, for example).
//! `fallocate` says that the disk cannot do it, as some disks do: it would take the whole disk between two looks of azci, and programs write their
//! files without it. Programs of 32 bit, which count their calls in another way, end.
//!
//! What an engine is refused can be told to another process ([`Told::ToTheWatch`]): the kernel gives that one the call, and it answers and counts
//! ([`ways::serve`]). When nobody listens, the kernel says ENOSYS by itself, so the wall stands also without the watch.
//!
//! A program of our own closes a filter on itself instead ([`node`]): it knows which calls it makes, so its list is shorter, and each of them says for what.
//! Which files and ports it reaches with them is a second lock ([`reach`], Landlock).

mod details;
pub mod kernel;
/// The beginning of the sandbox profiles on a Mac. It is a text, so it is read and tested on every system.
pub mod profile_mac;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod node;
#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod node_linux;
pub mod reach;
#[cfg(target_os = "linux")]
mod reach_linux;
#[cfg(target_os = "linux")]
pub mod ways;
#[cfg(target_os = "linux")]
pub mod worker;

mod once;
#[cfg(target_os = "linux")]
pub mod once_linux;

pub use once::{compiled_once, Word};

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
    /// The engine that runs one step of a job of azci in WebAssembly, and `node` with it, whose JavaScript runs in V8 beside that sandbox. It makes no
    /// other process, and it connects nowhere by itself: azci does it, after a look at the address ([`ways`]). So it needs the watch.
    CiEngine(Sockets),
}

/// The sockets that the engine of a step may open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sockets {
    /// Of this machine, as streams: the network inside of a job is made of them.
    pub local: Local,
    pub internet: Internet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Local {
    Open,
    Closed,
}

/// The sockets for the internet. Where they lead is looked at when they connect ([`ways`]); UDP is
/// sent without a connection, so its addresses are not checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Internet {
    /// None at all.
    Closed,
    Tcp,
    /// And UDP, for an engine that asks the DNS by itself.
    TcpAndUdp,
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
const JUMP: u16 = 0x05; // BPF_JMP | BPF_JA
const ANSWER: u16 = 0x06; // BPF_RET | BPF_K
pub const OPEN: u32 = 0x7FFF_0000;
pub const END: u32 = 0x8000_0000;
/// `SECCOMP_RET_USER_NOTIF`: another process answers.
pub const TELL: u32 = 0x7FC0_0000;
const ERROR: u32 = 0x0005_0000;
/// `EINVAL`: not with these two files. A program copies the bytes by itself after it.
pub const NOT_THESE: u32 = ERROR | 22;
/// `ENOPROTOOPT`: this socket has no such setting.
pub const NO_SUCH_OPTION: u32 = ERROR | 92;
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
/// The bits of the second argument of `socket` that are its type, and two of them.
const TYPE: u32 = 0xF;
const STREAM: u32 = 1;
const DATAGRAM: u32 = 2;
/// `SOCK_CLOEXEC` and `SOCK_NONBLOCK`.
const FLAGS_OF_A_TYPE: u32 = 0o200_0000 | 0o4000;
/// What an engine asks `clone` for: a thread as the C libraries make it (`CLONE_VM`, `FS`, `FILES`, `SIGHAND`, `THREAD`, `SYSVSEM`, `SETTLS`, `PARENT_SETTID`,
/// `CHILD_CLEARTID`, `DETACHED`), a process (`VFORK`, `CHILD_SETTID`), and the signal at its end in the low byte.
const PLAIN_CLONE: u32 = 0x017D_4FFF;
/// The flag of `clone` for a thread: without it a process is made.
const THREAD: u32 = 0x1_0000;
/// `MSG_OOB`, and `MSG_FASTOPEN`: a send that connects.
const RAW: u32 = 3;
/// The protocols of a stream (any, TCP) and of a datagram (any, UDP, the ping of IPv4 and of IPv6). SCTP, MPTCP and UDP-Lite are not among them.
static OF_STREAMS: [u32; 2] = [0, 6];
static OF_DATAGRAMS: [u32; 4] = [0, 17, 1, 58];
/// Settings of a socket that put a program or another protocol of the kernel into it: the level, and the names. `SO_ATTACH_FILTER`, `SO_ATTACH_BPF`,
/// `SO_ATTACH_REUSEPORT_CBPF`, `SO_ATTACH_REUSEPORT_EBPF`; `TCP_ULP` (TLS in the kernel, and others).
static SETTINGS: [(u32, &[u32]); 2] = [(1, &[26, 50, 51, 52]), (6, &[31])];
const OUT_OF_BAND: u32 = 1;
const ODD_SENDS: u32 = 0x2000_0001;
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

/// What an engine asks of an open file by `fcntl`: another number for it (`F_DUPFD`, `F_DUPFD_CLOEXEC`), its flags (`F_GETFD`, `F_SETFD`, `F_GETFL`,
/// `F_SETFL`), locks (`F_GETLK`, `F_SETLK`, `F_SETLKW`, `F_OFD_GETLK`, `F_OFD_SETLK`, `F_OFD_SETLKW`) and the size of a pipe (`F_SETPIPE_SZ`,
/// `F_GETPIPE_SZ`). Closed are for example `F_SETLEASE`, which makes others wait up to 45 seconds when they open the file, and `F_SETOWN`, which has the
/// kernel send a signal to any process.
static COMMANDS: [u32; 14] = [0, 1, 2, 3, 4, 5, 6, 7, 36, 37, 38, 1030, 1031, 1032];
/// `MFD_CLOEXEC`, all that an engine asks `memfd_create` for: a file in memory without a name, closed when another program starts.
const CLOSED_AT_EXEC: u32 = 1;
/// The bits of the flags of `open` that say how: 0 reads, 1 writes, 2 does both. 3 does neither: the handle is good for `fchmod` and for leases, and Landlock
/// asks for no right on the file.
const ACCESS: u32 = 3;
/// `O_TRUNC`: the file is emptied when it is opened, also by a handle that only reads. Landlock before Linux 6.2 asks for the right to read alone then, and
/// an app may read the engine's compiled code, which it shares with the other sites.
const EMPTIED: u32 = 0o1000;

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

/// The calls of an engine that are open with kinds that nobody has named (`*` in engine.txt), such as each flag of `mmap`.
#[must_use]
pub fn without_kinds() -> Vec<&'static str> {
    ["open", "asked", "host", "ci"].into_iter().flat_map(|part| part_of(ENGINE, part)).filter_map(|line| line.strip_suffix(" *")).collect()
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

static PARTS: [&str; 5] = ["open", "asked", "lends", "pretend", "closed"];

/// The number of a call; `None` for one that this machine does not have.
#[must_use]
pub fn number_of(name: &str, machine: Machine) -> Option<u32> {
    PARTS.iter().flat_map(|part| calls(part, machine)).find(|(there, _)| *there == name).map(|(_, number)| number)
}

/// The name of a call; `None` for one that `calls.txt` does not have.
#[must_use]
pub fn name_of(number: u32, machine: Machine) -> Option<&'static str> {
    // takes no memory: a signal handler asks too (`node_linux.rs`)
    PARTS.iter().flat_map(|part| part_of(CALLS, part)).filter_map(|line| read(line, machine)).find(|(_, there)| *there == number).map(|(name, _)| name)
}

/// The numbers of the calls of one part of the list for `who`.
pub fn list(part: &str, who: Who, machine: Machine) -> Vec<(&'static str, u32)> {
    // read once: a look at the whole file for each name costs more than the start of the process
    let all: Vec<(&'static str, u32)> = PARTS.iter().flat_map(|part| calls(part, machine)).collect();
    let numbered = |name: &'static str| all.iter().find(|(there, _)| *there == name).copied();
    match who {
        Who::Job { bound } => calls(part, machine).into_iter().filter(|(name, _)| !(bound && *name == "sched_setaffinity")).collect(),
        Who::CiEngine(_) => {
            match part {
                "open" => named("open").chain(named("ci")).filter_map(numbered).collect(),
                "asked" | "quiet" => named(part).filter_map(numbered).collect(),
                _ => Vec::new(),
            }
        }
        Who::Engine | Who::Host => named(part).filter_map(numbered).collect(),
    }
}

/// `then` for the number `k`, and what stands behind it for every other one. A comparison jumps over 255 steps at most. A longer `then` has a jump of its own
/// in front, which has 32 bits for the way: cut to 255, the comparison would lead into the middle of the rule of another call.
fn when(k: u32, then: &[Step]) -> Vec<Step> {
    let mut out = match u8::try_from(then.len()) {
        Ok(over) => vec![Step { code: EQUAL, yes: 0, no: over, k }],
        // a length past 32 bits leads behind the end of the filter, and the kernel takes none that does
        Err(_) => vec![Step { code: EQUAL, yes: 1, no: 0, k }, Step { code: JUMP, yes: 0, no: 0, k: u32::try_from(then.len()).unwrap_or(u32::MAX) }],
    };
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

/// The sockets of an engine for the internet. The rules of Landlock for ports look at plain TCP only, so
/// any other type or protocol would reach every port of the machine.
fn internet(open: Internet, refused: u32) -> Vec<Step> {
    let streams = (STREAM, match open { Internet::Closed => [].as_slice(), Internet::Tcp | Internet::TcpAndUdp => &OF_STREAMS }, OPEN);
    let datagrams = match open {
        Internet::TcpAndUdp => (DATAGRAM, [0, 17].as_slice(), OPEN),
        // The C libraries sort the addresses of a name with such a socket and go on without: refused, and not told. glibc asks with protocol 0, musl with UDP.
        Internet::Closed | Internet::Tcp => (DATAGRAM, [0, 17].as_slice(), NO_SUCH_SOCKET),
    };
    let then = kinds(&[streams, datagrams], refused);
    [2, 10].iter().flat_map(|family| when(*family, &then)).collect()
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

/// Sockets of this machine for an engine: streams, and no other type.
fn local_streams(refused: u32) -> Vec<Step> {
    when(LOCAL, &kinds(&[(STREAM, &[0], OPEN)], refused))
}

/// The rest of the filter for one of the calls that look at their arguments, for example `socket`: TCP is open, `AF_PACKET` ends with `EAFNOSUPPORT`.
/// `refused` turns the error of a suspicious call into "tell the watch" where there is one.
fn asked(name: &str, who: Who, refused: impl Fn(u32) -> u32) -> Vec<Step> {
    let mut out = Vec::new();
    match name {
        "clone" => {
            out.push(argument(0));
            if let Who::CiEngine(_) = who {
                out.push(Step { code: ANY_BIT, yes: 1, no: 0, k: THREAD });
                out.push(answer(refused(REFUSED)));
            }
            let closed = match who {
                Who::Job { .. } => NAMESPACES,
                Who::Engine | Who::Host | Who::CiEngine(_) => !PLAIN_CLONE,
            };
            out.push(Step { code: ANY_BIT, yes: 0, no: 1, k: closed });
            out.extend([answer(refused(REFUSED)), answer(OPEN)]);
        }
        "socket" => {
            out.push(argument(0));
            match who {
                Who::Job { .. } => {
                    out.extend(when(LOCAL, &[answer(OPEN)]));
                    let mut then = vec![argument(1), Step { code: AND, yes: 0, no: 0, k: TYPE }];
                    for (kind, protocols) in [(STREAM, OF_STREAMS.as_slice()), (DATAGRAM, OF_DATAGRAMS.as_slice())] {
                        let mut by_protocol = vec![argument(2)];
                        protocols.iter().for_each(|protocol| by_protocol.extend(when(*protocol, &[answer(OPEN)])));
                        by_protocol.push(answer(NO_SUCH_SOCKET));
                        then.extend(when(kind, &by_protocol));
                    }
                    // `ping` tries this one first, and goes on without it after a refusal
                    then.extend(when(RAW, &[answer(REFUSED)]));
                    then.push(answer(NO_SUCH_SOCKET));
                    [2, 10].iter().for_each(|family| out.extend(when(*family, &then)));
                    out.extend(when(INTERFACES, &[argument(2), Step { code: EQUAL, yes: 0, no: 1, k: 0 }, answer(OPEN)]));
                }
                // The C library looks for a name service on this machine and for the addresses that the machine has, and asks the DNS after it.
                // That is refused like the others and not told: each app that looks up a name does it.
                Who::Engine => {
                    out.extend(internet(Internet::Tcp, refused(NO_SUCH_SOCKET)));
                    out.extend(when(LOCAL, &[answer(NO_SUCH_SOCKET)]));
                    out.extend(when(INTERFACES, &[argument(2), Step { code: EQUAL, yes: 0, no: 1, k: 0 }, answer(NO_SUCH_SOCKET)]));
                }
                // the socket of the runner, with the files of every site behind it, belongs to the user that the apps run as: so only the host has these
                Who::Host => out.extend(local_streams(refused(NO_SUCH_SOCKET))),
                Who::CiEngine(sockets) => {
                    out.extend(internet(sockets.internet, refused(NO_SUCH_SOCKET)));
                    match sockets.local {
                        Local::Open => out.extend(local_streams(refused(NO_SUCH_SOCKET))),
                        // the C library looks for a name service on this machine that way
                        Local::Closed => out.extend(when(LOCAL, &[answer(NO_SUCH_SOCKET)])),
                    }
                    // and for the addresses that the machine has
                    out.extend(when(INTERFACES, &[argument(2), Step { code: EQUAL, yes: 0, no: 1, k: 0 }, answer(NO_SUCH_SOCKET)]));
                }
            }
            out.push(answer(refused(NO_SUCH_SOCKET)));
        }
        // by the operations that kernel.txt names: one of a newer kernel is not there
        "prctl" => {
            out.push(argument(0));
            kernel::settings(who).into_iter().for_each(|setting| out.extend(when(setting, &[answer(OPEN)])));
            out.push(answer(match who {
                Who::Job { .. } => NO_SUCH_SETTING,
                Who::Engine | Who::Host | Who::CiEngine(_) => refused(NO_SUCH_SETTING),
            }));
        }
        "socketpair" => {
            out.push(argument(0));
            match who {
                Who::Job { .. } => out.extend(when(LOCAL, &[answer(OPEN)])),
                Who::Engine | Who::Host | Who::CiEngine(_) => out.extend(local_streams(refused(NO_SUCH_SOCKET))),
            }
            out.push(answer(refused(NO_SUCH_SOCKET)));
        }
        // The watch looks at the address and makes the call, whoever hears of the refusals. A `listen` on a socket without a port takes one of the system's
        // choice on every address, and the rules of Landlock for ports look at `bind` and `connect` only. The host has sockets of this machine only.
        "connect" | "bind" | "listen" => out.push(answer(if who == Who::Host { OPEN } else { TELL })),
        // Landlock looks at no mode of a file. The files of a step belong to its job alone.
        "fchmod" => out.push(answer(match who {
            Who::Engine => TELL,
            Who::Host => PRETEND,
            Who::Job { .. } | Who::CiEngine(_) => OPEN,
        })),
        // The flags of the call: those in a message behind its pointer are not seen here, and the kernel puts the ones of the call in their place.
        "sendto" | "sendmmsg" | "sendmsg" => {
            out.push(argument(if name == "sendmsg" { 2 } else { 3 }));
            let (odd, word) = match who {
                // programs know this answer; only old ones such as `telnet` send urgent data
                Who::Job { .. } => (OUT_OF_BAND, NOT_ON_THIS_DISK),
                Who::Engine | Who::Host | Who::CiEngine(_) => (ODD_SENDS, refused(REFUSED)),
            };
            out.push(Step { code: ANY_BIT, yes: 0, no: 1, k: odd });
            out.extend([answer(word), answer(OPEN)]);
        }
        "setsockopt" => {
            let word = match who {
                Who::Job { .. } => NO_SUCH_OPTION,
                Who::Engine | Who::Host | Who::CiEngine(_) => refused(NO_SUCH_OPTION),
            };
            for (level, names) in SETTINGS {
                let mut then = vec![argument(2)];
                names.iter().for_each(|name| then.extend(when(*name, &[answer(word)])));
                then.push(answer(OPEN));
                out.push(argument(1));
                out.extend(when(level, &then));
            }
            out.push(answer(OPEN));
        }
        "fcntl" => {
            out.push(argument(1));
            COMMANDS.iter().for_each(|command| out.extend(when(*command, &[answer(OPEN)])));
            out.push(answer(refused(NO_SUCH_SETTING)));
        }
        "open" | "openat" => {
            out.extend([argument(if name == "open" { 1 } else { 2 }), Step { code: AND, yes: 0, no: 0, k: ACCESS | EMPTIED }]);
            [ACCESS, ACCESS | EMPTIED, EMPTIED].into_iter().for_each(|closed| out.extend(when(closed, &[answer(refused(NOT_ALLOWED))])));
            out.push(answer(OPEN));
        }
        "fallocate" => out.push(answer(NOT_ON_THIS_DISK)),
        // The memory that the processes of a guest share. Pages of 2 MB and more, which the whole machine has few of, are a flag too, and stay closed.
        "memfd_create" => {
            out.push(argument(1));
            out.extend(when(CLOSED_AT_EXEC, &[answer(OPEN)]));
            out.push(answer(refused(NOT_THERE)));
        }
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
                Who::Engine | Who::Host | Who::CiEngine(_) => {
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
    for (_, number) in list("lends", who, machine) {
        out.extend(when(number, &[answer(NOT_THESE)]));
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

/// What a program that works alone has no use for ([`alone`]).
///
/// The first line makes a process. The others change what is written about a file and not what is in it, and Landlock looks at none of them: a program that
/// may open one disk and no file could still take the right to read away from the folder of every other disk, when both belong to its user.
static NOT_ALONE: [&str; 15] = [
    "fork", "vfork",
    "chmod", "fchmod", "fchmodat",
    "setxattr", "lsetxattr", "fsetxattr", "removexattr", "lremovexattr", "fremovexattr",
    "utime", "utimes", "futimesat", "utimensat",
];

/// A second filter over that of a job, for one program that does one thing and ends, for example `mkfs.xfs`. It makes no other process: that one would go on
/// after the program has ended, with everything that was handed to it. It can start threads, and it changes no mode, attribute or time of a file. The kernel
/// takes the harder answer of the two filters.
#[must_use]
pub fn alone(machine: Machine) -> Vec<Step> {
    let mut out = begun(machine);
    for number in NOT_ALONE.iter().filter_map(|name| number_of(name, machine)) {
        out.extend(when(number, &[answer(NOT_THERE)]));
    }
    if let Some(number) = number_of("clone", machine) {
        out.extend(when(number, &[argument(0), Step { code: ANY_BIT, yes: 1, no: 0, k: THREAD }, answer(REFUSED)]));
    }
    out.push(answer(OPEN));
    out
}

/// How the signals of a process are kept inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signals {
    /// By the rules of Landlock that the caller puts on the process too: they do it from version 6 on (Linux 6.12).
    ByLandlock,
    /// By a second filter, on an older kernel ([`ToItself`]).
    ByFilter,
}

impl Signals {
    /// `version` is the one of Landlock on this machine, 0 without it. The caller puts its rules on the process, with the scope for signals.
    #[must_use]
    pub fn of_landlock(version: u32) -> Signals {
        if version >= 6 { Signals::ByLandlock } else { Signals::ByFilter }
    }
}

/// The second filter for an older kernel: `tgkill` reaches the process itself and no other one. Every program ends with it when it calls `abort`, so it
/// stays open. The other ways to send a signal are closed in the list of an engine.
///
/// The number of the process is known after the fork only, so the filter is made before it with a gap.
#[derive(Clone, Copy, Debug)]
pub struct ToItself([Step; 12]);

impl ToItself {
    /// Where the number of the process stands.
    const OWN: usize = 8;

    /// `None` for a machine without the call.
    #[must_use]
    pub fn new(machine: Machine) -> Option<ToItself> {
        let mut then = vec![argument(0)];
        then.extend(when(0, &[answer(OPEN)]));
        then.push(answer(REFUSED));
        let mut out = begun(machine);
        out.extend(when(number_of("tgkill", machine)?, &then));
        out.push(answer(OPEN));
        out.try_into().ok().map(ToItself)
    }

    /// The filter for the process with the number `own`. Allocates nothing.
    #[must_use]
    pub fn of(mut self, own: u32) -> [Step; 12] {
        self.0[Self::OWN].k = own;
        self.0
    }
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
    /// An address of another program: a `connect` that is not for the job, a `bind` to a port that is not of the app, or a `listen` without a port.
    Address,
    /// Urgent data (`MSG_OOB`), or a send that connects (`MSG_FASTOPEN`).
    Sending,
    /// An operation of `prctl`.
    Setting(u32),
    /// A setting of a socket, by its name (`setsockopt`): a program for it, or another protocol inside of it.
    Option(u32),
    /// A command of `fcntl`, for example 1024 (`F_SETLEASE`).
    Command(u32),
    /// A file with the access mode 3, or one that is emptied and not written (`open`, `openat`).
    Opening,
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
            Some("connect" | "bind" | "listen") => Refused::Address,
            Some("sendto" | "sendmsg" | "sendmmsg") => Refused::Sending,
            Some("prctl") => Refused::Setting(word(0)),
            Some("setsockopt") => Refused::Option(word(2)),
            Some("fcntl") => Refused::Command(word(1)),
            Some("open" | "openat") => Refused::Opening,
            Some(_) | None => Refused::Call(number),
        }
    }

    /// The number of the error that the process gets, as without a watch.
    #[must_use]
    pub fn error(self) -> i32 {
        let word = match self {
            Refused::Call(_) => NOT_THERE,
            Refused::Socket(_) => NO_SUCH_SOCKET,
            Refused::Namespace | Refused::LimitsOfAnother | Refused::Sending => REFUSED,
            Refused::Address | Refused::Opening => NOT_ALLOWED,
            Refused::Request(_) => NO_SUCH_REQUEST,
            Refused::Setting(_) | Refused::Command(_) => NO_SUCH_SETTING,
            Refused::Option(_) => NO_SUCH_OPTION,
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
            Refused::Address => "address",
            Refused::Sending => "sending",
            Refused::Setting(_) => "setting",
            Refused::Option(_) => "option",
            Refused::Command(_) => "command",
            Refused::Opening => "opening",
        }
    }

    /// The number behind the word: of the call, the family or the request.
    #[must_use]
    pub fn number(self) -> Option<u32> {
        match self {
            Refused::Call(number) | Refused::Socket(number) | Refused::Request(number) | Refused::Setting(number) | Refused::Option(number) | Refused::Command(number) => Some(number),
            Refused::Namespace | Refused::LimitsOfAnother | Refused::Address | Refused::Sending | Refused::Opening => None,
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
            Refused::Namespace => f.write_str("a namespace, or another process"),
            Refused::LimitsOfAnother => f.write_str("the limits of another process"),
            Refused::Address => f.write_str("an address or a port that is not its own"),
            Refused::Sending => f.write_str("a way of sending that is closed"),
            Refused::Request(request) => write!(f, "the request {request:#x} to a driver"),
            Refused::Setting(setting) => write!(f, "the operation {setting} of prctl"),
            Refused::Option(option) => write!(f, "the setting {option} of a socket"),
            Refused::Command(command) => write!(f, "the command {command} for an open file"),
            Refused::Opening => f.write_str("a way to open a file that is closed"),
        }
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
