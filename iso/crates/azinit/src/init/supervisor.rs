//! Starts and watches init's two children. Both are this same binary in another role:
//!
//! - `s3d`, the S3 server. It runs as uid 1000 with only `CAP_NET_BIND_SERVICE`, so it can listen
//!   on ports below 1024.
//! - `logship`, which ships the log ring and the boot status to Turso. It runs as uid 1000 without
//!   any capability.
//!
//! A child that exits is restarted after a backoff. Its stdout and stderr are pipes that init reads
//! into the log ring. On shutdown a child gets SIGTERM, a grace period, then SIGKILL, and init
//! waits only a bounded time, so a child stuck in the kernel cannot hold up the shutdown.

#![allow(unsafe_code)]

use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::ring::Source;
use crate::{initlog, initwarn};

/// The unprivileged user (and group) both children run as.
pub const S3D_UID: u32 = 1000;
const CAP_NET_BIND_SERVICE: u32 = 10;

/// capset(2)'s `struct __user_cap_header_struct`.
#[repr(C)]
struct CapHeader {
    /// `_LINUX_CAPABILITY_VERSION_3`, which takes two [`CapData`]s (capabilities 0-31 and 32-63).
    version: u32,
    /// 0: the calling thread.
    pid: i32,
}

/// capset(2)'s `struct __user_cap_data_struct`: one bit per capability in each set.
#[repr(C)]
struct CapData {
    /// The capabilities in use now.
    effective: u32,
    /// The most the thread may ever have.
    permitted: u32,
    /// What may pass on through an exec.
    inheritable: u32,
}

