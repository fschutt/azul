//! The signals. This is the only file of the crate with unsafe code, and each block says why it is sound.
//!
//! A process that starts an engine puts it in a process group of its own, so that one signal ends the engine and everything the
//! engine started. The runner itself waits for TERM and INT on a thread of its own (the signals are blocked on every other
//! thread), so that no handler and no global flag is needed.

#![allow(unsafe_code)]

use std::process::Command;

/// Sends TERM (`kill = false`) or KILL (`kill = true`) to the process group `pid` leads. A pid below 2 is no group of ours (0 and 1
/// would reach every process of this one's group, or init), so it is ignored.
#[cfg(unix)]
pub fn signal_group(pid: u32, kill: bool) {
    let Ok(pid) = i32::try_from(pid) else { return };
    if pid < 2 {
        return;
    }
    let signal = if kill { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: kill(2) with a negative pid signals the process group with that number; a group that is gone is an error code we
    // ignore, and no memory is touched.
    let _ = unsafe { libc::kill(-pid, signal) };
}

#[cfg(not(unix))]
pub fn signal_group(_pid: u32, _kill: bool) {}

/// Whether a process with this pid exists (signal 0).
#[cfg(unix)]
#[must_use]
pub fn alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    if pid < 2 {
        return false;
    }
    // SAFETY: kill(2) with signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[cfg(not(unix))]
#[must_use]
pub fn alive(_pid: u32) -> bool {
    false
}

/// Blocks TERM, INT and HUP for the calling thread and every thread it starts afterwards. Called first thing in `main`, before any
/// thread exists.
#[cfg(unix)]
pub fn block_shutdown_signals() {
    // SAFETY: the set is initialised by sigemptyset before it is used; pthread_sigmask only changes the mask of this thread.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGHUP);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

#[cfg(not(unix))]
pub fn block_shutdown_signals() {}

/// Leaves HUP alone when whoever started the program had it ignored (`nohup`): a signal that is blocked is kept although it is ignored, and
/// would end the program. Called after [`block_shutdown_signals`] and before any thread is started.
#[cfg(unix)]
pub fn leave_ignored_hangup() {
    // SAFETY: sigaction without a new action only writes the present one into `now`; the set is initialised by sigemptyset before it is
    // used, and pthread_sigmask only changes the mask of this thread.
    unsafe {
        let mut now: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGHUP, std::ptr::null(), &mut now) == 0 && now.sa_sigaction == libc::SIG_IGN {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGHUP);
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
        }
    }
}

#[cfg(not(unix))]
pub fn leave_ignored_hangup() {}

/// Waits until TERM, INT or HUP arrives, and returns its number. The signals must be blocked ([`block_shutdown_signals`]) on every
/// thread, or a thread that has them unblocked takes them.
#[cfg(unix)]
#[must_use]
pub fn wait_shutdown_signal() -> i32 {
    // SAFETY: the set is initialised by sigemptyset; sigwait writes one int into `got`.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGHUP);
        let mut got: libc::c_int = 0;
        libc::sigwait(&set, &mut got);
        got
    }
}

#[cfg(not(unix))]
#[must_use]
pub fn wait_shutdown_signal() -> i32 {
    std::thread::park();
    0
}

/// Whether the process group that `pid` leads, or led, has a process.
#[cfg(unix)]
#[must_use]
pub fn group_alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    if pid < 2 {
        return false;
    }
    // SAFETY: kill(2) with signal 0 only checks that the group exists.
    unsafe { libc::kill(-pid, 0) == 0 }
}

#[cfg(not(unix))]
#[must_use]
pub fn group_alive(_pid: u32) -> bool {
    false
}

/// Leaves a file open for the programs that are started: what a shell does with `exec 9> FILE`.
#[cfg(all(test, unix))]
pub fn keep_open(fd: i32) {
    // SAFETY: fcntl(2) with F_SETFD changes one flag of a descriptor that the caller has open.
    unsafe {
        libc::fcntl(fd, libc::F_SETFD, 0);
    }
}

