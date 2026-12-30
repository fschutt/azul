//! Thin, checked wrappers over the system calls init needs (mount, reboot, ioctl, sysctl). They
//! report errors instead of panicking, because a panic in PID 1 brings the node down.

use std::ffi::CString;
use std::io;
use std::os::fd::BorrowedFd;

use rustix::event::{PollFd, PollFlags};
use rustix::io::Errno;
use rustix::mount::{MountFlags, UnmountFlags};
use rustix::process::{Gid, Pid, Signal, Uid, WaitOptions, WaitStatus};
use rustix::system::RebootCommand;
use rustix::termios::{InputModes, LocalModes, OptionalActions};
use rustix::time::{ClockId, DynamicClockId, Timespec};

pub use crate::util::sys_raw::{execv, watchdog_set_timeout};

fn cstr(s: &str) -> io::Result<CString> {
    CString::new(s).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "nul in string"))
}

pub fn mount(
    src: &str,
    target: &str,
    fstype: &str,
    flags: MountFlags,
    data: &str,
) -> io::Result<()> {
    // The options go in as a C string even when empty, so the kernel gets "" and not a null
    // pointer, the same as for the other three strings.
    let d = cstr(data)?;
    rustix::mount::mount(src, target, fstype, flags, Some(d.as_c_str()))?;
    Ok(())
}

/// Mounts `target` again with `flags` (`MS_REMOUNT`), for example read-only or read-write.
pub fn remount(target: &str, flags: MountFlags, data: &str) -> io::Result<()> {
    rustix::mount::mount_remount(target, flags, data)?;
    Ok(())
}

/// Shows the folder `src` a second time at `target`, to be read only. No program, no device and no
/// file that gives rights counts there. The kernel takes the flags of a bind mount only in a second
/// call; when that one fails, the mount is taken away again.
pub fn bind_read_only(src: &str, target: &str) -> io::Result<()> {
    rustix::mount::mount_bind(src, target)?;
    let flags = MountFlags::BIND
        | MountFlags::RDONLY
        | MountFlags::NOSUID
        | MountFlags::NODEV
        | MountFlags::NOEXEC;
    remount(target, flags, "").inspect_err(|_| {
        // the error of the second call is the one that is told
        let _ = umount(target);
    })
}

/// Unmounts lazily (`MNT_DETACH`): the mount disappears at once, and the kernel lets go of the file
/// system when its last user is gone. A file still open somewhere cannot make the call fail.
pub fn umount(target: &str) -> io::Result<()> {
    rustix::mount::unmount(target, UnmountFlags::DETACH)?;
    Ok(())
}

/// Flushes every file system. Only the shutdown calls this (through [`sync_all`] and
/// [`run_unpooled`]): a flush of one mount is [`syncfs`]. It is not public: one disk that cannot
/// flush holds this call for good, and every other caller of it held PID 1's main loop (REVIEW28
/// B7-16).
fn sync() {
    rustix::fs::sync();
}

/// Flushes the file system `path` is on, and only it (REVIEW28 B7-16: the global [`sync`] waits
/// for every mounted disk, and one that cannot flush held PID 1's main loop for good). The caller
/// bounds it: [`syncfs_bounded`], or the ESP's hold (`upgrade::EspRw`), which bounds its own flush.
pub fn syncfs(path: &str) -> io::Result<()> {
    let dir = std::fs::File::open(path)?;
    rustix::fs::syncfs(&dir)?;
    Ok(())
}

