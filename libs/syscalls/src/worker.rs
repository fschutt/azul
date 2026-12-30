//! The filter that the file worker of azci closes on itself. The worker copies and unpacks the files of strangers: it opens, reads, writes and renames, and
//! needs nothing else.
//!
//! Two lists stand over it, and the kernel takes the harder answer of the two. The one of an engine without any socket ([`Who::CiEngine`]) says what is
//! open at all. The short one here closes what an engine needs and the worker does not: another program, another process or thread, a signal, a socket.
//!
//! The mode of a file is changed through the open file only. Landlock does not look at `chmod`, so with a path it would reach every file of the person:
//! a worker that was taken over could open `~/.ssh` for all users of the machine.

use std::io;

use crate::{
    answer, begun,
    linux::{here, install, put_on_all},
    number_of, when, Internet, Local, Machine, Signals, Sockets, Step, ToItself, Who, NOT_THERE, OPEN,
};

/// What is closed besides the calls that no engine has.
static CLOSED: [&str; 17] = [
    "execve", "execveat", "fork", "vfork", "clone", "clone3", "kill", "tkill", "memfd_create", "socket", "socketpair", "connect", "bind", "listen", "chmod", "fchmodat", "prlimit64",
];

/// The short list as a filter.
#[must_use]
pub fn closed(machine: Machine) -> Vec<Step> {
    let mut out = begun(machine);
    // ARM64 has no `fork`, for example
    for number in CLOSED.iter().filter_map(|name| number_of(name, machine)) {
        out.extend(when(number, &[answer(NOT_THERE)]));
    }
    out.push(answer(OPEN));
    out
}

/// Closes the filter on this thread, for good, and tries it once. Call it in the first lines of the program, while it has one thread, after
/// `PR_SET_NO_NEW_PRIVS` and after the rules of Landlock: the calls for both are closed afterwards.
///
/// # Errors
///
/// The error of the system, `Unsupported` for a processor without a list, and an error when the kernel took the filter and a closed call is open all the
/// same. The program must not go on then.
pub fn shut(signals: Signals) -> io::Result<()> {
    let machine = here()?;
    if signals == Signals::ByFilter {
        let alone = ToItself::new(machine).ok_or(io::ErrorKind::Unsupported)?;
        put_on_all(&alone.of(std::process::id()), 0)?;
    }
    put_on_all(&closed(machine), 0)?;
    // the last one: it closes the call that puts a filter on
    install(Who::CiEngine(Sockets { local: Local::Closed, internet: Internet::Closed }))?;
    try_it()
}

/// Asks for a new program without a name. That is an error in any case (`EFAULT`), and behind the filter it is another one.
fn try_it() -> io::Result<()> {
    let nothing = std::ptr::null::<libc::c_char>();
    // SAFETY: the kernel reads no memory of ours: every pointer is null.
    let done = unsafe { libc::syscall(libc::SYS_execve, nothing, nothing, nothing) };
    let why = io::Error::last_os_error();
    if done == -1 && why.raw_os_error() == Some(libc::ENOSYS) {
        Ok(())
    } else {
        Err(io::Error::other("the kernel took the filter of system calls and does not follow it"))
    }
}

#[cfg(test)]
#[path = "worker_test.rs"]
mod tests;
