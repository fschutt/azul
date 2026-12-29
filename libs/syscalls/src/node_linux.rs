//! How a program of our own closes the filter on itself ([`shut`]), and what it says of a call that is refused then.

use std::{
    io,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

use crate::{
    linux::{here, no_new_rights, put, threads},
    name_of,
    node::{compiled, Node},
    Machine,
};

/// Which step failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The number of threads, from /proc/self/task.
    Threads,
    /// No program that this one starts gets more rights (`PR_SET_NO_NEW_PRIVS`): the kernel asks for it before a filter.
    NoNewRights,
    /// The function that answers a refused call, and its signal.
    Answer,
    Filter,
}

/// Why the filter does not stand. The program must not go on.
#[derive(Debug)]
pub enum NotShut {
    /// The process has this many threads. A filter holds for the thread that puts it on and for those that it starts, so the others would stay outside.
    Threads(usize),
    System(Step, io::Error),
    /// The kernel took the filter, and a call that is closed was made all the same.
    StillOpen,
}

impl std::fmt::Display for NotShut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotShut::Threads(many) => write!(f, "the filter of system calls has to be put on before there are threads, and there are {many}"),
            NotShut::System(Step::Threads, why) => write!(f, "/proc/self/task, for the number of threads: {why}"),
            NotShut::System(Step::NoNewRights, why) => write!(f, "PR_SET_NO_NEW_PRIVS: {why}"),
            NotShut::System(Step::Answer, why) => write!(f, "the answer to a refused system call (SIGSYS): {why}"),
            NotShut::System(Step::Filter, why) => write!(f, "the filter of system calls: {why}"),
            NotShut::StillOpen => f.write_str("the kernel took the filter of system calls and does not follow it"),
        }
    }
}

impl std::error::Error for NotShut {}

/// Puts the filter of `node` on this process, for good. Call it in the first lines of `main`, while the process has one thread. Afterwards a call that is not on
/// the list answers with an error, and its number is written to the standard error, each number once. The signal for it (SIGSYS) is let through here, also when the
/// program that started this one had it blocked. A thread that blocks it later ends the program with its first refused call.
///
/// # Errors
///
/// [`NotShut`]. The process has to end then.
pub fn shut(node: Node) -> Result<(), NotShut> {
    let at = |step: Step| move |why: io::Error| NotShut::System(step, why);
    let machine = here().map_err(at(Step::Filter))?;
    match threads().map_err(at(Step::Threads))? {
        1 => {}
        many => return Err(NotShut::Threads(many)),
    }
    no_new_rights().map_err(at(Step::NoNewRights))?;
    listen().map_err(at(Step::Answer))?;
    put(&compiled(machine, node), 0).map_err(at(Step::Filter))?;
    try_it()
}

/// Asks for a call that every list of [`Node`] has closed. Starting a program without a name is an error in any case (`EFAULT`), and behind the filter it is another
/// one. This try is not said in the log.
fn try_it() -> Result<(), NotShut> {
    let number = libc::SYS_execve.cast_unsigned();
    let nothing = std::ptr::null::<libc::c_char>();
    first(number);
    // SAFETY: the kernel reads no memory of ours: every pointer is null.
    let done = unsafe { libc::syscall(libc::SYS_execve, nothing, nothing, nothing) };
    let why = io::Error::last_os_error();
    forget(number);
    if done == -1 && why.raw_os_error() == Some(libc::ENOSYS) { Ok(()) } else { Err(NotShut::StillOpen) }
}

/// One bit for each call that was said already. It is a static because the kernel gives a signal handler no value of ours.
static SAID: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

fn bit(call: u64) -> Option<(&'static AtomicU64, u64)> {
    SAID.get(usize::try_from(call / 64).ok()?).map(|word| (word, 1 << (call % 64)))
}

/// Whether this call is refused for the first time. One with a number beyond the list is said each time.
fn first(call: u64) -> bool {
    bit(call).is_none_or(|(word, bit)| word.fetch_or(bit, Relaxed) & bit == 0)
}

fn forget(call: u64) {
    if let Some((word, bit)) = bit(call) {
        word.fetch_and(!bit, Relaxed);
    }
}