/// [`syncfs`] on a thread of its own, waited for at most `limit` ([`run_bounded`], keyed by the
/// mount): a flush that hangs is an error that says so, and the next flush of the same mount is
/// refused at once while it does (X-DELTA-NODE-INIT-9: the side ESPs' flush of a node.toml change
/// was unbounded on the disk worker).
pub fn syncfs_bounded(path: &str, limit: std::time::Duration) -> io::Result<()> {
    let target = path.to_string();
    match run_bounded(&format!("flush:{path}"), "flush", limit, move || {
        syncfs(&target)
    }) {
        Bounded::Done(done) => done,
        other => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            other
                .unanswered(&format!("the flush of {path}"), limit)
                .unwrap_or_else(|| format!("the flush of {path} did not answer")),
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    /// Power the machine off.
    Off,
    /// Restart through the firmware.
    Reboot,
    /// Start the kernel loaded with `kexec_file_load`, without going through the firmware.
    Kexec,
}

/// Never returns on success. The caller syncs first, with a time limit (`run_bounded`), because a
/// `sync` here could wait for a dead disk forever.
pub fn reboot(what: Power) -> io::Result<()> {
    let cmd = match what {
        Power::Off => RebootCommand::PowerOff,
        Power::Reboot => RebootCommand::Restart,
        Power::Kexec => RebootCommand::Kexec,
    };
    rustix::system::reboot(cmd)?;
    Ok(())
}

/// `echo value > /proc/sys/<key with dots as slashes>`.
pub fn sysctl(key: &str, value: &str) -> io::Result<()> {
    sysctl_at(std::path::Path::new("/proc/sys"), key, value)
}

/// [`sysctl`] under `root` (the tests use a temporary directory). The value goes in as one line,
/// newline included: most keys accept it either way, but some (kernel.printk_devkmsg) count the
/// newline and refuse a value without it.
fn sysctl_at(root: &std::path::Path, key: &str, value: &str) -> io::Result<()> {
    write_sysctl(&root.join(key.replace('.', "/")), value)
}

/// The value as one line into the sysctl file `path`.
fn write_sysctl(path: &std::path::Path, value: &str) -> io::Result<()> {
    std::fs::write(path, format!("{value}\n"))
}

/// `echo value > <root>/net/<family>/conf/<iface>/<key>`: a setting of one interface (`family`
/// `ipv4` or `ipv6`; `root` is `/proc/sys`, a temporary directory in the tests). The interface's name
/// is ONE path component whatever dots it has (`eth0.100` is a VLAN link; [`sysctl`] reads dots as
/// slashes and would write `eth0/100`); a name with a slash, an empty one, `.` and `..` are refused.
pub(crate) fn sysctl_iface_at(
    root: &std::path::Path,
    family: &str,
    iface: &str,
    key: &str,
    value: &str,
) -> io::Result<()> {
    write_sysctl(&iface_setting_path(root, family, iface, key)?, value)
}

/// `cat <root>/net/<family>/conf/<iface>/<key>`: the first line of one interface's setting, as the
/// kernel SHOWS it. A write the kernel accepts can still reach nothing (the IPv6 `all` keys are read
/// by no setting init writes, and a NIC whose driver is built in registered before init and kept the
/// values it copied then), so init reads back what it meant to set (X-DELTA-NODE-INIT-23). procfs
/// reports every file as empty to `stat`, so the line is read by its end and not by the size
/// ([`crate::util::safe_fs::read_attr_line`]).
pub(crate) fn sysctl_iface_get_at(
    root: &std::path::Path,
    family: &str,
    iface: &str,
    key: &str,
) -> io::Result<String> {
    crate::util::safe_fs::read_attr_line(
        &iface_setting_path(root, family, iface, key)?,
        azlin_proto::units::ByteSize::new(32),
    )
}

/// The file of one interface's setting under `root`; the interface is one path component.
fn iface_setting_path(
    root: &std::path::Path,
    family: &str,
    iface: &str,
    key: &str,
) -> io::Result<std::path::PathBuf> {
    if iface.is_empty() || iface == "." || iface == ".." || iface.contains(['/', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{iface:?} is no interface name"),
        ));
    }
    Ok(root
        .join("net")
        .join(family)
        .join("conf")
        .join(iface)
        .join(key))
}

pub fn write_file(path: &str, value: &str) -> io::Result<()> {
    std::fs::write(path, value)
}

pub fn set_hostname(name: &str) -> io::Result<()> {
    rustix::system::sethostname(name.as_bytes())?;
    Ok(())
}

pub fn chown(path: &str, uid: u32, gid: u32) -> io::Result<()> {
    // `from_raw_unchecked` passes any id through as the kernel reads it, like chown(2) does.
    let (u, g) = (Uid::from_raw_unchecked(uid), Gid::from_raw_unchecked(gid));
    rustix::fs::chown(path, Some(u), Some(g))?;
    Ok(())
}

pub fn set_time(unix_ns: i128) -> io::Result<()> {
    // to the nanosecond (ARCH27 K8-7: whole seconds left every node up to a second behind)
    let secs = i64::try_from(unix_ns.div_euclid(1_000_000_000))
        .map_err(|_| io::Error::other("a time past the clock's range"))?;
    let nanos = i64::try_from(unix_ns.rem_euclid(1_000_000_000)).unwrap_or(0);
    let ts = Timespec {
        tv_sec: secs,
        tv_nsec: nanos as _,
    };
    rustix::time::clock_settime(ClockId::Realtime, ts)?;
    Ok(())
}

