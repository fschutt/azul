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
    /// The filter of the calls of the system ([`azlin_syscalls`]). Landlock does not look at a connection to a unix socket, and it leaves the most of
    /// the kernel open.
    #[cfg(target_os = "linux")]
    calls: azlin_syscalls::linux::Ready,
}

/// The way on which a process says who may hear of what it is refused.
#[derive(Debug)]
pub struct Ear {
    #[cfg(target_os = "linux")]
    ear: azlin_syscalls::linux::Ear,
    /// Where the process may connect to and listen: the watch does it for it.
    #[cfg(target_os = "linux")]
    ways: azlin_syscalls::ways::Ways,
}

/// Hears of the refused calls of a process as long as it is kept.
#[derive(Debug)]
pub struct Watching {
    #[cfg(target_os = "linux")]
    _watching: azlin_syscalls::linux::Watching,
}

impl Ear {
    /// Makes the connections of the process `child` for it, once it was started, and opens its port. Every refused call of it is said to `heard`.
    ///
    /// # Errors
    ///
    /// The error of the system. The process is refused the calls all the same, and has no connections and no port.
    #[cfg(target_os = "linux")]
    pub fn count(self, child: u32, heard: impl FnMut(azlin_syscalls::Refused) + Send + 'static) -> std::io::Result<Watching> {
        let listener = self.ear.listener()?.ok_or_else(|| std::io::Error::other("the kernel gave no watch over its calls: another one stands above this azrun"))?;
        Ok(Watching { _watching: azlin_syscalls::ways::serve(listener, child, self.ways, heard)? })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn count(self, _child: u32, _heard: impl FnMut(azlin_syscalls::Refused) + Send + 'static) -> std::io::Result<Watching> {
        Ok(Watching {})
    }
}

/// Writes the walls down for the kernel; on another system than Linux there are none. A folder of the system that is not there is passed over; one of the app
/// that is not there is an error.
///
/// # Errors
///
/// The error of the system, with the path it is about.
#[cfg(target_os = "linux")]
pub fn rules(walls: &crate::walls::Walls, who: azlin_syscalls::Who) -> std::io::Result<(Rules, Ear)> {
    use std::io;
    let version = landlock::version();
    let (calls, ear) = azlin_syscalls::linux::ready(who, azlin_syscalls::Signals::of_landlock(version))?;
    let ear = Ear { ear, ways: ways_of(walls) };
    if version == 0 {
        return Ok((Rules { fd: None, calls }, ear));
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
    Ok((Rules { fd: Some(fd), calls }, ear))
}

/// The doors of the app on 127.0.0.1, and its own port there.
#[cfg(target_os = "linux")]
fn ways_of(walls: &crate::walls::Walls) -> azlin_syscalls::ways::Ways {
    use azlin_syscalls::ways::{Internet, Ways};
    let doors: Vec<_> = walls.connect.iter().map(|door| std::net::SocketAddr::from(([127, 0, 0, 1], *door))).collect();
    Ways { internet: if doors.is_empty() { Internet::Closed } else { Internet::Only(doors) }, listen: walls.bind.clone(), local: None, sockets: Vec::new() }
}

#[cfg(not(target_os = "linux"))]
pub fn rules(_walls: &crate::walls::Walls, _who: azlin_syscalls::Who) -> std::io::Result<(Rules, Ear)> {
    Ok((Rules {}, Ear {}))
}

/// Makes the child that `command` starts go into a control group before its program begins, so that nothing of it is ever outside: `procs` is the open
/// `cgroup.procs` of the group.
#[cfg(unix)]
pub fn enter_group(command: &mut Command, procs: std::fs::File) {
    use std::{io::Write, os::unix::process::CommandExt};
    // SAFETY: the closure runs between fork and exec and makes one write(2) on a file that is open already; it takes no lock and no new memory.
    unsafe {
        command.pre_exec(move || (&procs).write_all(b"0"));
    }
}

#[cfg(not(unix))]
pub fn enter_group(_command: &mut Command, _procs: std::fs::File) {}

/// Changes the user, the group and the groups of this thread, for good: the real, the effective and the kept one of each. Only plain calls of the system,
/// so it runs between fork and exec too. The call of the C library would change all threads, and here there is one.
///
/// # Errors
///
/// The error of the system: no right to it, or a user that this namespace does not have.
#[cfg(target_os = "linux")]
pub fn become_user(user: u32, group: u32, groups: &[u32]) -> std::io::Result<()> {
    // SAFETY: plain numbers, and the kernel reads `groups.len()` of them.
    let done = unsafe {
        libc::syscall(libc::SYS_setgroups, groups.len(), groups.as_ptr()) == 0 && libc::syscall(libc::SYS_setresgid, group, group, group) == 0 && libc::syscall(libc::SYS_setresuid, user, user, user) == 0
    };
    if done { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// Leaves this thread the rights with these numbers of `linux/capability.h`, and no others; it cannot get one back. A program that it starts gets none.
/// Runs between fork and exec too.
///
/// # Errors
///
/// The error of the system: one of them is not there.
#[cfg(target_os = "linux")]
pub fn rights(kept: &[u32]) -> std::io::Result<()> {
    /// `struct __user_cap_header_struct` with the version 3, for this thread.
    #[repr(C)]
    struct Head {
        version: u32,
        thread: i32,
    }
    /// `struct __user_cap_data_struct`: 32 rights, the first of the two has the numbers from 0 to 31.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rights {
        effective: u32,
        permitted: u32,
        handed_on: u32,
    }
    let mut all = [Rights { effective: 0, permitted: 0, handed_on: 0 }; 2];
    for right in kept {
        let (half, bit) = ((right / 32) as usize, 1u32 << (right % 32));
        let Some(half) = all.get_mut(half) else { return Err(std::io::Error::from_raw_os_error(libc::EINVAL)) };
        half.effective |= bit;
        half.permitted |= bit;
    }
    let mut head = Head { version: 0x2008_0522, thread: 0 };
    // SAFETY: the two structures have the layout of the kernel, and both live until the call returns.
    if unsafe { libc::syscall(libc::SYS_capset, &raw mut head, all.as_ptr()) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// From here on this thread opens and makes files as this user, and gives the user and the group from before. Everything else about it stays.
///
/// # Errors
///
/// `PermissionDenied` without the right to it: the thread is as it was then.
#[cfg(target_os = "linux")]
pub fn work_as(user: u32, group: u32) -> std::io::Result<(u32, u32)> {
    // The kernel answers with the number from before and says no error, so the number is asked for afterwards: -1 is no user and changes nothing.
    // SAFETY: plain numbers.
    let set = |call: libc::c_long, number: u32| unsafe { (libc::syscall(call, number) as u32, libc::syscall(call, u32::MAX) as u32) };
    let (old_group, group_now) = set(libc::SYS_setfsgid, group);
    let (old_user, user_now) = set(libc::SYS_setfsuid, user);
    if (user_now, group_now) == (user, group) {
        return Ok((old_user, old_group));
    }
    set(libc::SYS_setfsuid, old_user);
    set(libc::SYS_setfsgid, old_group);
    Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("azrun has no right to work as the user {user}")))
}

/// # Errors
///
/// Always: the users of the sites are there on Linux only.
#[cfg(not(target_os = "linux"))]
pub fn work_as(_user: u32, _group: u32) -> std::io::Result<(u32, u32)> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Makes the child that `command` starts begin with an empty signal mask and in a process group of its own: the engine then gets
/// TERM and KILL like any process, although the runner blocks them. It gets no file that this process was started with, and on Linux the
/// system ends it when the thread that started it is gone (the thread that owns a process waits for it, so that is the end of the runner).
/// With `rules` it begins behind them.
#[cfg(unix)]
pub fn own_group(command: &mut Command, rules: Option<Rules>) {
    own_group_as(command, rules, crate::users::SiteUser::Runner, None);
}

/// As [`own_group`], for a process of a site: it begins as `user`, without any right of the runner. The group of the runner stays, because the files of the
/// versions are for that group. `folder` is where it begins: only the site itself may go into a folder of its own.
#[cfg(unix)]
pub fn own_group_as(command: &mut Command, rules: Option<Rules>, user: crate::users::SiteUser, folder: Option<std::ffi::CString>) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
    // drop: they are plain values, and only Linux has walls and users for a process
    #[cfg(not(target_os = "linux"))]
    let _ = (rules, user);
    #[cfg(target_os = "linux")]
    let parent = i32::try_from(std::process::id()).unwrap_or(0);
    #[cfg(target_os = "linux")]
    let own_group = rustix::process::getgid().as_raw();
    // SAFETY: the closure runs between fork and exec and calls only pthread_sigmask, sigemptyset, prctl, getppid, chdir and the calls of
    // `close_the_rest_at_exec`, which are async-signal-safe, as are the calls of `become_user`, `rights`, `landlock::enter` and `Ready::enter`; it takes no
    // lock and no new memory.
    unsafe {
        command.pre_exec(move || {
            #[cfg(target_os = "linux")]
            {
                // Before the signal below: the kernel forgets that one when the user changes.
                if let crate::users::SiteUser::Own { user, group } = user {
                    become_user(user, group, &[own_group])?;
                    rights(&[])?;
                }
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong);
                // The parent may have gone before the line above: then nobody would send the signal.
                if libc::getppid() != parent {
                    return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
                }
            }
            if let Some(folder) = &folder {
                if libc::chdir(folder.as_ptr()) != 0 {
                    return Err(std::io::Error::last_os_error());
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
                rules.calls.enter()?;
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
    /// no program of it, reads files below `read` only, and has no TCP; and the calls of the system that only the host needed are closed. Unix sockets
    /// are not touched by it. Has to be called while the process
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
        azlin_syscalls::linux::install_last(azlin_syscalls::Signals::of_landlock(version))?;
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