/// Marks every descriptor from 3 up as closed for the next program. Runs between fork and exec, so it calls the system and nothing else.
#[cfg(unix)]
fn close_the_rest_at_exec() {
    // SAFETY: close_range(2) with CLOSE_RANGE_CLOEXEC and fcntl(2) with F_SETFD only set a flag of descriptors; a number that is not open
    // is an error that is ignored. Both, and getrlimit(2), are plain calls of the system.
    unsafe {
        #[cfg(target_os = "linux")]
        if libc::syscall(libc::SYS_close_range, 3 as libc::c_uint, libc::c_uint::MAX, libc::CLOSE_RANGE_CLOEXEC) == 0 {
            return;
        }
        let mut limit: libc::rlimit = std::mem::zeroed();
        let most = if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 { limit.rlim_cur.min(65_536) } else { 65_536 };
        for fd in 3..i32::try_from(most).unwrap_or(65_536) {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
    }
}

/// Landlock: rules that a process gives itself and never gets rid of, nor the ones that it starts. What no rule allows is refused.
#[cfg(target_os = "linux")]
mod landlock {
    use std::{
        io,
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
            unix::ffi::OsStrExt,
        },
        path::Path,
    };

    /// `struct landlock_ruleset_attr`, `struct landlock_path_beneath_attr` and `struct landlock_net_port_attr` of linux/landlock.h.
    #[repr(C)]
    struct Ruleset {
        fs: u64,
        net: u64,
        scoped: u64,
    }
    #[repr(C, packed)]
    struct Beneath {
        allowed: u64,
        parent: i32,
    }
    #[repr(C)]
    struct Port {
        allowed: u64,
        port: u64,
    }

    const EXECUTE: u64 = 1;
    const READ_FILE: u64 = 1 << 2;
    /// Files are read and folders listed.
    pub const READ: u64 = READ_FILE | 1 << 3;
    /// A program is started.
    pub const RUN: u64 = EXECUTE | READ_FILE;
    /// Files, folders, links, sockets and pipes are made, changed, moved and taken away: all but devices (6 and 11) and starting a program.
    pub const WRITE: u64 = READ | 1 << 1 | 1 << 4 | 1 << 5 | 1 << 7 | 1 << 8 | 1 << 9 | 1 << 10 | 1 << 12 | 1 << 13 | 1 << 14 | 1 << 15;
    /// The rights that a rule for one file can hold: start, write, read, cut, and the calls of a device.
    const OF_A_FILE: u64 = EXECUTE | 1 << 1 | READ_FILE | 1 << 14 | 1 << 15;
    pub const BIND: u64 = 1;
    pub const CONNECT: u64 = 2;

    /// The version of this kernel, 0 without Landlock.
    pub fn version() -> u32 {
        // SAFETY: without a structure and with the flag 1 the call only gives the number back.
        let version = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<Ruleset>(), 0usize, 1u32) };
        u32::try_from(version).unwrap_or(0)
    }

    /// Every right on files that a version knows: 13 of them at first, then linking, cutting and device calls.
    const fn rights(version: u32) -> u64 {
        (1u64 << match version {
            0 | 1 => 13,
            2 => 14,
            3 | 4 => 15,
            _ => 16,
        }) - 1
    }

    /// Rules that allow nothing yet: no file, from version 4 no TCP, from version 6 no signal to a process outside.
    pub fn begin(version: u32) -> io::Result<OwnedFd> {
        let wanted = Ruleset { fs: rights(version), net: BIND | CONNECT, scoped: 0b11 };
        let size = match version {
            0..=3 => 8usize,
            4 | 5 => 16,
            _ => 24,
        };
        // SAFETY: the call reads `size` bytes of `wanted`, whose layout is the one of linux/landlock.h; the descriptor it gives is nobody else's.
        unsafe {
            let fd = libc::syscall(libc::SYS_landlock_create_ruleset, &wanted, size, 0u32);
            if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(OwnedFd::from_raw_fd(i32::try_from(fd).unwrap_or(-1))) }
        }
    }

    /// Allows `wanted` for `path` and what is below it.
    pub fn allow(rules: &OwnedFd, version: u32, path: &Path, wanted: u64) -> io::Result<()> {
        let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: the name lives until the call returns, and the descriptor it gives is nobody else's. In a program for musl the library would drop
        // `O_PATH` from `custom_flags`, and the place would have to be one that this user may read.
        let place = unsafe {
            let raw = libc::open(name.as_ptr(), libc::O_PATH | libc::O_CLOEXEC);
            if raw < 0 { return Err(io::Error::last_os_error()) } else { std::fs::File::from_raw_fd(raw) }
        };
        let of_it = if place.metadata()?.is_dir() { u64::MAX } else { OF_A_FILE };
        let rule = Beneath { allowed: wanted & of_it & rights(version), parent: place.as_raw_fd() };
        // SAFETY: the call reads one rule for files (kind 1); `place` is open until it returns.
        if unsafe { libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), 1u32, &rule, 0u32) } != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Allows `wanted` for a TCP port. For a version from 4 on.
    pub fn allow_port(rules: &OwnedFd, port: u16, wanted: u64) -> io::Result<()> {
        let rule = Port { allowed: wanted, port: u64::from(port) };
        // SAFETY: the call reads one rule for a port (kind 2).
        if unsafe { libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), 2u32, &rule, 0u32) } != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Puts the rules on this thread, for good, after [`super::no_new_rights`]. Calls the system and nothing else: it runs between fork and exec too.
    pub fn enter(rules: RawFd) -> io::Result<()> {
        // SAFETY: a plain call of the system on this thread; a descriptor that holds no rules is an error.
        if unsafe { libc::syscall(libc::SYS_landlock_restrict_self, rules, 0u32) } != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }
}