/// Microseconds since the kernel started (`CLOCK_BOOTTIME`, the clock of the kernel's own lines).
pub fn boottime_us() -> u64 {
    let Ok(ts) = rustix::time::clock_gettime_dynamic(DynamicClockId::Known(ClockId::Boottime))
    else {
        return 0;
    };
    (ts.tv_sec.max(0) as u64)
        .saturating_mul(1_000_000)
        .saturating_add((ts.tv_nsec.max(0) as u64) / 1000)
}

/// Reaps every exited child without blocking; returns the (pid, status) pairs.
pub fn reap() -> Vec<(i32, WaitStatus)> {
    let mut out = Vec::new();
    // Ok(None) means no child has exited yet; an error (ECHILD: no children) ends it too.
    while let Ok(Some((pid, status))) = rustix::process::waitpid(None, WaitOptions::NOHANG) {
        out.push((pid.as_raw_nonzero().get(), status));
    }
    out
}

/// Sends `sig` to process `pid`. Pid 0 or below would mean a process group, which no caller
/// wants, so it is refused with EINVAL.
pub fn kill(pid: i32, sig: Signal) -> io::Result<()> {
    // `Pid::from_raw` panics on a negative number: the check comes first
    let pid = (pid > 0).then(|| Pid::from_raw(pid)).flatten();
    let Some(pid) = pid else {
        return Err(Errno::INVAL.into());
    };
    rustix::process::kill_process(pid, sig)?;
    Ok(())
}

/// Why a bounded call was not made at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A call for this key is running now (its caller is still waiting for it).
    Busy,
    /// An earlier call for this key gave up waiting and its thread has not returned: whatever it
    /// asks (a device, a mount) hangs, and a second thread would only join the first.
    Stuck,
    /// [`MAX_STUCK`] other keys are stuck: more threads would only be more hung ones.
    PoolFull,
    /// The thread could not be started (said).
    NoThread(String),
    /// The thread ended without an answer (it panicked).
    Lost,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Busy => f.write_str("a call for it is running"),
            Refusal::Stuck => f.write_str("an earlier call for it still hangs"),
            Refusal::PoolFull => write!(f, "{MAX_STUCK} other calls hang already"),
            Refusal::NoThread(e) => write!(f, "no thread: {e}"),
            Refusal::Lost => f.write_str("the call ended without an answer"),
        }
    }
}

/// How a bounded call ended (REVIEW28 B7-9, X-AR4-28): a timeout, a refusal and a failed spawn
/// were all `None`, and the caller logged each as "did not answer within N s".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bounded<T> {
    /// It answered within its limit.
    Done(T),
    /// It did not answer within its limit; its thread may still be running.
    TimedOut,
    /// It was not made.
    Refused(Refusal),
}

impl<T> Bounded<T> {
    /// The answer, if there is one.
    pub fn done(self) -> Option<T> {
        match self {
            Bounded::Done(v) => Some(v),
            Bounded::TimedOut | Bounded::Refused(_) => None,
        }
    }

    /// What a log line says of a call that did not answer (`what` is the call: "probe of
    /// /dev/sdb", `limit` the wait it had); none when it answered.
    pub fn unanswered(&self, what: &str, limit: std::time::Duration) -> Option<String> {
        match self {
            Bounded::Done(_) => None,
            Bounded::TimedOut => Some(format!(
                "{what} did not answer within {} s (a dying disk?)",
                limit.as_secs()
            )),
            Bounded::Refused(why) => Some(format!("{what} was not tried: {why}")),
        }
    }
}

/// How many keys may be stuck (given up on, their thread not back) before a new key is refused
/// too: a thread that hangs in the kernel stays, so the count of them is what is bounded.
pub const MAX_STUCK: usize = 8;

/// The bounded calls running now, by key. The value is (the call's number, whether its caller
/// gave up on it). A key is in the map from its spawn until the call returns, and that is before
/// its caller hears the answer.
pub struct Pool {
    calls: std::sync::Mutex<std::collections::BTreeMap<String, (u64, bool)>>,
    next: std::sync::atomic::AtomicU64,
    max_stuck: usize,
}

