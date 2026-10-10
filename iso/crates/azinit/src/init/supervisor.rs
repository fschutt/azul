//! The supervised children (§4.8): `s3d` (the same binary, role `s3d`, uid 1000 with
//! `CAP_NET_BIND_SERVICE`) and `logship` (role `logship`, uid 1000 without any capability: it ships
//! the log ring and the boot status to Turso, REVIEW-INIT-2026-10.md I6). A child that exits is
//! restarted with a backoff; its stdout and stderr are pipes init reads into the log ring (I5); a
//! shutdown stops it: SIGTERM, a grace, SIGKILL, and a bounded wait (a child stuck in the kernel
//! does not hold the shutdown, I13).

#![allow(unsafe_code)]

use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::ring::Source;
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

/// Drops to `uid` (groups none), with only `CAP_NET_BIND_SERVICE` (permitted, effective,
/// inheritable, ambient) when `bind_cap`, and always with no-new-privileges. Runs between fork and
/// exec: only async-signal-safe calls.
fn drop_privileges(uid: u32, bind_cap: bool) -> std::io::Result<()> {
    unsafe {
        if bind_cap && libc::prctl(libc::PR_SET_KEEPCAPS, 1, 0, 0, 0) != 0 {
            return Err(std::io::Error::last_os_error());
        }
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
            // not fatal: ports above 1024 (the dev layout) need no capability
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
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

pub struct Supervisor {
    pub name: &'static str,
    source: Source,
    /// The panic hook's slot for this child's pid (`panic.rs`).
    slot: usize,
    exe: String,
    args: Vec<String>,
    bind_cap: bool,
    /// A failed spawn is tried again after the backoff. s3d's is DNSNODE17's (review D3).
    retry_spawn: bool,
    pub child: Option<Child>,
    failures: u32,
    last_start: Instant,
    restart_at: Option<Instant>,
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
        }
    }

    pub fn s3d(node_toml: &str, data_dirs: &[String]) -> Supervisor {
        Supervisor::new(
            "s3d",
            Source::S3d,
            super::panic::S3D,
            Self::args_for(node_toml, data_dirs),
            true,
            false,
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

    /// The next (re)start of s3d sees the disks mounted since boot (§7.14).
    pub fn set_data_dirs(&mut self, data_dirs: &[String]) {
        let node_toml = self.args.get(2).cloned().unwrap_or_default();
        self.args = Self::args_for(&node_toml, data_dirs);
    }

    pub fn start(&mut self) {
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
            }
            Err(e) => {
                initwarn!("{}: spawn: {e}", self.name);
                self.failures = self.failures.saturating_add(1);
                if self.retry_spawn {
                    self.restart_at = Some(Instant::now() + self.backoff());
                }
            }
        }
    }

    /// After `waitpid` reaped `pid`: when it was this child, the restart is scheduled (1 s, 2 s, ...
    /// 60 s; the count starts again after 10 healthy minutes). Returns whether it was this child.
    pub fn on_child_exit(&mut self, pid: i32, status: i32) -> bool {
        let Some(c) = self.child.as_ref() else {
            return false;
        };
        if c.id() as i32 != pid {
            return false;
        }
        self.child = None;
        super::panic::set_child(self.slot, None);
        if self.last_start.elapsed() > Duration::from_secs(600) {
            self.failures = 0;
        }
        self.failures = self.failures.saturating_add(1);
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
