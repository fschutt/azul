//! Runs `s3d` (the same binary, role `s3d`) as uid 1000 with `CAP_NET_BIND_SERVICE`, restarts it with a
//! backoff when it exits, and drains it on a shutdown request.

#![allow(unsafe_code)]

use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::{initlog, initwarn};

pub const S3D_UID: u32 = 1000;
const CAP_NET_BIND_SERVICE: u32 = 10;

#[repr(C)]
struct CapHeader {
    version: u32,
    pid: i32,
}

#[repr(C)]
struct CapData {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}

/// Drops to `uid` keeping only `CAP_NET_BIND_SERVICE` (permitted, effective, inheritable, ambient).
fn drop_privileges(uid: u32) -> std::io::Result<()> {
    unsafe {
        if libc::prctl(libc::PR_SET_KEEPCAPS, 1, 0, 0, 0) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        libc::setgroups(0, std::ptr::null());
        if libc::setgid(uid) != 0 || libc::setuid(uid) != 0 {
            return Err(std::io::Error::last_os_error());
        }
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
        if libc::syscall(libc::SYS_capset, &hdr as *const CapHeader, data.as_ptr()) != 0 {
            // not fatal: ports above 1024 (the dev layout) need no capability
            return Ok(());
        }
        libc::prctl(
            libc::PR_CAP_AMBIENT,
            libc::PR_CAP_AMBIENT_RAISE,
            CAP_NET_BIND_SERVICE,
            0,
            0,
        );
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
    }
    Ok(())
}

/// A release whose s3d fails this many starts ...
pub const CRASH_LOOP_STARTS: usize = 5;
/// ... within this many seconds crash-loops: init rolls back to the other slot (`upgrade`).
pub const CRASH_LOOP_WINDOW_SECS: u64 = 600;

/// The times (monotonic seconds) of s3d's last failed starts, at most [`CRASH_LOOP_STARTS`].
#[derive(Debug, Default, Clone)]
pub struct CrashWindow {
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

pub struct Supervisor {
    exe: String,
    args: Vec<String>,
    pub child: Option<Child>,
    failures: u32,
    last_start: Instant,
    /// The failed starts of the last ten minutes (a crash loop rolls the release back).
    pub crashes: CrashWindow,
    /// [`super::liveness::mono`] + 1 of the running s3d's start, 0 for none (the liveness probe's).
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

    /// The next (re)start of s3d sees the disks mounted since boot (§7.14).
    pub fn set_data_dirs(&mut self, data_dirs: &[String]) {
        let node_toml = self.args.get(2).cloned().unwrap_or_default();
        self.args = Self::args_for(&node_toml, data_dirs);
    }

    pub fn new(node_toml: &str, data_dirs: &[String]) -> Supervisor {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "/init".into());
        let args = Self::args_for(node_toml, data_dirs);
        Supervisor {
            exe,
            args,
            child: None,
            failures: 0,
            last_start: Instant::now(),
            crashes: CrashWindow::default(),
            started: Default::default(),
        }
    }

    /// Whether it spawned; a failed spawn counts as a failure ([`Supervisor::restart_at`] retries).
    pub fn start(&mut self) -> bool {
        let mut cmd = Command::new(&self.exe);
        cmd.args(&self.args)
            .env_clear()
            .env("PATH", "/")
            .env("HOME", "/run/azlin")
            .env("AZLIN_LOG", "info")
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        unsafe {
            cmd.pre_exec(|| drop_privileges(S3D_UID));
        }
        match cmd.spawn() {
            Ok(c) => {
                initlog!("s3d started (pid {})", c.id());
                self.child = Some(c);
                self.last_start = Instant::now();
                self.started.store(
                    super::liveness::mono().saturating_add(1),
                    std::sync::atomic::Ordering::Relaxed,
                );
                true
            }
            Err(e) => {
                initwarn!("s3d: spawn: {e}");
                self.failures += 1;
                self.crashes.record(super::liveness::mono());
                false
            }
        }
    }

    /// When the next start is due: `scheduled` as it is, or - with no s3d running and none
    /// scheduled (a spawn that failed) - after the backoff from `now`.
    pub fn restart_at(&self, scheduled: Option<Instant>, now: Instant) -> Option<Instant> {
        match (scheduled, &self.child) {
            (Some(at), _) => Some(at),
            (None, None) => Some(now + self.backoff()),
            (None, Some(_)) => None,
        }
    }

    /// The liveness probe found s3d hung: SIGKILL; the reaper sees the exit and restarts it.
    pub fn kill_hung(&mut self) {
        if let Some(c) = self.child.as_ref() {
            super::sys::kill(c.id() as i32, libc::SIGKILL);
        }
    }

    /// Called on SIGCHLD: a dead s3d is restarted after a backoff (1 s, 2 s, ... 60 s; reset after 10
    /// healthy minutes).
    pub fn on_child_exit(&mut self, pid: i32, status: i32) -> bool {
        let Some(c) = self.child.as_ref() else {
            return false;
        };
        if c.id() as i32 != pid {
            return false;
        }
        self.child = None;
        self.started.store(0, std::sync::atomic::Ordering::Relaxed);
        if self.last_start.elapsed() > Duration::from_secs(600) {
            self.failures = 0;
        }
        self.failures += 1;
        self.crashes.record(super::liveness::mono());
        let code = if libc::WIFEXITED(status) {
            format!("exit {}", libc::WEXITSTATUS(status))
        } else {
            format!("signal {}", libc::WTERMSIG(status))
        };
        initwarn!(
            "s3d {code}; restart {} in {} s",
            self.failures,
            self.backoff().as_secs()
        );
        true
    }

    pub fn backoff(&self) -> Duration {
        Duration::from_secs((1u64 << self.failures.min(6)).min(60))
    }

    /// SIGTERM, then up to `grace` for the drain, then SIGKILL.
    pub fn stop(&mut self, grace: Duration) {
        let Some(mut c) = self.child.take() else {
            return;
        };
        let pid = c.id() as i32;
        super::sys::kill(pid, libc::SIGTERM);
        let deadline = Instant::now() + grace;
        loop {
            match c.try_wait() {
                Ok(Some(_)) => {
                    initlog!("s3d stopped");
                    return;
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(200))
                }
                _ => break,
            }
        }
        initwarn!("s3d did not stop in {} s; killing", grace.as_secs());
        let _ = c.kill();
        let _ = c.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_spawn_is_tried_again_after_the_backoff() {
        let mut s = Supervisor::new("/run/azlin/node.toml", &[]);
        s.exe = "/nonexistent/azinit".into();
        assert!(!s.start(), "no such binary");
        assert!(s.child.is_none());
        let now = Instant::now();
        assert_eq!(
            s.restart_at(None, now),
            Some(now + s.backoff()),
            "nothing runs and nothing is scheduled: try again"
        );
        let later = now + Duration::from_secs(5);
        assert_eq!(
            s.restart_at(Some(later), now),
            Some(later),
            "already scheduled"
        );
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