/// Drops to `uid` with no supplementary groups. With `bind_cap` it keeps only
/// `CAP_NET_BIND_SERVICE` (permitted, effective, inheritable and ambient). It always sets
/// no-new-privileges. Runs between fork and exec, so it makes only async-signal-safe calls.
fn drop_privileges(uid: u32, bind_cap: bool) -> std::io::Result<()> {
    unsafe {
        // KEEPCAPS keeps the permitted set across setuid, so the bind capability can be raised
        // again below.
        if bind_cap && libc::prctl(libc::PR_SET_KEEPCAPS, 1, 0, 0, 0) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        // No supplementary groups. The gid goes before the uid: once the uid is dropped, the gid
        // can no longer change.
        if libc::setgroups(0, std::ptr::null()) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        if libc::setgid(uid) != 0 || libc::setuid(uid) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        if bind_cap {
            let bit = 1u32 << CAP_NET_BIND_SERVICE;
            let hdr = CapHeader {
                version: 0x2008_0522,
                pid: 0,
            };
            let data = [
                CapData {
                    effective: bit,
                    permitted: bit,
                    inheritable: bit,
                },
                CapData {
                    effective: 0,
                    permitted: 0,
                    inheritable: 0,
                },
            ];
            // Not fatal: ports above 1024 (the dev layout) need no capability. The ambient set
            // is what keeps the capability across the exec (see `man 7 capabilities`).
            if libc::syscall(libc::SYS_capset, &hdr as *const CapHeader, data.as_ptr()) == 0 {
                libc::prctl(
                    libc::PR_CAP_AMBIENT,
                    libc::PR_CAP_AMBIENT_RAISE,
                    CAP_NET_BIND_SERVICE,
                    0,
                    0,
                );
            }
        }
        // Nothing the child executes can gain privileges (setuid binaries, file capabilities).
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// A release whose s3d fails this many starts ...
pub const CRASH_LOOP_STARTS: usize = 5;
/// ... within this many seconds crash-loops: init rolls back to the other slot (`upgrade`).
pub const CRASH_LOOP_WINDOW_SECS: u64 = 600;

/// The child's last failed starts, for the crash-loop check.
#[derive(Debug, Default, Clone)]
pub struct CrashWindow {
    /// [`super::liveness::mono`] seconds of the last failed starts, oldest first, at most
    /// [`CRASH_LOOP_STARTS`]. The main loop rolls the release back when [`CrashWindow::count`]
    /// reaches that limit.
    failures: std::collections::VecDeque<u64>,
}

impl CrashWindow {
    pub fn record(&mut self, at: u64) {
        self.failures.push_back(at);
        while self.failures.len() > CRASH_LOOP_STARTS {
            self.failures.pop_front();
        }
    }

    /// The failures within [`CRASH_LOOP_WINDOW_SECS`] before `now`.
    pub fn count(&self, now: u64) -> usize {
        self.failures
            .iter()
            .filter(|t| now.saturating_sub(**t) <= CRASH_LOOP_WINDOW_SECS)
            .count()
    }
}

/// One supervised child: how to start it, and its restart state.
pub struct Supervisor {
    /// `s3d` or `logship`, for log lines and thread names.
    pub name: &'static str,
    /// The ring source the child's output lines get.
    source: Source,
    /// The panic hook's slot for this child's pid (`panic.rs`).
    slot: usize,
    /// This binary's path. The child is the same binary in another role.
    exe: String,
    /// The child's arguments. For s3d, `args[2]` is the node.toml path; `set_data_dirs` reads it.
    args: Vec<String>,
    /// Whether the child keeps `CAP_NET_BIND_SERVICE` (s3d only).
    bind_cap: bool,
    /// Whether a failed spawn is tried again after the backoff. True for both children.
    retry_spawn: bool,
    /// The running child. None while it is down.
    pub child: Option<Child>,
    /// Failed starts in a row. Sets the backoff, and is reset after a run of over 10 minutes.
    failures: u32,
    /// When the child was started last, for the reset of `failures`.
    last_start: Instant,
    /// When the next start is due. None while the child runs, and after `stop`.
    restart_at: Option<Instant>,
    /// The failed starts of the last ten minutes (a crash-looping s3d rolls the release back).
    pub crashes: CrashWindow,
    /// The running child's start in [`super::liveness::mono`] seconds plus 1, or 0 when none runs.
    /// Shared with the liveness probe, which gives a fresh s3d its grace from here.
    pub started: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl Supervisor {
    fn args_for(node_toml: &str, data_dirs: &[String]) -> Vec<String> {
        let mut args = vec![
            "s3d".to_string(),
            "--node-toml".into(),
            node_toml.to_string(),
        ];
        for d in data_dirs {
            args.push("--data-dir".into());
            args.push(d.clone());
        }
        args
    }

    fn new(
        name: &'static str,
        source: Source,
        slot: usize,
        args: Vec<String>,
        bind_cap: bool,
        retry_spawn: bool,
    ) -> Supervisor {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "/init".into());
        Supervisor {
            name,
            source,
            slot,
            exe,
            args,
            bind_cap,
            retry_spawn,
            child: None,
            failures: 0,
            last_start: Instant::now(),
            restart_at: None,
            crashes: CrashWindow::default(),
            started: Default::default(),
        }
    }

    pub fn s3d(node_toml: &str, data_dirs: &[String]) -> Supervisor {
        Supervisor::new(
            "s3d",
            Source::S3d,
            super::panic::S3D,
            Self::args_for(node_toml, data_dirs),
            true,
            true,
        )
    }

    pub fn logship(node_toml: &str) -> Supervisor {
        Supervisor::new(
            "logship",
            Source::Logship,
            super::panic::LOGSHIP,
            vec![
                "logship".to_string(),
                "--node-toml".into(),
                node_toml.to_string(),
            ],
            false,
            true,
        )
    }

    /// Updates the `--data-dir` arguments, so the next start of s3d sees the disks mounted since
    /// boot.
    pub fn set_data_dirs(&mut self, data_dirs: &[String]) {
        let node_toml = self.args.get(2).cloned().unwrap_or_default();
        self.args = Self::args_for(&node_toml, data_dirs);
    }

    /// Starts the child and says whether it spawned. A failed spawn counts as a failure and is
    /// tried again after the backoff.
    pub fn start(&mut self) -> bool {
        // The kernel hands unknown command line parameters to init as environment variables, so
        // the child gets a clean environment.
        let mut cmd = Command::new(&self.exe);
        cmd.args(&self.args)
            .env_clear()
            .env("PATH", "/")
            .env("HOME", super::S3D_HOME)
            .env("AZLIN_LOG", "info")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let bind_cap = self.bind_cap;
        // pre_exec runs in the child between fork and exec. drop_privileges makes only
        // async-signal-safe calls, which is what that requires.
        unsafe {
            cmd.pre_exec(move || drop_privileges(S3D_UID, bind_cap));
        }
        match cmd.spawn() {
            Ok(mut c) => {
                initlog!("{} started (pid {})", self.name, c.id());
                if let Some(out) = c.stdout.take() {
                    super::log::forward(self.source, self.name, out);
                }
                if let Some(err) = c.stderr.take() {
                    super::log::forward(self.source, self.name, err);
                }
                super::panic::set_child(self.slot, Some(c.id()));
                self.child = Some(c);
                self.last_start = Instant::now();
                self.restart_at = None;
                self.started.store(
                    super::liveness::mono().saturating_add(1),
                    std::sync::atomic::Ordering::Relaxed,
                );
                true
            }
            Err(e) => {
                initwarn!("{}: spawn: {e}", self.name);
                self.failures = self.failures.saturating_add(1);
                self.crashes.record(super::liveness::mono());
                if self.retry_spawn {
                    self.restart_at = Some(Instant::now() + self.backoff());
                }
                false
            }
        }
    }

    /// The liveness probe found the child hung: SIGKILL; the reaper sees the exit and restarts it.
    pub fn kill_hung(&mut self) {
        if let Some(c) = self.child.as_ref() {
            if let Err(e) = super::sys::kill(c.id() as i32, libc::SIGKILL) {
                initwarn!("{}: SIGKILL: {e}", self.name);
            }
        }
    }

    /// Called after `waitpid` reaped `pid`. If it was this child, schedules the restart after the
    /// backoff (2 s, 4 s, ... up to 60 s; the count starts again after a run of over 10 minutes).
    /// Returns whether it was this child.
    pub fn on_child_exit(&mut self, pid: i32, status: i32) -> bool {
        let Some(c) = self.child.as_ref() else {
            return false;
        };
        if c.id() as i32 != pid {
            return false;
        }
        self.child = None;
        super::panic::set_child(self.slot, None);
        self.started.store(0, std::sync::atomic::Ordering::Relaxed);
        if self.last_start.elapsed() > Duration::from_secs(600) {
            self.failures = 0;
        }
        self.failures = self.failures.saturating_add(1);
        self.crashes.record(super::liveness::mono());
        let code = if libc::WIFEXITED(status) {
            format!("exit {}", libc::WEXITSTATUS(status))
        } else {
            format!("signal {}", libc::WTERMSIG(status))
        };
        let wait = self.backoff();
        self.restart_at = Some(Instant::now() + wait);
        initwarn!(
            "{} {code}; restart {} in {} s",
            self.name,
            self.failures,
            wait.as_secs()
        );
        true
    }

    /// When the next start is due (none while the child runs or none is scheduled).
    pub fn next_due(&self) -> Option<Instant> {
        if self.child.is_some() {
            return None;
        }
        self.restart_at
    }

    pub fn due(&self) -> bool {
        self.next_due().is_some_and(|t| Instant::now() >= t)
    }

    pub fn backoff(&self) -> Duration {
        Duration::from_secs((1u64 << self.failures.min(6)).min(60))
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// SIGTERM, then up to `grace` for the drain, then SIGKILL and at most 10 s more.
    pub fn stop(&mut self, grace: Duration) {
        self.restart_at = None;
        let Some(mut c) = self.child.take() else {
            return;
        };
        super::panic::set_child(self.slot, None);
        if let Err(e) = super::sys::kill(c.id() as i32, libc::SIGTERM) {
            initwarn!("{}: SIGTERM: {e}", self.name);
        }
        if wait_for(&mut c, grace) {
            initlog!("{} stopped", self.name);
            return;
        }
        initwarn!(
            "{} did not stop in {} s; killing",
            self.name,
            grace.as_secs()
        );
        if let Err(e) = c.kill() {
            initwarn!("{}: SIGKILL: {e}", self.name);
        }
        if !wait_for(&mut c, Duration::from_secs(10)) {
            initwarn!(
                "{}: still there 10 s after SIGKILL (stuck in the kernel); going on without it",
                self.name
            );
        }
    }
}

/// Waits at most `limit` for `c` to exit (`true`: it did, or another `waitpid` reaped it).
fn wait_for(c: &mut Child, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        match c.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(200)),
            Ok(None) => return false,
            // ECHILD: reaped already
            Err(_) => return true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_spawn_is_tried_again_after_the_backoff() {
        for mut s in [
            Supervisor::s3d("/run/azlin/node.toml", &[]),
            Supervisor::logship("/run/azlin/node.toml"),
        ] {
            s.exe = "/nonexistent/azinit".into();
            let before = Instant::now();
            assert!(!s.start(), "no such binary");
            assert!(s.child.is_none());
            let due = s
                .next_due()
                .expect("nothing runs: the next try is scheduled");
            assert!(due >= before + s.backoff() - Duration::from_millis(50));
            assert_eq!(s.crashes.count(super::super::liveness::mono()), 1);
        }
    }

    #[test]
    fn five_failed_starts_within_ten_minutes_are_a_crash_loop() {
        let mut w = CrashWindow::default();
        for t in [0, 60, 120, 180] {
            w.record(t);
        }
        assert_eq!(w.count(200), 4);
        w.record(240);
        assert_eq!(w.count(250), CRASH_LOOP_STARTS);
        assert_eq!(
            w.count(60 + CRASH_LOOP_WINDOW_SECS + 1),
            3,
            "older failures fall out of the window"
        );
        for t in 300..400 {
            w.record(t);
        }
        assert!(w.failures.len() <= CRASH_LOOP_STARTS, "bounded");
    }
}