fn listen() -> io::Result<()> {
    // SAFETY: both structs are plain numbers, for which zero is a value; the function has the form that `SA_SIGINFO` asks for and lives as long as the program.
    let done = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = refused as extern "C" fn(libc::c_int, *mut libc::siginfo_t, *mut libc::c_void) as libc::sighandler_t;
        // on the stack of the thread: the other one, for a stack that ran full, is too small on some processors for this function and the state of the thread
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
        if libc::sigaction(libc::SIGSYS, &raw const action, std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
        // a program inherits the blocked signals of the one that starts it
        let mut this_one: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut this_one);
        libc::sigaddset(&raw mut this_one, libc::SIGSYS);
        libc::sigprocmask(libc::SIG_UNBLOCK, &raw const this_one, std::ptr::null_mut())
    };
    if done == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// `siginfo_t` as the kernel writes it for SIGSYS.
#[repr(C)]
struct Told {
    _signal: libc::c_int,
    /// The low 16 bits of the answer of the filter.
    error: libc::c_int,
    code: libc::c_int,
    _gap: libc::c_int,
    _at: *const libc::c_void,
    call: libc::c_int,
    _way: libc::c_uint,
}

/// `SYS_SECCOMP`: the signal comes from a filter, and not from a program that sent it.
const FROM_A_FILTER: libc::c_int = 1;

/// Runs in the place of a call that the filter refused, on the thread that asked. It writes the number down and gives the thread its error.
extern "C" fn refused(_: libc::c_int, told: *mut libc::siginfo_t, context: *mut libc::c_void) {
    // SAFETY: the kernel calls this with both pointers valid until it returns (`SA_SIGINFO`), and `Told` is the form that it writes for this signal. Only calls
    // that a signal handler may make stand here: atomic numbers, `write`, and no memory that is taken or given back.
    unsafe {
        let told = &*told.cast::<Told>();
        if told.code != FROM_A_FILTER {
            return;
        }
        let state = &mut *context.cast::<libc::ucontext_t>();
        if first(u64::try_from(told.call).unwrap_or(u64::MAX)) {
            let line = Line::of(told.call, arguments(state), told.error);
            // what this `write` leaves in `errno` belongs to nobody
            let errno = errno();
            let before = *errno;
            // drop: there is no other place to say it, and the call is refused all the same
            let _ = libc::write(2, line.bytes.as_ptr().cast(), line.length);
            *errno = before;
        }
        answer(state, told.error);
    }
}

/// Where the C library keeps the last error of this thread.
unsafe fn errno() -> *mut libc::c_int {
    // SAFETY: the function takes nothing and always answers with the place of this thread.
    unsafe { libc::__errno_location() }
}

/// The first three arguments of the call. In `gregs` RDI, RSI and RDX have the places 8, 9 and 12, and RAX has 13.
#[cfg(target_arch = "x86_64")]
fn arguments(state: &libc::ucontext_t) -> [u64; 3] {
    let all = &state.uc_mcontext.gregs;
    [all[8], all[9], all[12]].map(i64::cast_unsigned)
}

#[cfg(target_arch = "aarch64")]
fn arguments(state: &libc::ucontext_t) -> [u64; 3] {
    let all = &state.uc_mcontext.regs;
    [all[0], all[1], all[2]]
}

/// Gives the thread the answer of its call: the error as a negative number, as the kernel does.
#[cfg(target_arch = "x86_64")]
fn answer(state: &mut libc::ucontext_t, error: libc::c_int) {
    state.uc_mcontext.gregs[13] = -i64::from(error);
}

#[cfg(target_arch = "aarch64")]
fn answer(state: &mut libc::ucontext_t, error: libc::c_int) {
    state.uc_mcontext.regs[0] = (-i64::from(error)).cast_unsigned();
}

/// One line for the log, made without taking memory.
struct Line {
    bytes: [u8; 200],
    length: usize,
}

impl Line {
    fn of(call: libc::c_int, arguments: [u64; 3], error: libc::c_int) -> Line {
        use std::fmt::Write;
        let mut out = Line { bytes: [0; 200], length: 0 };
        let name = u32::try_from(call).ok().zip(Machine::here()).and_then(|(call, machine)| name_of(call, machine)).unwrap_or("without a name here");
        let [first, second, third] = arguments;
        // drop: the line is cut where the room ends
        let _ = writeln!(out, "refused-call: {name} ({call}) with {first:#x}, {second:#x}, {third:#x} is not on the list of this program; answered with error {error}");
        out
    }
}

impl std::fmt::Write for Line {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        let room = self.bytes.get_mut(self.length..).unwrap_or_default();
        let fits = text.len().min(room.len());
        room[..fits].copy_from_slice(&text.as_bytes()[..fits]);
        self.length += fits;
        Ok(())
    }
}

#[cfg(test)]
#[path = "node_linux_test.rs"]
pub(crate) mod tests;
