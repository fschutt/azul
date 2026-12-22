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

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rustix::process::{Signal, WaitStatus};

use azlin_proto::units::Secs;

use super::ring::Source;
use crate::contract::exit::ExitClass;
use crate::contract::roles;
use crate::{initlog, initwarn};

/// The unprivileged user (and group) both children run as.
pub const S3D_UID: u32 = 1000;

/// `CAP_NET_BIND_SERVICE` in a `/proc/<pid>/status` capability mask.
const CAP_NET_BIND_SERVICE_MASK: u64 = 1 << 10;

/// What `/proc/<pid>/status` says about a process's credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcCreds {
    /// Real, effective, saved and filesystem uid.
    pub uids: Vec<u32>,
    /// The same of the gid.
    pub gids: Vec<u32>,
    pub groups: Vec<u32>,
    /// `NoNewPrivs`; none from a kernel that does not say.
    pub no_new_privs: Option<bool>,
    pub cap_prm: u64,
    pub cap_eff: u64,
    /// `CapAmb`; none from a kernel that does not say.
    pub cap_amb: Option<u64>,
}

/// The credentials in a `/proc/<pid>/status` text; none when a line it needs is missing or does
/// not read.
pub fn proc_creds(status: &str) -> Option<ProcCreds> {
    let field = |name: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .map(str::trim)
    };
    let ids = |name: &str| -> Option<Vec<u32>> {
        field(name)?
            .split_whitespace()
            .map(|v| v.parse().ok())
            .collect()
    };
    let mask = |name: &str| field(name).and_then(|v| u64::from_str_radix(v, 16).ok());
    let uids = ids("Uid").filter(|v| v.len() == 4)?;
    let gids = ids("Gid").filter(|v| v.len() == 4)?;
    Some(ProcCreds {
        uids,
        gids,
        groups: ids("Groups")?,
        no_new_privs: field("NoNewPrivs").map(|v| v == "1"),
        cap_prm: mask("CapPrm")?,
        cap_eff: mask("CapEff")?,
        cap_amb: mask("CapAmb"),
    })
}

/// Why `c` is not a child dropped to `uid` (and gid `uid`) with no supplementary groups,
/// no-new-privileges and no capability but `CAP_NET_BIND_SERVICE` (only with `bind_cap`): what
/// the trust split rests on, s3d facing the internet without root (TESTREVIEW27 sys_raw.rs:719).
pub fn privilege_problem(c: &ProcCreds, uid: u32, bind_cap: bool) -> Option<String> {
    let allowed = if bind_cap {
        CAP_NET_BIND_SERVICE_MASK
    } else {
        0
    };
    if c.uids.iter().any(|u| *u != uid) {
        return Some(format!("uids {:?}, not {uid}", c.uids));
    }
    if c.gids.iter().any(|g| *g != uid) {
        return Some(format!("gids {:?}, not {uid}", c.gids));
    }
    if !c.groups.is_empty() {
        return Some(format!("supplementary groups {:?}", c.groups));
    }
    if c.no_new_privs != Some(true) {
        return Some("no-new-privileges is not set".into());
    }
    for (name, m) in [
        ("effective", c.cap_eff),
        ("permitted", c.cap_prm),
        ("ambient", c.cap_amb.unwrap_or(0)),
    ] {
        if m & !allowed != 0 {
            return Some(format!("{name} capabilities {m:#x}"));
        }
    }
    None
}

/// What init does with a child it just started ([`vet_started`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Started {
    /// Dropped as meant: it serves.
    Serves,
    /// Gone before its status was read (no status file): the reaper sees its exit.
    Gone,
    /// Killed, and why.
    Killed(String),
}