/// Takes the key of a call out of its pool when the call's thread ends, whichever way it ends.
struct Release {
    pool: std::sync::Arc<Pool>,
    key: String,
    id: u64,
}

impl Drop for Release {
    fn drop(&mut self) {
        self.pool.finish(&self.key, self.id);
    }
}

impl Pool {
    /// A pool that refuses a new key while `max_stuck` others are stuck.
    pub fn new(max_stuck: usize) -> std::sync::Arc<Pool> {
        std::sync::Arc::new(Pool {
            calls: std::sync::Mutex::new(std::collections::BTreeMap::new()),
            next: std::sync::atomic::AtomicU64::new(0),
            max_stuck,
        })
    }

    fn calls(&self) -> std::sync::MutexGuard<'_, std::collections::BTreeMap<String, (u64, bool)>> {
        self.calls.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Admits a call for `key`: its number, or why not.
    fn begin(&self, key: &str) -> Result<u64, Refusal> {
        let mut calls = self.calls();
        if let Some((_, gave_up)) = calls.get(key) {
            return Err(if *gave_up {
                Refusal::Stuck
            } else {
                Refusal::Busy
            });
        }
        if calls.values().filter(|(_, gave_up)| *gave_up).count() >= self.max_stuck {
            return Err(Refusal::PoolFull);
        }
        let id = self
            .next
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .wrapping_add(1);
        calls.insert(key.to_string(), (id, false));
        Ok(id)
    }

    /// The caller of call `id` stopped waiting for it.
    fn give_up(&self, key: &str, id: u64) {
        if let Some(call) = self.calls().get_mut(key) {
            // a later call for the same key is not the one that timed out
            if call.0 == id {
                call.1 = true;
            }
        }
    }

    /// Call `id`'s thread is back.
    fn finish(&self, key: &str, id: u64) {
        let mut calls = self.calls();
        if calls.get(key).is_some_and(|c| c.0 == id) {
            calls.remove(key);
        }
    }

    /// Whether a call for `key` was given up on and its thread is not back.
    pub fn stuck_key(&self, key: &str) -> bool {
        self.calls().get(key).is_some_and(|(_, gave_up)| *gave_up)
    }

    /// How many keys are stuck now.
    pub fn stuck(&self) -> usize {
        self.calls()
            .values()
            .filter(|(_, gave_up)| *gave_up)
            .count()
    }

    /// Runs `f` on a thread of its own and waits at most `limit` for it. A call into a dying disk
    /// (a superblock read, a mount) can sleep in the kernel forever; then PID 1 goes on without it
    /// and gets [`Bounded::TimedOut`]. The thread stays, and the call's `key` (the device, the
    /// mount point) is [`Refusal::Stuck`] until it returns: one hung device costs one thread
    /// however often it is probed, and no more than `max_stuck` keys are stuck at once.
    pub fn run<T: Send + 'static>(
        self: &std::sync::Arc<Pool>,
        key: &str,
        name: &str,
        limit: std::time::Duration,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Bounded<T> {
        let id = match self.begin(key) {
            Ok(id) => id,
            Err(why) => return Bounded::Refused(why),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let release = Release {
            pool: self.clone(),
            key: key.to_string(),
            id,
        };
        let spawned = std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let r = f();
                // The key is free before the caller hears the answer: a caller that goes on to
                // the next call for the same key (the ESP's remount read-write, then read-only)
                // must not find its own finished call still in the pool. A panic in `f` drops
                // `release` on the way out, as before.
                drop(release);
                let _ = tx.send(r); // the caller may have given up waiting
            });
        if let Err(e) = spawned {
            // the closure (and the Release in it) was dropped with the failed spawn
            return Bounded::Refused(Refusal::NoThread(e.to_string()));
        }
        match rx.recv_timeout(limit) {
            Ok(r) => Bounded::Done(r),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                self.give_up(key, id);
                Bounded::TimedOut
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Bounded::Refused(Refusal::Lost),
        }
    }
}

/// The pool every call of init shares.
pub fn pool() -> &'static std::sync::Arc<Pool> {
    static POOL: std::sync::OnceLock<std::sync::Arc<Pool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| Pool::new(MAX_STUCK))
}

/// [`Pool::run`] in the pool of init.
pub fn run_bounded<T: Send + 'static>(
    key: &str,
    name: &str,
    limit: std::time::Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Bounded<T> {
    pool().run(key, name, limit, f)
}

