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

/// Makes the child that `command` starts begin with an empty signal mask and in a process group of its own: the engine then gets
/// TERM and KILL like any process, although the runner blocks them. It gets no file that this process was started with, and on Linux the
/// system ends it when the thread that started it is gone (the thread that owns a process waits for it, so that is the end of the runner).
#[cfg(unix)]
pub fn own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
    #[cfg(target_os = "linux")]
    let parent = i32::try_from(std::process::id()).unwrap_or(0);
    // SAFETY: the closure runs between fork and exec and calls only pthread_sigmask, sigemptyset, prctl, getppid and the calls of
    // `close_the_rest_at_exec`, which are async-signal-safe; it takes no lock and allocates nothing.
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
            Ok(())
        });
    }
}

#[cfg(not(unix))]
pub fn own_group(_command: &mut Command) {}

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
        /// `struct landlock_ruleset_attr` and `struct landlock_path_beneath_attr` of linux/landlock.h.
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
        const READ_FILE: u64 = 1 << 2;
        const READ_DIR: u64 = 1 << 3;
        // SAFETY: the three calls of Landlock read the structures that are passed, whose layout is the one of linux/landlock.h; the sizes are
        // the ones this kernel knows by its version. The descriptor of the rules is owned by `rules`, and `folder` is open until the end.
        unsafe {
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong);
            let version = libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<Ruleset>(), 0usize, 1u32);
            if version < 1 {
                return Ok(0);
            }
            // Every right on files that this version knows: 13 of them at first, then linking, cutting and device calls.
            let rights = match version {
                1 => 13,
                2 => 14,
                3 | 4 => 15,
                _ => 16,
            };
            let wanted = Ruleset { fs: (1u64 << rights) - 1, net: 0b11, scoped: 0b11 };
            let size = match version {
                1..=3 => 8usize,
                4 | 5 => 16,
                _ => 24,
            };
            let fd = libc::syscall(libc::SYS_landlock_create_ruleset, &wanted, size, 0u32);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let rules = OwnedFd::from_raw_fd(i32::try_from(fd).unwrap_or(-1));
            let folder = std::fs::File::open(read)?;
            let rule = Beneath { allowed: READ_FILE | READ_DIR, parent: folder.as_raw_fd() };
            if libc::syscall(libc::SYS_landlock_add_rule, rules.as_raw_fd(), 1u32, &rule, 0u32) != 0 || libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0u32) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(u32::try_from(version).unwrap_or(1))
        }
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
