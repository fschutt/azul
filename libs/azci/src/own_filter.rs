//! The filter of system calls of a native box, compiled here to the small language that the kernel runs (classic BPF).
//!
//! It is a list of what is open (`own_box_calls.txt`, for x86-64 and ARM64): a call that the list does not name does not exist in the box, and one
//! that a newer kernel brings is closed until somebody writes it down. Some calls look at their arguments: `clone` makes no namespace, `socket` opens
//! three families and the list of the interfaces, `socketpair` one, `personality` turns nothing off, and `ioctl` types nothing into a terminal and
//! gives it no other driver. `fallocate` says that the disk cannot do it, as some disks do: it would take the whole disk between two looks of azci, and
//! programs write their files without it. Programs of 32 bit, which count their calls in another way, end.

/// One instruction: `struct sock_filter`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub code: u16,
    pub yes: u8,
    pub no: u8,
    pub k: u32,
}

static CALLS: &str = include_str!("own_box_calls.txt");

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
const ANSWER: u16 = 0x06; // BPF_RET | BPF_K
pub const OPEN: u32 = 0x7FFF_0000;
pub const END: u32 = 0x8000_0000;
const ERROR: u32 = 0x0005_0000;
pub const NOTHING: u32 = ERROR;
pub const NOT_THERE: u32 = ERROR | 38;
pub const REFUSED: u32 = ERROR | 1;
/// `EAFNOSUPPORT`: this kernel has no such sockets. Programs that can do without one go on after it, and end after a refusal: `groupadd` asks for the
/// kernel's audit socket that way, and with it every package that brings a group.
pub const NO_SUCH_SOCKET: u32 = ERROR | 97;
/// `EOPNOTSUPP`: the C library then writes the file instead.
pub const NOT_ON_THIS_DISK: u32 = ERROR | 95;
/// Calls with this bit are those of x32, which count in another way under the same `AUDIT_ARCH`.
const X32: u32 = 0x4000_0000;
/// The flags of `clone` that ask for a namespace: cgroup, uts, ipc, user, pid, net, mount.
const NAMESPACES: u32 = 0x7E02_0000;
/// Sockets of this machine, IPv4 and IPv6. The others reach parts of the kernel that no job needs.
pub static SOCKETS: [u32; 3] = [1, 2, 10];
/// `AF_NETLINK` with protocol 0: how a program asks for the list of the interfaces.
const INTERFACES: u32 = 16;
/// The usual one, and those that programs ask with or for: 32 bit addresses in `uname`, and "what is it".
static PERSONALITIES: [u32; 5] = [0, 8, 0x2_0000, 0x2_0008, 0xFFFF_FFFF];
/// `TIOCSTI` and `TIOCLINUX`: words typed into a terminal in the name of its person. `TIOCSETD`: another driver of the kernel for a terminal, and the
/// old ones among them had holes.
static TYPING: [u32; 3] = [0x5412, 0x541C, 0x5423];
/// `FS_IOC_RESVSP`, `FS_IOC_RESVSP64` and `FS_IOC_ZERO_RANGE`: `fallocate` under older names.
static RESERVING: [u32; 3] = [0x4030_5828, 0x4030_582A, 0x4030_5839];

/// The numbers of the calls of one part of the list.
pub fn calls(part: &str, machine: Machine) -> Vec<(&'static str, u32)> {
    let mut inside = false;
    let mut found = Vec::new();
    for line in CALLS.lines().filter(|line| !line.starts_with('#')) {
        if let Some(name) = line.strip_prefix('[').and_then(|line| line.strip_suffix(']')) {
            inside = name == part;
        } else if inside {
            let words: Vec<&str> = line.split(' ').collect();
            let number = words.get(if machine == Machine::X86_64 { 1 } else { 2 }).and_then(|number| number.parse().ok());
            found.extend(words.first().copied().zip(number));
        }
    }
    found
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

/// The rest of the filter for one of the calls that look at their arguments.
fn asked(name: &str) -> Vec<Step> {
    let mut out = Vec::new();
    match name {
        "clone" => {
            out.push(argument(0));
            out.push(Step { code: ANY_BIT, yes: 0, no: 1, k: NAMESPACES });
            out.extend([answer(REFUSED), answer(OPEN)]);
        }
        "socket" => {
            out.push(argument(0));
            SOCKETS.iter().for_each(|family| out.extend(when(*family, &[answer(OPEN)])));
            out.extend(when(INTERFACES, &[argument(2), Step { code: EQUAL, yes: 0, no: 1, k: 0 }, answer(OPEN)]));
            out.push(answer(NO_SUCH_SOCKET));
        }
        "socketpair" => {
            out.push(argument(0));
            out.extend(when(SOCKETS[0], &[answer(OPEN)]));
            out.push(answer(NO_SUCH_SOCKET));
        }
        "fallocate" => out.push(answer(NOT_ON_THIS_DISK)),
        "personality" => {
            out.push(argument(0));
            PERSONALITIES.iter().for_each(|kind| out.extend(when(*kind, &[answer(OPEN)])));
            out.push(answer(REFUSED));
        }
        "ioctl" => {
            out.push(argument(1));
            TYPING.iter().for_each(|kind| out.extend(when(*kind, &[answer(REFUSED)])));
            RESERVING.iter().for_each(|kind| out.extend(when(*kind, &[answer(NOT_ON_THIS_DISK)])));
            out.push(answer(OPEN));
        }
        // a name that nobody has a rule for stays closed
        _ => out.push(answer(NOT_THERE)),
    }
    out
}

/// The whole filter. `bound`: the box is held to its processors by their names, and no program may choose others.
pub fn compiled(machine: Machine, bound: bool) -> Vec<Step> {
    let mut out = vec![Step { code: LOAD, yes: 0, no: 0, k: 4 }];
    out.push(Step { code: EQUAL, yes: 1, no: 0, k: machine.way() });
    out.push(answer(END));
    out.push(Step { code: LOAD, yes: 0, no: 0, k: 0 });
    out.extend([Step { code: ABOVE, yes: 0, no: 1, k: X32 }, answer(NOT_THERE)]);
    for (name, number) in calls("open", machine) {
        if !(bound && name == "sched_setaffinity") {
            out.extend(when(number, &[answer(OPEN)]));
        }
    }
    for (_, number) in calls("nothing", machine) {
        out.extend(when(number, &[answer(NOTHING)]));
    }
    for (name, number) in calls("asked", machine) {
        out.extend(when(number, &asked(name)));
    }
    out.push(answer(NOT_THERE));
    out
}

/// Puts the filter over the process that calls it and all that it starts. It can never be taken off again.
#[cfg(target_os = "linux")]
pub fn install(bound: bool) -> std::io::Result<()> {
    let filter = compiled(Machine::here().ok_or(std::io::ErrorKind::Unsupported)?, bound);
    let program = libc::sock_fprog { len: u16::try_from(filter.len()).map_err(|_| std::io::ErrorKind::InvalidInput)?, filter: filter.as_ptr().cast_mut().cast() };
    // SAFETY: the struct and the instructions behind it live until the call returns, `Step` has the layout of `sock_filter`, and the kernel copies them.
    let done = unsafe { libc::syscall(libc::SYS_seccomp, 1u64, 0u64, &raw const program) };
    if done == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

#[cfg(test)]
#[path = "own_filter_test.rs"]
mod tests;