/// The shutdown's flush of every file system: on a thread outside the pool ([`run_unpooled`]),
/// waited for at most `limit`.
pub fn sync_all(limit: std::time::Duration) -> Bounded<()> {
    run_unpooled("sync", limit, sync)
}

/// Runs `f` on a thread of its own that no pool counts or refuses, and waits at most `limit`: the
/// shutdown's `sync` must run however many other calls hang (REVIEW28 B7-9: with the pool full it
/// was refused without a try).
pub fn run_unpooled<T: Send + 'static>(
    name: &str,
    limit: std::time::Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> Bounded<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            let r = f();
            let _ = tx.send(r); // the caller may have given up waiting
        });
    if let Err(e) = spawned {
        return Bounded::Refused(Refusal::NoThread(e.to_string()));
    }
    match rx.recv_timeout(limit) {
        Ok(r) => Bounded::Done(r),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Bounded::TimedOut,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Bounded::Refused(Refusal::Lost),
    }
}

/// Sets a terminal up for init, which writes to it and never reads: XON/XOFF is off (`IXON`), so a Ctrl-S
/// cannot stop init's lines, and what somebody types is not shown (`ECHO`), as it may be a password that
/// was meant for another window. Anything that is not a terminal answers ENOTTY.
pub fn console_for_output(f: BorrowedFd<'_>) -> io::Result<()> {
    let mut t = rustix::termios::tcgetattr(f)?;
    t.input_modes.remove(InputModes::IXON);
    t.local_modes.remove(LocalModes::ECHO);
    rustix::termios::tcsetattr(f, OptionalActions::Now, &t)?;
    Ok(())
}

/// How many letters the terminal `f` has room for. None when it does not say: it is no terminal, or a
/// serial line, where nobody knows what is at the other end.
pub fn terminal_size(f: BorrowedFd<'_>) -> Option<super::page::Size> {
    let size = rustix::termios::tcgetwinsize(f).ok()?;
    (size.ws_row > 0 && size.ws_col > 0).then_some(super::page::Size {
        rows: size.ws_row,
        cols: size.ws_col,
    })
}

/// Waits at most `limit` for `f` to take a write; none waits without a limit.
pub fn wait_writable(f: BorrowedFd<'_>, limit: Option<azlin_proto::units::Millis>) -> bool {
    let limit = limit.map(|ms| Timespec {
        tv_sec: i64::try_from(ms.get() / 1000).unwrap_or(i64::MAX),
        tv_nsec: i64::try_from(ms.get() % 1000).unwrap_or(0) * 1_000_000,
    });
    let mut fds = [PollFd::new(&f, PollFlags::OUT)];
    let r = rustix::event::poll(&mut fds, limit.as_ref());
    matches!(r, Ok(n) if n > 0) && fds.iter().any(|p| p.revents().contains(PollFlags::OUT))
}