/// From here on no program that this process starts gets more rights than it has. The kernel asks for it before it takes walls from a process.
#[cfg(target_os = "linux")]
fn no_new_rights() -> std::io::Result<()> {
    // SAFETY: a plain call of the system that sets one flag of this thread.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) } != 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

/// A filter of the calls of the system (seccomp). Landlock does not look at a connection to a unix socket, and the socket of the runner, with the
/// files of every site behind it, belongs to the user that the apps run as. An engine needs no such socket, so it gets none: `socket(AF_UNIX)`
/// says that there is no such kind. A pair of joined sockets has no path and is given. `io_uring` makes sockets without that call and is refused,
/// and so is every call in the numbers of another processor.
#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod calls {
    use std::io;

    const fn step(code: u16, yes: u8, no: u8, k: u32) -> libc::sock_filter {
        libc::sock_filter { code, jt: yes, jf: no, k }
    }
    /// Reads a word of the call: its number at 0, the processor at 4, the first argument at 16.
    const LOAD: u16 = 0x20;
    const IS: u16 = 0x15;
    const FROM: u16 = 0x35;
    const ANSWER: u16 = 0x06;
    const ALLOW: u32 = 0x7fff_0000;
    const ERROR: u32 = 0x0005_0000;
    #[cfg(target_arch = "x86_64")]
    const PROCESSOR: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const PROCESSOR: u32 = 0xc000_00b7;
    /// The numbers of these two calls are the same on both processors but for `socket`.
    const IO_URING_SETUP: u32 = 425;

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    static FILTER: [libc::sock_filter; 12] = [
        step(LOAD, 0, 0, 4),
        step(IS, 0, 9, PROCESSOR),
        step(LOAD, 0, 0, 0),
        // the second set of numbers of x86-64
        step(FROM, 7, 0, 0x4000_0000),
        step(IS, 0, 2, libc::SYS_socket as u32),
        step(LOAD, 0, 0, 16),
        step(IS, 2, 1, libc::AF_UNIX as u32),
        step(IS, 2, 0, IO_URING_SETUP),
        step(ANSWER, 0, 0, ALLOW),
        step(ANSWER, 0, 0, ERROR | libc::EAFNOSUPPORT as u32),
        step(ANSWER, 0, 0, ERROR | libc::ENOSYS as u32),
        step(ANSWER, 0, 0, ERROR | libc::EPERM as u32),
    ];

    const SET_FILTER: libc::c_ulong = 1;
    /// Linux before 5.16 otherwise switches off a guess of the processor (Speculative Store Bypass) for every process with a filter, and PHP
    /// gets slower. The filter is no wall against such guesses, and without it they were allowed too.
    const KEEP_SPEED: libc::c_ulong = 4;

    /// Puts the filter on this thread, for good, after [`super::no_new_rights`]. Runs between fork and exec: it calls the system and nothing else.
    pub fn enter() -> io::Result<()> {
        let program = libc::sock_fprog { len: 12, filter: FILTER.as_ptr().cast_mut() };
        // SAFETY: the call copies the twelve steps of `FILTER` and changes nothing.
        if unsafe { libc::syscall(libc::SYS_seccomp, SET_FILTER, KEEP_SPEED, std::ptr::from_ref(&program)) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// The version of Landlock of this kernel: 0 without it (and on every other system), the ports of the machine from 4 on.
#[must_use]
pub fn landlock_version() -> u32 {
    #[cfg(target_os = "linux")]
    return landlock::version();
    #[cfg(not(target_os = "linux"))]
    0
}

/// The walls of a process that is about to be started, ready for [`own_group`].
#[derive(Debug)]
pub struct Rules {
    /// None on a kernel without Landlock: the filter of the calls stands there too.
    #[cfg(target_os = "linux")]
    fd: Option<std::os::fd::OwnedFd>,
}

/// Writes the walls down for the kernel; `None` on another system than Linux. A folder of the system that is not there is passed over; one of the app
/// that is not there is an error.
///
/// # Errors
///
/// The error of the system, with the path it is about.
#[cfg(target_os = "linux")]
pub fn rules(walls: &crate::walls::Walls) -> std::io::Result<Option<Rules>> {
    use std::io;
    let version = landlock::version();
    if version == 0 {
        return Ok(Some(Rules { fd: None }));
    }
    let fd = landlock::begin(version)?;
    let named = |path: &std::path::Path, error: io::Error| io::Error::new(error.kind(), format!("the walls of the app: {}: {error}", path.display()));
    for (list, rights) in [(&walls.run, landlock::RUN), (&walls.read, landlock::READ), (&walls.write, landlock::WRITE)] {
        for path in list {
            landlock::allow(&fd, version, path, rights).map_err(|error| named(path, error))?;
        }
    }
    for (list, rights) in [(crate::walls::SYSTEM_RUN, landlock::RUN), (crate::walls::SYSTEM_READ, landlock::READ), (crate::walls::SYSTEM_WRITE, landlock::WRITE)] {
        for path in list.iter().map(std::path::Path::new) {
            match landlock::allow(&fd, version, path, rights) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(named(path, error)),
                _ => {}
            }
        }
    }
    if version >= 4 {
        for port in &walls.bind {
            landlock::allow_port(&fd, *port, landlock::BIND)?;
        }
        for port in &walls.connect {
            landlock::allow_port(&fd, *port, landlock::CONNECT)?;
        }
    }
    Ok(Some(Rules { fd: Some(fd) }))
}

#[cfg(not(target_os = "linux"))]
pub fn rules(_walls: &crate::walls::Walls) -> std::io::Result<Option<Rules>> {
    Ok(None)
}

/// Makes the child that `command` starts go into a control group before its program begins, so that nothing of it is ever outside: `procs` is the open
/// `cgroup.procs` of the group.
#[cfg(unix)]
pub fn enter_group(command: &mut Command, procs: std::fs::File) {
    use std::{io::Write, os::unix::process::CommandExt};
    // SAFETY: the closure runs between fork and exec and makes one write(2) on a file that is open already; it takes no lock and allocates nothing.
    unsafe {
        command.pre_exec(move || (&procs).write_all(b"0"));
    }
}

#[cfg(not(unix))]
pub fn enter_group(_command: &mut Command, _procs: std::fs::File) {}

/// Makes the child that `command` starts begin with an empty signal mask and in a process group of its own: the engine then gets
/// TERM and KILL like any process, although the runner blocks them. It gets no file that this process was started with, and on Linux the
/// system ends it when the thread that started it is gone (the thread that owns a process waits for it, so that is the end of the runner).
/// With `rules` it begins behind them.
#[cfg(unix)]
pub fn own_group(command: &mut Command, rules: Option<Rules>) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
    #[cfg(not(target_os = "linux"))]
    drop(rules);
    #[cfg(target_os = "linux")]
    let parent = i32::try_from(std::process::id()).unwrap_or(0);
    // SAFETY: the closure runs between fork and exec and calls only pthread_sigmask, sigemptyset, prctl, getppid and the calls of
    // `close_the_rest_at_exec`, which are async-signal-safe, as are the calls of `landlock::enter` and `calls::enter`; it takes no lock and allocates nothing.
    unsafe {
        command.pre_exec(move || {
            #[cfg(target_os = "linux")]
            {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong);
                // The parent may have gone before the line above: then nobody would send the signal.
                if libc::getppid() != parent {
                    return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                }
            }
            close_the_rest_at_exec();
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            #[cfg(target_os = "linux")]
            if let Some(rules) = &rules {
                no_new_rights()?;
                if let Some(fd) = &rules.fd {
                    landlock::enter(std::os::fd::AsRawFd::as_raw_fd(fd))?;
                }
                #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
                calls::enter()?;
            }
            Ok(())
        });
    }
}