/// The check of a child init just started as `pid`: its `/proc/<pid>/status` (`read`) must show
/// it dropped to `uid` ([`privilege_problem`]). A child that kept a privilege is killed through
/// `kill` - that pid, the one read. So is one whose status reads but does not parse: credentials
/// that cannot be checked are not left serving (decided TESTFIX28: it only warned before, and the
/// child served unchecked). A status that is not there is a child already gone.
pub fn vet_started(
    pid: u32,
    uid: u32,
    bind_cap: bool,
    read: impl FnOnce(u32) -> std::io::Result<String>,
    kill: impl FnOnce(u32, &str),
) -> Started {
    let why = match read(pid) {
        Ok(text) => match proc_creds(&text) {
            Some(creds) => match privilege_problem(&creds, uid, bind_cap) {
                Some(why) => format!("started with privileges it must not have ({why})"),
                None => return Started::Serves,
            },
            None => "its /proc status does not read: its credentials cannot be checked".to_string(),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Started::Gone,
        Err(e) => format!("its /proc status: {e}: its credentials cannot be checked"),
    };
    kill(pid, &why);
    Started::Killed(why)
}

pub use crate::contract::exit::{
    CrashWindow, CRASH_LOOP_STARTS, CRASH_LOOP_WINDOW_SECS, HANG_STARTS, HANG_WINDOW_SECS,
};

/// How often an exit of the environment is said: once per this long, however often s3d restarts.
const ENVIRONMENT_TOLD_EVERY: Duration = Duration::from_secs(600);

/// What the supervisor tells of an exit of its child, in the order it is told, each with whether it
/// goes to the log (otherwise only to the boot status). Every warning is also the boot status' last
/// error ([`super::log::warn`]), so the LAST thing told is what a status reader sees: the restart
/// line came after the explanation of an environment exit and hid it, and the status said
/// "s3d exit 75; restart 3 in 8 s" with no word of why (X-DELTA-NODE-INIT-14). Now the restart line
/// comes first and the explanation, when the exit was the environment's or the configuration's (75,
/// 78: not a crash of the release, so said apart from the exits that count toward a rollback), last:
/// at every exit to the status, to the log once per [`ENVIRONMENT_TOLD_EVERY`].
fn exit_words(
    name: &str,
    how: &str,
    exit: Option<i32>,
    restart: &str,
    told: &mut Option<Instant>,
    now: Instant,
) -> Vec<(String, bool)> {
    let mut words = vec![(restart.to_string(), true)];
    if ExitClass::of(exit) == ExitClass::Environment {
        let log = told.is_none_or(|t| now.saturating_duration_since(t) >= ENVIRONMENT_TOLD_EVERY);
        if log {
            *told = Some(now);
        }
        let why = match exit {
            Some(crate::contract::exit::EX_CONFIG) => "its node.toml is wrong",
            _ => "the environment is not ready (the control plane did not answer, or its disks are not this node's)",
        };
        words.push((
            format!(
                "s3d-environment-exit: {name} {how}: {why}; it restarts with its backoff and this is not counted toward a rollback of the release"
            ),
            log,
        ));
    }
    words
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
    /// The running child. None while it is down.
    pub child: Option<Child>,
    /// Failed starts in a row. Sets the backoff, and is reset after a run of over 10 minutes.
    failures: u32,
    /// When the child was started last, for the reset of `failures`.
    last_start: Instant,
    /// When the next start is due. None while the child runs, and after `stop`.
    restart_at: Option<Instant>,
    /// The failed starts of the last ten minutes (a crash-looping s3d rolls the release back). Only
    /// a fault of the release counts: see [`CrashWindow::record_exit`].
    pub crashes: CrashWindow,
    /// init's liveness probe killed the running child ([`Supervisor::kill_hung`]): its exit is a
    /// start that hung, counted in [`CrashWindow::record_hang`].
    hung_kill: bool,
    /// When `s3d-environment-exit` was last logged (it is logged once per [`ENVIRONMENT_TOLD_EVERY`];
    /// the boot status gets it at every exit).
    environment_told: Option<Instant>,
    /// The running child's start in [`super::liveness::mono`] seconds plus 1, or 0 when none runs.
    /// Shared with the liveness probe, which gives a fresh s3d its grace from here.
    pub started: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl Supervisor {
    fn args_for(node_toml: &str, data_dirs: &[String]) -> Vec<String> {
        let mut args = vec![
            roles::S3D.to_string(),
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
            child: None,
            failures: 0,
            last_start: Instant::now(),
            restart_at: None,
            crashes: CrashWindow::default(),
            hung_kill: false,
            environment_told: None,
            started: Default::default(),
        }
    }

    pub fn s3d(node_toml: &str, data_dirs: &[String]) -> Supervisor {
        Supervisor::new(
            roles::S3D,
            Source::S3d,
            super::panic::S3D,
            Self::args_for(node_toml, data_dirs),
            true,
        )
    }

    pub fn logship(node_toml: &str) -> Supervisor {
        Supervisor::new(
            roles::LOGSHIP,
            Source::Logship,
            super::panic::LOGSHIP,
            vec![
                roles::LOGSHIP.to_string(),
                "--node-toml".into(),
                node_toml.to_string(),
            ],
            false,
        )
    }

    /// The command line the child is started with after the program: its role (`roles`), then its
    /// flags. The child's own parser takes exactly this (the `children` interface).
    pub fn command_line(&self) -> &[String] {
        &self.args
    }

    /// The environment of a child: nothing the kernel handed init as a command-line parameter, a
    /// `PATH` that finds no program, s3d's own HOME ([`super::S3D_HOME`], since `/run/azlin` is
    /// root's) and the log level the child reads ([`crate::util::logging::LOG_ENV`]).
    pub fn child_env() -> [(&'static str, String); 3] {
        [
            ("PATH", "/".to_string()),
            ("HOME", super::S3D_HOME.to_string()),
            (crate::util::logging::LOG_ENV, "info".to_string()),
        ]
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
            .envs(Self::child_env())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let bind_cap = self.bind_cap;
        crate::util::sys_raw::drop_privileges_at_exec(&mut cmd, S3D_UID, bind_cap);
        match cmd.spawn() {
            Ok(mut c) => {
                initlog!("{} started (pid {})", self.name, c.id());
                // the exec is done when spawn returns: the child's credentials are its own now.
                // One that kept a privilege it must not have, or whose credentials do not read,
                // is killed, never left serving
                let name = self.name;
                vet_started(
                    c.id(),
                    S3D_UID,
                    bind_cap,
                    |pid| std::fs::read_to_string(format!("/proc/{pid}/status")),
                    |pid, why| {
                        initwarn!("{name}: {why}: killed");
                        if let Err(e) = super::sys::kill(pid as i32, Signal::KILL) {
                            initwarn!("{name}: SIGKILL: {e}");
                        }
                    },
                );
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
                self.crashes.record(Secs::new(super::liveness::mono()));
                // a failed spawn is tried again after the backoff, as a crash is
                self.restart_at = Some(Instant::now() + self.backoff());
                false
            }
        }
    }

    /// The liveness probe found the child hung: SIGKILL; the reaper sees the exit and restarts it.
    pub fn kill_hung(&mut self) {
        if let Some(c) = self.child.as_ref() {
            match super::sys::kill(c.id() as i32, Signal::KILL) {
                // its exit is a start that hung, whatever the signal looks like to the reaper
                Ok(()) => self.hung_kill = true,
                Err(e) => initwarn!("{}: SIGKILL: {e}", self.name),
            }
        }
    }

    /// Called after `waitpid` reaped `pid`. If it was this child, schedules the restart after the
    /// backoff (2 s, 4 s, ... up to 60 s; the count starts again after a run of over 10 minutes).
    /// Returns whether it was this child.
    pub fn on_child_exit(&mut self, pid: i32, status: WaitStatus) -> bool {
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
        let exit = status.exit_status();
        let at = Secs::new(super::liveness::mono());
        let counted = self.crashes.record_exit(at, exit);
        // killed by init for hanging: one more hung start (an exit 70 was recorded as one above)
        if std::mem::take(&mut self.hung_kill) && exit != Some(crate::contract::exit::EX_SOFTWARE) {
            self.crashes.record_hang(at);
        }
        let code = match status.exit_status() {
            Some(c) => format!("exit {c}"),
            // waitpid runs without WUNTRACED, so a child that did not exit was killed by a signal.
            None => format!("signal {}", status.terminating_signal().unwrap_or(0)),
        };
        let wait = self.backoff();
        self.restart_at = Some(Instant::now() + wait);
        let restart = format!(
            "{} {code}; restart {} in {} s",
            self.name,
            self.failures,
            wait.as_secs()
        );
        // an exit of the environment or the configuration, or a clean one, is restarted with the
        // backoff and never a step toward the rollback of the release (REVIEW28 B5-4); it is told
        // after the restart line, which is what the status keeps
        let words = if !counted && self.name == roles::S3D {
            exit_words(
                self.name,
                &code,
                exit,
                &restart,
                &mut self.environment_told,
                Instant::now(),
            )
        } else {
            vec![(restart, true)]
        };
        for (text, to_log) in words {
            if to_log {
                initwarn!("{text}");
            } else {
                super::status::note_error(&text);
            }
        }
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

    /// SIGTERM, then up to `grace` for the drain, then SIGKILL and at most 10 s more.
    pub fn stop(&mut self, grace: Duration) {
        self.restart_at = None;
        let Some(mut c) = self.child.take() else {
            return;
        };
        super::panic::set_child(self.slot, None);
        if let Err(e) = super::sys::kill(c.id() as i32, Signal::TERM) {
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

    /// A `/proc/<pid>/status` with the credentials given (the other lines as Linux prints them).
    fn status(uid: u32, gid: u32, groups: &str, nnp: &str, eff: &str) -> String {
        format!(
            "Name:\tazinit\nUmask:\t0022\nState:\tS (sleeping)\nTgid:\t812\nPid:\t812\nPPid:\t1\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nGid:\t{gid}\t{gid}\t{gid}\t{gid}\nFDSize:\t64\nGroups:\t{groups}\nCapInh:\t{eff}\nCapPrm:\t{eff}\nCapEff:\t{eff}\nCapBnd:\t000001ffffffffff\nCapAmb:\t{eff}\nNoNewPrivs:\t{nnp}\nSeccomp:\t0\n"
        )
    }

    /// TESTREVIEW27 supervisor.rs:262 (P3): the supervisor's own branch after a spawn ran in no
    /// test. The status of the pid it started is read, and a root child is killed - that pid; a
    /// status that does not parse (or does not read) is killed too, never left serving; a child
    /// dropped as meant serves; one gone already is left to the reaper.
    #[test]
    fn a_child_started_with_a_privilege_is_killed() {
        use std::cell::RefCell;
        let run = |answer: std::io::Result<String>| {
            let asked = RefCell::new(None);
            let killed = RefCell::new(None);
            let verdict = vet_started(
                4242,
                S3D_UID,
                true,
                |pid| {
                    *asked.borrow_mut() = Some(pid);
                    answer
                },
                |pid, why| *killed.borrow_mut() = Some((pid, why.to_string())),
            );
            assert_eq!(asked.into_inner(), Some(4242), "the started pid's status");
            (verdict, killed.into_inner())
        };
        let (v, killed) = run(Ok(status(0, 0, "", "0", "000001ffffffffff")));
        assert!(
            matches!(&v, Started::Killed(why) if why.contains("uids")),
            "{v:?}"
        );
        assert_eq!(killed.map(|k| k.0), Some(4242), "that pid is killed");
        let (v, killed) = run(Ok(status(1000, 1000, "", "1", "0000000000000400")));
        assert_eq!(v, Started::Serves);
        assert_eq!(killed, None);
        let (v, killed) = run(Ok("Name:\ts3d\nUid:\tgarbled\n".into()));
        assert!(matches!(v, Started::Killed(_)), "unparsable: {v:?}");
        assert_eq!(killed.map(|k| k.0), Some(4242));
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let (v, killed) = run(Err(denied));
        assert!(matches!(v, Started::Killed(_)), "unreadable: {v:?}");
        assert!(killed.is_some());
        let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
        let (v, killed) = run(Err(gone));
        assert_eq!(v, Started::Gone);
        assert_eq!(killed, None);
    }

    /// TESTREVIEW27 (sys_raw.rs:719): what init checks of every child it starts. s3d dropped as
    /// meant (uid and gid 1000, no groups, no-new-privileges, at most CAP_NET_BIND_SERVICE) passes;
    /// root, a gid of 0, a supplementary group, no-new-privileges unset, or any other capability
    /// is named, and init kills that child.
    #[test]
    fn a_child_that_kept_a_privilege_is_named() {
        let ok = proc_creds(&status(1000, 1000, "", "1", "0000000000000400")).unwrap();
        assert_eq!(ok.uids, vec![1000; 4]);
        assert_eq!(ok.cap_eff, 0x400);
        assert_eq!(privilege_problem(&ok, S3D_UID, true), None);
        let none = proc_creds(&status(1000, 1000, "", "1", "0000000000000000")).unwrap();
        assert_eq!(privilege_problem(&none, S3D_UID, false), None);
        assert!(
            privilege_problem(&ok, S3D_UID, false).is_some(),
            "logship keeps no capability at all"
        );
        for (text, what) in [
            (status(0, 0, "", "1", "0000000000000000"), "uids"),
            (status(1000, 0, "", "1", "0000000000000000"), "gids"),
            (status(1000, 1000, "0 6", "1", "0000000000000400"), "groups"),
            (
                status(1000, 1000, "", "0", "0000000000000400"),
                "no-new-privileges",
            ),
            (
                status(1000, 1000, "", "1", "0000000000000401"),
                "capabilities",
            ),
            (
                status(1000, 1000, "", "1", "000001ffffffffff"),
                "capabilities",
            ),
        ] {
            let c = proc_creds(&text).expect("reads");
            let why = privilege_problem(&c, S3D_UID, true).unwrap_or_default();
            assert!(why.contains(what), "{what}: {why:?}");
        }
        // a mixed uid (a saved uid of 0 kept) counts too
        let mixed = status(1000, 1000, "", "1", "0")
            .replace("Uid:\t1000\t1000\t1000\t1000", "Uid:\t1000\t1000\t0\t1000");
        let c = proc_creds(&mixed).unwrap();
        assert!(privilege_problem(&c, S3D_UID, true).is_some());
        // this process's own status reads (the kernel's format, not only the one above)
        let own = std::fs::read_to_string("/proc/self/status").unwrap();
        assert!(proc_creds(&own).is_some(), "{own}");
        assert_eq!(proc_creds("Name:\tx\n"), None);
    }

    /// TESTREVIEW27 (sys_raw.rs:719): a child started the way init starts s3d really runs
    /// unprivileged. Needs root (the drop is a setuid): `cargo test -- --ignored` in the VM.
    #[test]
    #[ignore = "needs root: run in the VM with --ignored"]
    fn a_child_started_as_s3d_runs_unprivileged() {
        let mut cmd = Command::new("/bin/cat");
        cmd.arg("/proc/self/status").stdout(Stdio::piped());
        crate::util::sys_raw::drop_privileges_at_exec(&mut cmd, S3D_UID, true);
        let out = cmd.output().expect("runs");
        let creds = proc_creds(&String::from_utf8_lossy(&out.stdout)).expect("reads");
        assert_eq!(privilege_problem(&creds, S3D_UID, true), None, "{creds:?}");
    }

    /// X-DELTA-NODE-INIT-14: `say_environment_exit` noted the explanation of an exit 75/78 and the
    /// restart line followed it - and every warning is the boot status' last error, so the status
    /// ended with "s3d exit 75; restart 3 in 8 s" and no word of why. The words `on_child_exit` tells
    /// are in the order they are told: the restart line first, the explanation last, to the status at
    /// every exit and to the log once per [`ENVIRONMENT_TOLD_EVERY`]; a crash of the release has the
    /// restart line alone; and an exit 78 says that node.toml is wrong, where 75 says the environment.
    #[test]
    fn x_delta_node_init_14_the_explanation_of_an_environment_exit_is_told_last() {
        let restart = "s3d exit 75; restart 3 in 8 s";
        let mut told = None;
        // (moments are built forward from now: an Instant is never taken back in time, which a
        // machine that booted a few minutes ago cannot do)
        let t0 = Instant::now();
        let words = exit_words("s3d", "exit 75", Some(75), restart, &mut told, t0);
        assert_eq!(words.len(), 2, "{words:?}");
        assert_eq!(words[0], (restart.to_string(), true));
        assert!(
            words[1].0.starts_with("s3d-environment-exit: s3d exit 75:")
                && words[1].0.contains("the environment is not ready"),
            "{words:?}"
        );
        assert!(words[1].1, "the first one is logged too");
        // the next exit within the time: the status still ends with the explanation, the log does not
        let soon = t0 + Duration::from_secs(5);
        let again = exit_words("s3d", "exit 75", Some(75), restart, &mut told, soon);
        assert_eq!(again.len(), 2);
        assert_eq!(again[1].0, words[1].0);
        assert!(!again[1].1, "logged once per ENVIRONMENT_TOLD_EVERY");
        // after the time it is logged again
        let later = t0 + ENVIRONMENT_TOLD_EVERY + Duration::from_secs(1);
        assert!(exit_words("s3d", "exit 75", Some(75), restart, &mut told, later)[1].1);
        // 78 is the configuration's
        let config = exit_words("s3d", "exit 78", Some(78), restart, &mut None, t0);
        assert!(config[1].0.contains("its node.toml is wrong"), "{config:?}");
        // the release's crashes and a clean exit say the restart line only
        for exit in [Some(1), Some(70), None, Some(0)] {
            let words = exit_words("s3d", "exit", exit, restart, &mut None, t0);
            assert_eq!(words, [(restart.to_string(), true)], "{exit:?}");
        }
    }

    /// Reaps `child` (the test's own wait, so the status is the kernel's) and hands its exit to the
    /// supervisor the way the main loop does.
    fn exits(s: &mut Supervisor, child: std::process::Child) {
        let pid = child.id() as i32;
        s.child = Some(child);
        let status = rustix::process::waitpid(
            rustix::process::Pid::from_raw(pid),
            rustix::process::WaitOptions::empty(),
        )
        .unwrap()
        .expect("the child ended")
        .1;
        assert!(s.on_child_exit(pid, status), "it was the supervised child");
    }

    /// REVIEW28 X-DELTA-NODE-DATA-5, through the supervisor's own exit handling and the question the
    /// main loop asks of it: a start that hangs ends with exit 70 after its budget, 20 minutes, so
    /// the failures never sit five in ten minutes and the rollback of a release that hangs was
    /// gone. Each exit 70 is a hung start now, and so is a child init's liveness probe killed
    /// (`kill_hung`): three of them are a crash loop (`rollback_due`) while the failed-start count is
    /// still three, under the old rule's five. A SIGKILL that was not init's (the OOM killer) is a
    /// failed start and no hung one.
    #[test]
    fn x_delta_node_data_5_exit_70_and_a_liveness_kill_are_hung_starts_and_three_roll_back() {
        let now = || Secs::new(super::super::liveness::mono());
        let mut s = Supervisor::s3d("/run/azlin/node.toml", &[]);
        for _ in 0..3 {
            let child = Command::new("/bin/sh")
                .args(["-c", "exit 70"])
                .spawn()
                .unwrap();
            exits(&mut s, child);
        }
        assert_eq!(s.crashes.hang_count(now()), 3);
        assert_eq!(
            s.crashes.count(now()),
            3,
            "three failed starts: under the old rule's five"
        );
        assert_eq!(
            s.crashes.rollback_due(now()),
            Some(crate::contract::exit::RollbackWhy::Hangs(3))
        );
        // a child init killed for hanging
        let mut k = Supervisor::s3d("/run/azlin/node.toml", &[]);
        for _ in 0..3 {
            let child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
            k.child = Some(child);
            k.kill_hung();
            let child = k.child.take().expect("still ours");
            exits(&mut k, child);
        }
        assert_eq!(
            k.crashes.hang_count(now()),
            3,
            "three kills of a hung start"
        );
        assert_eq!(
            k.crashes.rollback_due(now()),
            Some(crate::contract::exit::RollbackWhy::Hangs(3))
        );
        // a SIGKILL that was not init's: a failed start, not a hung one
        let mut oom = Supervisor::s3d("/run/azlin/node.toml", &[]);
        for _ in 0..3 {
            let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
            child.kill().unwrap();
            exits(&mut oom, child);
        }
        assert_eq!(oom.crashes.hang_count(now()), 0);
        assert_eq!(oom.crashes.count(now()), 3);
        assert_eq!(oom.crashes.rollback_due(now()), None);
        // an exit of the environment is neither
        let mut env = Supervisor::s3d("/run/azlin/node.toml", &[]);
        for _ in 0..3 {
            let child = Command::new("/bin/sh")
                .args(["-c", "exit 75"])
                .spawn()
                .unwrap();
            exits(&mut env, child);
        }
        assert_eq!(env.crashes.rollback_due(now()), None);
    }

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
            assert_eq!(
                s.crashes.count(Secs::new(super::super::liveness::mono())),
                1
            );
        }
    }
}