/// Sleeps forever. PID 1 must never exit, or the kernel panics, so this is the last resort when
/// nothing else can run.
pub fn sleep_forever() -> ! {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    /// A call that parks until `release` is sent, counting the threads that started in `started`.
    fn parked(
        started: &Arc<AtomicUsize>,
    ) -> (mpsc::Sender<()>, impl FnOnce() -> u8 + Send + 'static) {
        let (release, wait) = mpsc::channel::<()>();
        let started = started.clone();
        (release, move || {
            started.fetch_add(1, Ordering::SeqCst);
            let _ = wait.recv();
            7
        })
    }

    /// Waits until `pool` has no stuck key (the parked threads returned).
    fn drained(pool: &Pool) {
        let until = Instant::now() + Duration::from_secs(5);
        while pool.stuck() > 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(pool.stuck(), 0, "the parked threads did not return");
    }

    /// REVIEW28 B7-9 (X-AR4-28): the pool counted running calls, so one disk whose reads hang used
    /// a thread at every probe (a rescan probes it three times) and eight of those made every
    /// later call, of any disk, refuse at once and be logged as a 10 s timeout. A call is keyed
    /// now: while the first call for a device hangs, a second for the same device is refused at
    /// once with a word of its own and starts no thread, and another device is probed as usual.
    /// Mutation check (run by hand): key every call "probe" and the second device is refused.
    #[test]
    fn a_hung_device_costs_one_thread_however_often_it_is_probed() {
        let pool = Pool::new(MAX_STUCK);
        let started = Arc::new(AtomicUsize::new(0));
        let (release, hang) = parked(&started);
        assert_eq!(
            pool.run("sdb", "probe", Duration::from_millis(60), hang),
            Bounded::TimedOut,
            "the first call waits out its limit"
        );
        let asked = Instant::now();
        for _ in 0..19 {
            let again = pool.run("sdb", "probe", Duration::from_secs(10), || 1u8);
            assert_eq!(again, Bounded::Refused(Refusal::Stuck));
        }
        assert!(asked.elapsed() < Duration::from_secs(1), "a refusal waits");
        assert_eq!(started.load(Ordering::SeqCst), 1, "one thread, 20 calls");
        assert_eq!(
            pool.run("sdc", "probe", Duration::from_secs(5), || 5u8),
            Bounded::Done(5),
            "another device is probed as usual"
        );
        assert_eq!(pool.stuck(), 1);
        release.send(()).unwrap();
        drained(&pool);
        assert_eq!(
            pool.run("sdb", "probe", Duration::from_secs(5), || 9u8),
            Bounded::Done(9),
            "the key is free again once its thread returned"
        );
    }

    /// The key of a call is free when its caller has the answer (the ESP's remount read-write and
    /// then read-only, one right after the other, are two calls for one key). The thread used to
    /// send the answer first and give the key back when it returned, so under load the caller's next
    /// call found the finished one still in the pool and was refused with `Busy`: the ESP stayed
    /// read-write, and four tests of `upgrade` failed in a full run. The race is a few instructions
    /// wide, so the call is repeated; with the key given back first it can never be refused.
    #[test]
    fn the_next_call_for_a_key_is_never_refused_by_the_call_that_just_answered() {
        let pool = Pool::new(MAX_STUCK);
        for i in 0..5000u32 {
            assert_eq!(
                pool.run("esp", "esp", Duration::from_secs(5), move || i),
                Bounded::Done(i),
                "call {i}: refused by the call before it"
            );
        }
        assert_eq!(pool.stuck(), 0);
    }

    /// The ways a call does not answer are told apart: a timeout, and a refusal because the stuck
    /// keys are used up (they were all `None`, logged as "did not answer within 10 s").
    #[test]
    fn a_call_that_does_not_answer_says_why() {
        let pool = Pool::new(2);
        let started = Arc::new(AtomicUsize::new(0));
        let mut releases = Vec::new();
        for key in ["sda", "sdb"] {
            let (release, hang) = parked(&started);
            releases.push(release);
            assert_eq!(
                pool.run(key, "probe", Duration::from_millis(30), hang),
                Bounded::TimedOut
            );
        }
        assert_eq!(pool.stuck(), 2);
        let full = pool.run("sdc", "probe", Duration::from_secs(5), || 1u8);
        assert_eq!(full, Bounded::Refused(Refusal::PoolFull));
        assert_eq!(
            started.load(Ordering::SeqCst),
            2,
            "the third key spawned none"
        );
        let said = full.unanswered("probe of /dev/sdc", Duration::from_secs(10));
        assert!(said.is_some_and(|s| s.contains("not tried") && s.contains("hang")));
        let timed =
            Bounded::<u8>::TimedOut.unanswered("probe of /dev/sdb", Duration::from_secs(10));
        assert!(timed.is_some_and(|s| s.contains("did not answer within 10 s")));
        assert!(Bounded::Done(1u8)
            .unanswered("probe", Duration::from_secs(1))
            .is_none());
        for r in releases {
            r.send(()).unwrap();
        }
        drained(&pool);
    }

    /// A key whose call is still being waited for is busy (not stuck: nobody gave up on it), and a
    /// second call for it starts no thread.
    #[test]
    fn a_key_whose_call_is_waited_for_is_busy() {
        let pool = Pool::new(MAX_STUCK);
        let started = Arc::new(AtomicUsize::new(0));
        let (release, hang) = parked(&started);
        let first = {
            let pool = pool.clone();
            std::thread::spawn(move || pool.run("sdd", "probe", Duration::from_secs(30), hang))
        };
        let until = Instant::now() + Duration::from_secs(5);
        while started.load(Ordering::SeqCst) < 1 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            pool.run("sdd", "probe", Duration::from_secs(1), || 2u8),
            Bounded::Refused(Refusal::Busy)
        );
        assert_eq!(pool.stuck(), 0, "nobody gave up on it");
        release.send(()).unwrap();
        assert_eq!(first.join().unwrap(), Bounded::Done(7));
    }

    /// REVIEW28 B7-9: at shutdown `run_bounded("sync", ..)` was refused without a try when the
    /// pool was full, and the node went down with its page cache unflushed. The flush runs on a
    /// thread outside the pool: with every slot of a pool taken, a call is refused and the flush
    /// still runs.
    #[test]
    fn the_shutdown_sync_does_not_need_a_free_slot() {
        let pool = Pool::new(1);
        let started = Arc::new(AtomicUsize::new(0));
        let (release, hang) = parked(&started);
        assert_eq!(
            pool.run("sdb", "probe", Duration::from_millis(30), hang),
            Bounded::TimedOut
        );
        assert_eq!(
            pool.run("sync", "sync", Duration::from_secs(5), || ()),
            Bounded::Refused(Refusal::PoolFull),
            "setup: the pool refuses a new key"
        );
        assert_eq!(
            run_unpooled("sync", Duration::from_secs(5), || 4u8),
            Bounded::Done(4)
        );
        // the shutdown's own call is the unpooled one (it reaches the kernel's sync: no error)
        assert_eq!(sync_all(Duration::from_secs(60)), Bounded::Done(()));
        release.send(()).unwrap();
        drained(&pool);
    }

    #[test]
    fn a_sysctl_is_written_as_echo_writes_it_with_its_newline() {
        // kernel.printk_devkmsg takes only a whole line ("on\n"): the kernel compares the written
        // length with the word plus its newline and answers EINVAL to a bare "on"
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("kernel")).unwrap();
        sysctl_at(dir.path(), "kernel.printk_devkmsg", "on").unwrap();
        let written = std::fs::read_to_string(dir.path().join("kernel/printk_devkmsg")).unwrap();
        assert_eq!(written, "on\n");
    }

    /// X-DELTA-NODE-INIT-23: the setting of an interface is read back from the same path it is written
    /// to, by its line (procfs files are empty to `stat`), with the interface's dots kept and a name
    /// that is a path refused.
    #[test]
    fn x_delta_node_init_23_an_interface_setting_is_read_back_from_where_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        for iface in ["eth0", "eth0.100"] {
            std::fs::create_dir_all(dir.path().join("net/ipv6/conf").join(iface)).unwrap();
            sysctl_iface_at(dir.path(), "ipv6", iface, "accept_ra", "0").unwrap();
            assert_eq!(
                sysctl_iface_get_at(dir.path(), "ipv6", iface, "accept_ra").unwrap(),
                "0",
                "{iface}"
            );
        }
        let missing = sysctl_iface_get_at(dir.path(), "ipv4", "eth0", "accept_redirects");
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
        for bad in ["", ".", "..", "../x", "eth0/../../kernel"] {
            let err = sysctl_iface_get_at(dir.path(), "ipv6", bad, "accept_ra").unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
    }

    /// REVIEW28 X-DELTA-NODE-DATA-26: a setting of one interface goes to a path whose interface
    /// component keeps its dots (`eth0.100`, a VLAN link: `sysctl`'s dots-as-slashes would write
    /// `eth0/100`), and a name that is a path - a slash, `..`, empty - is refused, not written.
    #[test]
    fn x_delta_node_data_26_an_interface_setting_keeps_the_dots_of_its_name_and_refuses_a_path() {
        let dir = tempfile::tempdir().unwrap();
        for iface in ["eth0", "eth0.100"] {
            std::fs::create_dir_all(dir.path().join("net/ipv6/conf").join(iface)).unwrap();
            sysctl_iface_at(dir.path(), "ipv6", iface, "accept_ra", "0").unwrap();
            let got = std::fs::read_to_string(
                dir.path()
                    .join("net/ipv6/conf")
                    .join(iface)
                    .join("accept_ra"),
            )
            .unwrap();
            assert_eq!(got, "0\n", "{iface}");
        }
        for bad in ["", ".", "..", "../x", "eth0/../../kernel", "a\0b"] {
            let err = sysctl_iface_at(dir.path(), "ipv6", bad, "accept_ra", "0").unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
        assert!(
            !dir.path().join("kernel").exists(),
            "nothing was written outside"
        );
    }
}