#[cfg(not(unix))]
pub fn own_group(_command: &mut Command, _rules: Option<Rules>) {}

/// What the host of the sandboxes needs of the system ([`crate::functions::inside`]): it splits off a process for each sandbox.
#[cfg(target_os = "linux")]
pub mod split {
    use std::{
        io,
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
            unix::net::UnixStream,
        },
    };

    /// Which of the two processes this is.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Side {
        Child,
        Parent(u32),
    }

    /// The threads of this process.
    #[must_use]
    pub fn threads() -> usize {
        std::fs::read_dir("/proc/self/task").map_or(usize::MAX, Iterator::count)
    }

    /// Splits this process in two. Refused when it has more than one thread: the child would have the locks of the others and nobody to
    /// open them.
    ///
    /// # Errors
    ///
    /// The error of the system, or `Other` for a process with threads.
    pub fn fork() -> io::Result<Side> {
        let count = threads();
        if count != 1 {
            return Err(io::Error::other(format!("{count} threads run, and a process is split while it has one")));
        }
        // SAFETY: this process has one thread, the caller, so the child is a whole copy of it: every lock is free or held by the caller
        // itself, and the allocator is in order.
        match unsafe { libc::fork() } {
            0 => Ok(Side::Child),
            pid if pid > 0 => Ok(Side::Parent(u32::try_from(pid).unwrap_or(0))),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// Waits for no longer than a moment for a child that has ended: its number and its status.
    #[must_use]
    pub fn reap() -> Option<(u32, std::process::ExitStatus)> {
        let mut status: libc::c_int = 0;
        // SAFETY: waitpid(2) writes one int into `status`.
        let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
        let pid = u32::try_from(pid).ok().filter(|pid| *pid > 0)?;
        Some((pid, std::os::unix::process::ExitStatusExt::from_raw(status)))
    }

    /// A descriptor that can be read when a child has ended.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn child_signals() -> io::Result<OwnedFd> {
        // SAFETY: the set is initialised by sigemptyset before it is used; signalfd(2) gives a new descriptor that nobody else owns.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGCHLD);
            if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
            let fd = libc::signalfd(-1, &set, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC);
            if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(OwnedFd::from_raw_fd(fd)) }
        }
    }

    /// Takes the signals that [`child_signals`] has collected.
    pub fn drain(signals: &OwnedFd) {
        let mut buffer = [0u8; 1024];
        // SAFETY: read(2) writes at most the length of the buffer into it; the descriptor does not block.
        while unsafe { libc::read(signals.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) } > 0 {}
    }

    /// Waits until one of the two can be read; says which.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn wait_for(one: RawFd, two: RawFd) -> io::Result<(bool, bool)> {
        let mut list = [libc::pollfd { fd: one, events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: two, events: libc::POLLIN, revents: 0 }];
        // SAFETY: poll(2) reads and writes the two entries of `list`.
        if unsafe { libc::poll(list.as_mut_ptr(), 2, -1) } < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::Interrupted { Ok((false, false)) } else { Err(error) };
        }
        Ok((list[0].revents != 0, list[1].revents != 0))
    }

    /// For a new child: no signal is blocked, it leads a group of its own, and it ends with its parent.
    ///
    /// # Errors
    ///
    /// The error of the system; `parent` has gone already.
    pub fn stand_alone(parent: u32) -> io::Result<()> {
        // SAFETY: plain calls of the system on this process; the set is initialised by sigemptyset.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            libc::setpgid(0, 0);
            // A function that computes takes the processor from no page: the apps come first.
            libc::setpriority(libc::PRIO_PROCESS as _, 0, 10);
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong);
            if u32::try_from(libc::getppid()).ok() != Some(parent) {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
        }
        Ok(())
    }

    /// Makes `io` the standard input and output of this process and `err` its error output.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn stdio(io: &UnixStream, err: &UnixStream) -> io::Result<()> {
        for (from, to) in [(io, 0), (io, 1), (err, 2)] {
            // SAFETY: dup2(2) makes `to` another name of the open descriptor `from`; the ones before belonged to the parent's work only.
            if unsafe { libc::dup2(from.as_raw_fd(), to) } < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    /// The most bytes of memory that this process may have to write to, all in all. More is refused by the system: the program sees that no
    /// memory is left.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn limit_memory(bytes: u64) -> io::Result<()> {
        set_limit(libc::RLIMIT_DATA, bytes, false)
    }

    /// No file of the machine grows by this process, it leaves no core, and it has at most `files` open.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn limit_files(files: u64) -> io::Result<()> {
        set_limit(libc::RLIMIT_FSIZE, 0, true)?;
        set_limit(libc::RLIMIT_CORE, 0, true)?;
        set_limit(libc::RLIMIT_NOFILE, files, true)
    }

    /// The kind of the constants `RLIMIT_*`, which the two C libraries write differently.
    #[cfg(target_env = "musl")]
    type Resource = libc::c_int;
    #[cfg(not(target_env = "musl"))]
    type Resource = libc::__rlimit_resource_t;

    fn set_limit(what: Resource, value: u64, for_good: bool) -> io::Result<()> {
        // SAFETY: getrlimit(2) writes and setrlimit(2) reads one rlimit.
        unsafe {
            let mut limit: libc::rlimit = std::mem::zeroed();
            if libc::getrlimit(what, &mut limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            limit.rlim_cur = value.min(limit.rlim_max);
            if for_good {
                limit.rlim_max = limit.rlim_cur;
            }
            if libc::setrlimit(what, &limit) != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
        }
    }

    /// The walls that the kernel itself keeps (Landlock): from here on this process, whatever runs in it, changes no file of the machine, runs
    /// no program of it, reads files below `read` only, and has no TCP. Unix sockets are not touched by it. Has to be called while the process
    /// has one thread; the ones it starts have the same walls. Returns the version of Landlock, 0 for a kernel without it.
    ///
    /// # Errors
    ///
    /// The error of the system, for a kernel that has Landlock and refuses.
    pub fn confine(read: &std::path::Path) -> io::Result<u32> {
        super::no_new_rights()?;
        let version = super::landlock::version();
        if version > 0 {
            let rules = super::landlock::begin(version)?;
            super::landlock::allow(&rules, version, read, super::landlock::READ)?;
            super::landlock::enter(rules.as_raw_fd())?;
        }
        Ok(version)
    }

    /// Ends this process without the work that a program does at its end: in a child that work is the parent's.
    pub fn leave(code: i32) -> ! {
        // SAFETY: _exit(2) does not return and touches no memory.
        unsafe { libc::_exit(code) }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "sys_test.rs"]
mod tests;
