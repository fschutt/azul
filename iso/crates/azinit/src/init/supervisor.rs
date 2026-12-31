//! Starts and watches init's children. Each is this same binary in another role, with a user of its own:
//!
//! - `s3d` (uid 1000), the S3 server and the store.
//! - `logship` (uid 1001), which ships the log ring and the boot status to its database.
//! - `door` (uid 1002), which reads what strangers send over `azlin/1` and hands each question to the store.
//! - `rows` (uid 1004), which asks the control database for the store and has the token for it.
//! - `copy` (uid 1005), which copies for the store to another provider and has the password for it.
//! - `keys` (uid 1003), which has the secret keys of the server, and signs with them for the store and the door.
//!
//! Which of `door`, `rows` and `copy` there are says node.toml ([`super::children`]).
//!
//! A child begins with nothing: no capability, an empty environment, its own part of node.toml on
//! standard input, and a line to init on handle 3. It closes its locks ([`super::locks`]) and says so on
//! the line. init looks at it from outside ([`vet_started`]) and only then sends it the sockets that it
//! opened for it, and its ends of the lines to
//! the other children ([`super::between_programs`]). A child that says nothing within [`LOCKS_LIMIT`] is ended.
//!
//! A child that exits is restarted after a backoff. Its stdout and stderr are pipes that init reads
//! into the log ring. On shutdown a child gets SIGTERM, a grace period, then SIGKILL, and init
//! waits only a bounded time, so a child stuck in the kernel cannot hold up the shutdown.

use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustix::fs::{fcntl_setfl, OFlags};
use rustix::process::{Signal, WaitStatus};

use azlin_proto::node_toml::{NativeToml, NodeToml};
use azlin_proto::units::Secs;
use azlin_proto::Secret;

use super::between_programs::{lines_of, Between};
use super::ring::Source;
use crate::contract::exit::ExitClass;
use crate::contract::roles;
use crate::contract::started::{
    settings_text, DoorSettings, Handed, LineName, Settings, Side, StoreSettings, LOCKED,
    SETTINGS_MAX,
};
use crate::s3d::keyholder::program::KeysSettings;
use crate::s3d::node_rows::RowsSettings;
use crate::s3d::offsite::program::CopySettings;
use crate::util::sys_raw::RunAs;
use crate::{initlog, initwarn};

/// The user (and group) of the store.
pub const S3D_UID: u32 = 1000;
/// The user (and group) of the log shipper. It is another one than the store's, so that neither can
/// read the files, the memory or the settings of the other.
pub const LOGSHIP_UID: u32 = 1001;
/// The user (and group) of the door for `azlin/1`.
pub const DOOR_UID: u32 = 1002;
/// The user (and group) of the program with the secret keys. Its folders on the disks belong to it, and no other user enters them.
pub const KEYS_UID: u32 = 1003;
/// The user (and group) of the program that asks the control database.
pub const ROWS_UID: u32 = 1004;
/// The user (and group) of the program that copies to another provider.
pub const COPY_UID: u32 = 1005;

/// How long a child has to close its locks. It takes milliseconds; a machine that is short of memory
/// takes longer.
const LOCKS_LIMIT: Duration = Duration::from_secs(10);

/// `Seccomp` in `/proc/<pid>/status`: a filter stands.
const FILTERED: u32 = 2;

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
    /// `Seccomp`: 2 with a filter; none from a kernel that has none.
    pub seccomp: Option<u32>,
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
        seccomp: field("Seccomp").and_then(|v| v.parse().ok()),
    })
}

/// Why `c` is not a child as init means it: the user `who` with the group of the same number and no
/// other, no-new-privileges, no capability, and a filter of system calls. It is what the split rests on:
/// a program that faces the internet has none of init's rights (TESTREVIEW27 sys_raw.rs:719). Landlock
/// is not in the kernel's status; the program tries that lock itself.
pub fn privilege_problem(c: &ProcCreds, who: RunAs) -> Option<String> {
    match who {
        RunAs::User(uid) => {
            if c.uids.iter().any(|u| *u != uid) {
                return Some(format!("uids {:?}, not {uid}", c.uids));
            }
            if c.gids.iter().any(|g| *g != uid) {
                return Some(format!("gids {:?}, not {uid}", c.gids));
            }
            if !c.groups.is_empty() {
                return Some(format!("supplementary groups {:?}", c.groups));
            }
        }
        RunAs::WhoStartsIt => {}
    }
    if c.no_new_privs != Some(true) {
        return Some("no-new-privileges is not set".into());
    }
    if c.seccomp != Some(FILTERED) {
        return Some(format!("no filter of system calls ({:?})", c.seccomp));
    }
    for (name, m) in [
        ("effective", c.cap_eff),
        ("permitted", c.cap_prm),
        ("ambient", c.cap_amb.unwrap_or(0)),
    ] {
        if m != 0 {
            return Some(format!("{name} capabilities {m:#x}"));
        }
    }
    None
}

/// What init does with a child that says its locks are closed ([`vet_started`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Vetted {
    /// It is as meant: it gets its sockets.
    Serves,
    /// Gone before its status was read (no status file): the reaper sees its exit.
    Gone,
    /// Killed, and why.
    Killed(String),
}

/// The look at the child `pid` after it said that its locks are closed: its `/proc/<pid>/status`
/// (`read`) must show it as init meant it ([`privilege_problem`]). A child that is not is killed through
/// `kill` - that pid, the one read. So is one whose status reads but does not parse: credentials
/// that cannot be checked are not left serving (decided TESTFIX28: it only warned before, and the
/// child served unchecked). A status that is not there is a child already gone.
pub fn vet_started(
    pid: u32,
    who: RunAs,
    read: impl FnOnce(u32) -> std::io::Result<String>,
    kill: impl FnOnce(u32, &str),
) -> Vetted {
    let why = match read(pid) {
        Ok(text) => match proc_creds(&text) {
            Some(creds) => match privilege_problem(&creds, who) {
                Some(why) => format!("it is not locked as it must be ({why})"),
                None => return Vetted::Serves,
            },
            None => "its /proc status does not read: its credentials cannot be checked".to_string(),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vetted::Gone,
        Err(e) => format!("its /proc status: {e}: its credentials cannot be checked"),
    };
    kill(pid, &why);
    Vetted::Killed(why)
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

/// Which program a supervisor runs.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Program {
    Store,
    Logs,
    Beside(Beside),
}

/// A program that takes work off the store. Each has the other end of a line of the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Beside {
    /// The door for `azlin/1`.
    Door,
    /// Asks the control database.
    Rows,
    /// Copies to another provider.
    Copy,
    /// Has the secret keys of the server.
    Keys,
}

impl Beside {
    /// The one at the other end of this line of the store. The line `proofs` is none of the store's, and the door asks there.
    #[must_use]
    pub fn at(line: LineName) -> Beside {
        match line {
            LineName::Connections | LineName::Proofs => Beside::Door,
            LineName::Rows => Beside::Rows,
            LineName::Copies => Beside::Copy,
            LineName::Keys => Beside::Keys,
        }
    }
}

impl Program {
    /// The word it is started with (`roles`). It is its whole command line.
    fn role(&self) -> &'static str {
        match self {
            Program::Store => roles::S3D,
            Program::Logs => roles::LOGSHIP,
            Program::Beside(Beside::Door) => roles::DOOR,
            Program::Beside(Beside::Rows) => roles::ROWS,
            Program::Beside(Beside::Copy) => roles::COPY,
            Program::Beside(Beside::Keys) => roles::KEYS,
        }
    }

    /// `oom_score_adj` of the kernel: the higher, the sooner the program is ended when the memory of the server runs out. The store goes last: it
    /// has what the customers are writing at this moment. The door goes first: how much it holds is up to strangers, and its clients ask again. The
    /// program with the keys holds little, and without it the store and the door wait.
    fn goes_before_the_store(&self) -> u32 {
        match self {
            Program::Store => 0,
            Program::Beside(Beside::Keys) => 100,
            Program::Beside(Beside::Door) => 600,
            Program::Logs | Program::Beside(Beside::Rows | Beside::Copy) => 300,
        }
    }
}

/// What a child that starts now is told, and what init opens for it after that.
struct Given {
    /// What stands on its standard input.
    settings: Vec<u8>,
    /// The part of the settings with which the child has to start again when node.toml has another value ([`Supervisor::renew`]).
    lasting: Vec<u8>,
    /// The port of the door.
    native: Option<NativeToml>,
    lines: Vec<(LineName, Side)>,
}

impl Given {
    fn of<S: Settings>(settings: &S) -> Result<Given, String> {
        let text = settings_text(settings)?;
        Ok(Given {
            lasting: text.clone(),
            settings: text,
            native: None,
            lines: settings.lines(),
        })
    }

    fn open(&self, between: &Between) -> Result<Handed, String> {
        let native = match &self.native {
            None => Vec::new(),
            Some(native) => crate::util::native_sockets::open(native)
                .map_err(|e| format!("UDP port {} of [native]: {e}", native.port))?,
        };
        let lines = between
            .ends(&self.lines)
            .map_err(|e| format!("its lines to the other programs: {e}"))?;
        Ok(Handed { native, lines })
    }
}

/// How far the child is.
#[derive(Debug)]
enum Stage {
    /// None runs, or init has ended it and waits for its exit.
    Down,
    /// It closes its locks. It has read nothing from outside, and the sockets for it wait here.
    Locking {
        line: UnixStream,
        since: Instant,
        sockets: Handed,
    },
    /// Its locks are closed, init has looked at it, and it has its sockets. The line stays open for as
    /// long as it runs.
    Runs { _line: UnixStream },
}

/// Why a child was not started.
enum NotStarted {
    /// node.toml does not read, or a port is not free: the next try may work, and no other release
    /// would do better.
    NotReady(String),
    /// The program itself.
    Program(String),
}

/// What a child said on its line.
#[derive(Debug, PartialEq, Eq)]
enum Heard {
    Nothing,
    Locked,
    /// It closed the line: it ended, and its exit code says why.
    Ended,
    Else(String),
}

fn heard(line: &UnixStream) -> Heard {
    let mut text = [0u8; 64];
    match (&*line).read(&mut text) {
        Ok(0) => Heard::Ended,
        Ok(n) => match text.get(..n) {
            Some(said) if said == LOCKED.as_bytes() => Heard::Locked,
            said => Heard::Else(String::from_utf8_lossy(said.unwrap_or_default()).into_owned()),
        },
        Err(e) => match e.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted => Heard::Nothing,
            std::io::ErrorKind::ConnectionReset => Heard::Ended,
            _ => Heard::Else(e.to_string()),
        },
    }
}

/// A pipe that already holds `settings` and is closed for writing: the child reads them to the end, and
/// they stand in no file. init never waits here: what does not fit is an error.
fn pipe_with(settings: &[u8]) -> std::io::Result<OwnedFd> {
    let (read, write) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
    rustix::pipe::fcntl_setpipe_size(&write, SETTINGS_MAX)?;
    fcntl_setfl(&write, OFlags::NONBLOCK)?;
    std::fs::File::from(write).write_all(settings)?;
    Ok(read)
}

/// What comes when a child has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterThis {
    TheNext,
    /// No other one: node.toml does not ask for this program any more.
    Nobody,
}

/// One supervised child: how to start it, and its restart state.
pub struct Supervisor {
    /// The word of its program (`roles`), for log lines and thread names.
    pub name: &'static str,
    /// The ring source the child's output lines get.
    source: Source,
    /// The panic hook's slot for this child's pid (`panic.rs`).
    slot: usize,
    /// This binary's path. The child is the same binary in another role.
    exe: PathBuf,
    program: Program,
    run_as: RunAs,
    /// init's copy of node.toml. Each start gives the child its part of what stands there now.
    node_toml: PathBuf,
    /// The data disks that are mounted now. The store works on them, and the program with the keys has a folder on some.
    data_dirs: Vec<String>,
    /// init's ends of the lines between the children.
    between: Arc<Between>,
    /// The settings of the running child, without those that may change while it runs ([`Given::lasting`]).
    given: Vec<u8>,
    /// The lines of the child that was started last.
    lines: Vec<LineName>,
    /// The running child. None while it is down.
    pub child: Option<Child>,
    stage: Stage,
    /// init ends the running child because its settings changed ([`Supervisor::renew`]).
    renewing: bool,
    /// Whether another child comes after this one.
    after: AfterThis,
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
    fn new(
        source: Source,
        slot: usize,
        program: Program,
        run_as: RunAs,
        node_toml: &str,
        between: &Arc<Between>,
    ) -> Supervisor {
        Supervisor {
            name: program.role(),
            source,
            slot,
            exe: std::env::current_exe().unwrap_or_else(|_| "/init".into()),
            program,
            run_as,
            node_toml: node_toml.into(),
            data_dirs: Vec::new(),
            between: Arc::clone(between),
            given: Vec::new(),
            lines: Vec::new(),
            child: None,
            stage: Stage::Down,
            renewing: false,
            after: AfterThis::TheNext,
            failures: 0,
            last_start: Instant::now(),
            restart_at: None,
            crashes: CrashWindow::default(),
            hung_kill: false,
            environment_told: None,
            started: Default::default(),
        }
    }

    /// The store of the node whose node.toml lies at `node_toml` (init's copy), with the data disks
    /// mounted now. `between`: init's ends of the lines to the programs beside it.
    pub fn s3d(node_toml: &str, data_dirs: &[String], between: &Arc<Between>) -> Supervisor {
        let store = Supervisor::new(
            Source::S3d,
            super::panic::S3D,
            Program::Store,
            RunAs::User(S3D_UID),
            node_toml,
            between,
        );
        Supervisor {
            data_dirs: data_dirs.to_vec(),
            ..store
        }
    }

    pub fn logship(node_toml: &str) -> Supervisor {
        Supervisor::new(
            Source::Logship,
            super::panic::LOGSHIP,
            Program::Logs,
            RunAs::User(LOGSHIP_UID),
            node_toml,
            // it works with no other program
            &Arc::default(),
        )
    }

    /// The program `which` beside the store that has the other ends of `between`.
    pub fn beside(which: Beside, node_toml: &str, between: &Arc<Between>) -> Supervisor {
        let (source, slot, user) = match which {
            Beside::Door => (Source::Door, super::panic::DOOR, DOOR_UID),
            Beside::Rows => (Source::Rows, super::panic::ROWS, ROWS_UID),
            Beside::Copy => (Source::Copy, super::panic::COPY, COPY_UID),
            Beside::Keys => (Source::Keys, super::panic::KEYS, KEYS_UID),
        };
        let program = Program::Beside(which);
        Supervisor::new(source, slot, program, RunAs::User(user), node_toml, between)
    }

    /// Which program beside the store this is. None: the store or the log shipper.
    pub fn is_beside(&self) -> Option<Beside> {
        match self.program {
            Program::Beside(which) => Some(which),
            Program::Store | Program::Logs => None,
        }
    }

    /// The lines of the child that was started last. Empty before the first start.
    pub fn lines(&self) -> &[LineName] {
        &self.lines
    }

    /// The same with the program `exe`, for a test. Only root can start a program as another user: a test
    /// that is not root runs it as its own.
    #[must_use]
    pub fn for_a_test(self, exe: impl Into<PathBuf>) -> Supervisor {
        let run_as = if rustix::process::getuid().is_root() {
            self.run_as
        } else {
            RunAs::WhoStartsIt
        };
        Supervisor {
            exe: exe.into(),
            run_as,
            ..self
        }
    }

    /// The disks mounted since boot: the next start gets them.
    pub fn set_data_dirs(&mut self, now: &[String]) {
        self.data_dirs = now.to_vec();
    }

    pub fn data_dirs(&self) -> &[String] {
        &self.data_dirs
    }

    /// What a child that starts now is given: its settings, and the sockets and lines it asks for.
    ///
    /// # Errors
    /// node.toml does not read, a value for this program is missing, or a port is not free.
    #[cfg(test)]
    pub(crate) fn given_now(&self) -> Result<(Vec<u8>, Handed), String> {
        let given = self.given()?;
        let handed = given.open(&self.between)?;
        Ok((given.settings, handed))
    }

    /// What node.toml says now for this program.
    fn given(&self) -> Result<Given, String> {
        let at = self.node_toml.display();
        let text = crate::util::safe_fs::read_regular_string(
            &self.node_toml,
            crate::contract::files::NODE_TOML_MAX,
        )
        .map_err(|e| format!("{at}: {e}"))?;
        let parsed = || NodeToml::parse(&text).map_err(|e| format!("{at}: {e}"));
        match &self.program {
            Program::Store => {
                let node = parsed()?;
                Given::of(&StoreSettings::of(&node, &self.data_dirs).with(&lines_of(&node)))
            }
            Program::Logs => {
                let settings = super::logship::settings_of(&text)
                    .ok_or_else(|| format!("{at} has no node id or no token for the log"))?;
                Given::of(&settings)
            }
            Program::Beside(Beside::Door) => {
                let node = parsed()?;
                let memory = crate::s3d::memory::budget::mem_total().map_err(|e| e.to_string())?;
                let native = node
                    .native
                    .clone()
                    .ok_or_else(|| format!("{at} has no [native] any more"))?;
                let settings = DoorSettings {
                    node_id: node.node_id,
                    memory: memory.get(),
                };
                Ok(Given {
                    native: Some(native),
                    ..Given::of(&settings)?
                })
            }
            Program::Beside(Beside::Rows) => {
                let settings = RowsSettings::of(&parsed()?);
                // The store hands a new token to the running program itself, before it stands in node.toml. A start for it would cut off the
                // questions that wait for an answer.
                let lasting = settings_text(&RowsSettings {
                    token: Secret::new(String::new()),
                    ..settings.clone()
                })?;
                Ok(Given {
                    lasting,
                    ..Given::of(&settings)?
                })
            }
            Program::Beside(Beside::Copy) => {
                let settings = CopySettings::of(&parsed()?)
                    .ok_or_else(|| format!("{at} has no [offsite] url any more"))?;
                Given::of(&settings)
            }
            Program::Beside(Beside::Keys) => {
                let node = parsed()?;
                let folders =
                    super::data_disk::keys_folders(&self.data_dirs, self.run_as, node.node_id);
                if folders.is_empty() {
                    return Err("no disk is mounted on which it can have a folder".into());
                }
                let settings = KeysSettings::of(&node, folders);
                // a disk that comes later is there for the next start, and is no reason for one
                let lasting = settings_text(&KeysSettings {
                    folders: Vec::new(),
                    ..settings.clone()
                })?;
                Ok(Given {
                    lasting,
                    ..Given::of(&settings)?
                })
            }
        }
    }

    /// Starts the child and says whether it did. A start that failed is tried again after the backoff.
    /// The child serves when [`Supervisor::look`] has heard from it.
    pub fn start(&mut self) -> bool {
        let why = match self.spawn() {
            Ok(()) => return true,
            Err(NotStarted::NotReady(why)) => why,
            Err(NotStarted::Program(why)) => {
                self.crashes.record(Secs::new(super::liveness::mono()));
                why
            }
        };
        self.failures = self.failures.saturating_add(1);
        let wait = self.backoff();
        self.restart_at = Some(Instant::now() + wait);
        initwarn!(
            "{} not started: {why}; next try in {} s",
            self.name,
            wait.as_secs()
        );
        false
    }

    fn spawn(&mut self) -> Result<(), NotStarted> {
        let given = self.given().map_err(NotStarted::NotReady)?;
        let sockets = given.open(&self.between).map_err(NotStarted::NotReady)?;
        let own =
            |e: std::io::Error| NotStarted::NotReady(format!("its settings and its line: {e}"));
        let input = pipe_with(&given.settings).map_err(own)?;
        let (line, theirs) = UnixStream::pair().map_err(own)?;
        line.set_nonblocking(true).map_err(own)?;
        // The kernel hands unknown command line parameters to init as environment variables, so the
        // child gets none at all.
        let mut cmd = Command::new(&self.exe);
        cmd.arg(self.program.role())
            .env_clear()
            .stdin(Stdio::from(input))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        crate::util::sys_raw::begin_with(&mut cmd, self.run_as, theirs.into());
        let mut c = cmd
            .spawn()
            .map_err(|e| NotStarted::Program(format!("spawn: {e}")))?;
        // the child's end of the line: with it open here, the end of the child would not be heard
        drop(cmd);
        initlog!("{} started (pid {})", self.name, c.id());
        if let Some(out) = c.stdout.take() {
            super::log::forward(self.source, self.name, out);
        }
        if let Some(err) = c.stderr.take() {
            super::log::forward(self.source, self.name, err);
        }
        super::panic::set_child(self.slot, Some(c.id()));
        let adj = self.program.goes_before_the_store();
        if let Err(e) = std::fs::write(
            format!("/proc/{}/oom_score_adj", c.id()),
            format!("{adj}\n"),
        ) {
            initwarn!("{}: oom_score_adj: {e}", self.name);
        }
        self.child = Some(c);
        self.lines = sockets.lines.names();
        self.given = given.lasting;
        self.last_start = Instant::now();
        self.stage = Stage::Locking {
            line,
            since: self.last_start,
            sockets,
        };
        self.restart_at = None;
        self.started.store(
            super::liveness::mono().saturating_add(1),
            std::sync::atomic::Ordering::Relaxed,
        );
        Ok(())
    }

    /// Whether the child is closing its locks: the main loop then comes back soon ([`Supervisor::look`]).
    pub fn is_locking(&self) -> bool {
        matches!(self.stage, Stage::Locking { .. })
    }

    /// Whether the child has its sockets and serves.
    pub fn is_serving(&self) -> bool {
        matches!(self.stage, Stage::Runs { .. })
    }

    /// Listens for the child's word that its locks are closed, looks at it from outside, and sends it its
    /// sockets. It never waits. The main loop calls it at each pass.
    pub fn look(&mut self) {
        let Some(pid) = self.child.as_ref().map(Child::id) else {
            return;
        };
        let (line, since, sockets) = match std::mem::replace(&mut self.stage, Stage::Down) {
            Stage::Locking {
                line,
                since,
                sockets,
            } => (line, since, sockets),
            other => {
                self.stage = other;
                return;
            }
        };
        let name = self.name;
        let kill = |pid: u32, why: &str| {
            initwarn!("{name}: {why}: killed");
            if let Err(e) = super::sys::kill(pid as i32, Signal::KILL) {
                initwarn!("{name}: SIGKILL: {e}");
            }
        };
        match heard(&line) {
            // a child that ended closes the line too, and the reaper gets its exit code soon; one that
            // goes on without the line is ended at the limit
            Heard::Nothing | Heard::Ended if since.elapsed() < LOCKS_LIMIT => {
                self.stage = Stage::Locking {
                    line,
                    since,
                    sockets,
                };
            }
            Heard::Nothing | Heard::Ended => kill(
                pid,
                &format!("its locks are not closed after {} s", LOCKS_LIMIT.as_secs()),
            ),
            Heard::Else(said) => kill(pid, &format!("it said {said:?} instead of its locks")),
            Heard::Locked => {
                let read = |pid| std::fs::read_to_string(format!("/proc/{pid}/status"));
                match vet_started(pid, self.run_as, read, kill) {
                    Vetted::Gone | Vetted::Killed(_) => {}
                    Vetted::Serves => match super::locks::send(&line, &sockets) {
                        Ok(()) => {
                            initlog!(
                                "{name}: its locks are closed after {} ms; it has {} socket(s) and the lines {:?}",
                                since.elapsed().as_millis(),
                                sockets.native.len(),
                                sockets.lines.names()
                            );
                            self.stage = Stage::Runs { _line: line };
                        }
                        Err(e) => kill(pid, &format!("its sockets could not be sent: {e}")),
                    },
                }
            }
        }
    }

    /// init wrote a new node.toml. A child has no way to it, so it ends and starts again with the new values when its part is another one.
    /// Example: the store renews the token of the control database, and the log shipper uses that one as long as node.toml has no `[logs]`.
    /// The store made the change itself, and gets the file at its next start. The programs beside it work for the store as it runs, so they
    /// go on without a change that takes them away until then.
    pub fn renew(&mut self) {
        match (&self.program, self.after) {
            (Program::Store, _) | (_, AfterThis::Nobody) => return,
            (Program::Logs | Program::Beside(_), AfterThis::TheNext) => {}
        }
        let Some(pid) = self.child.as_ref().map(Child::id) else {
            return;
        };
        match self.given() {
            Ok(given) if given.lasting == self.given => {}
            Ok(_) => {
                initlog!(
                    "{}: node.toml has other values for it: it starts again",
                    self.name
                );
                match super::sys::kill(pid as i32, Signal::TERM) {
                    Ok(()) => self.renewing = true,
                    Err(e) => initwarn!("{}: SIGTERM: {e}", self.name),
                }
            }
            Err(why) => initwarn!("{}: {why}; it goes on with the values it has", self.name),
        }
    }

    /// node.toml does not ask for this program any more: the child ends at once, and no other one comes.
    pub fn retire(&mut self) {
        self.after = AfterThis::Nobody;
        self.restart_at = None;
        let Some(c) = self.child.as_ref() else {
            return;
        };
        initlog!(
            "{}: node.toml does not ask for it any more: it ends",
            self.name
        );
        if let Err(e) = super::sys::kill(c.id() as i32, Signal::KILL) {
            initwarn!("{}: SIGKILL: {e}", self.name);
        }
    }

    pub fn is_retired(&self) -> bool {
        self.after == AfterThis::Nobody
    }

    /// Whether the program was retired and its last child is gone.
    pub fn is_gone(&self) -> bool {
        self.is_retired() && self.child.is_none()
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
        self.stage = Stage::Down;
        super::panic::set_child(self.slot, None);
        self.started.store(0, std::sync::atomic::Ordering::Relaxed);
        match self.after {
            AfterThis::Nobody => return true,
            AfterThis::TheNext => {}
        }
        if std::mem::take(&mut self.renewing) {
            self.restart_at = Some(Instant::now());
            return true;
        }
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

    /// Since when the child has its sockets and serves, counted from its start. None: it does not.
    pub fn serves_since(&self) -> Option<Instant> {
        self.is_serving().then_some(self.last_start)
    }

    /// SIGTERM, and no wait: [`Supervisor::stop`] comes later.
    pub fn ask_to_end(&self) {
        let Some(c) = self.child.as_ref() else {
            return;
        };
        if let Err(e) = super::sys::kill(c.id() as i32, Signal::TERM) {
            initwarn!("{}: SIGTERM: {e}", self.name);
        }
    }

    /// SIGTERM, then up to `grace` for the drain, then SIGKILL and at most 10 s more.
    pub fn stop(&mut self, grace: Duration) {
        self.restart_at = None;
        self.stage = Stage::Down;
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

    /// A `/proc/<pid>/status` with the credentials given and a filter of system calls (the other lines
    /// as Linux prints them).
    fn status(uid: u32, gid: u32, groups: &str, nnp: &str, eff: &str) -> String {
        format!(
            "Name:\tazinit\nUmask:\t0022\nState:\tS (sleeping)\nTgid:\t812\nPid:\t812\nPPid:\t1\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nGid:\t{gid}\t{gid}\t{gid}\t{gid}\nFDSize:\t64\nGroups:\t{groups}\nCapInh:\t{eff}\nCapPrm:\t{eff}\nCapEff:\t{eff}\nCapBnd:\t000001ffffffffff\nCapAmb:\t{eff}\nNoNewPrivs:\t{nnp}\nSeccomp:\t2\n"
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
                RunAs::User(S3D_UID),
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
            matches!(&v, Vetted::Killed(why) if why.contains("uids")),
            "{v:?}"
        );
        assert_eq!(killed.map(|k| k.0), Some(4242), "that pid is killed");
        let (v, killed) = run(Ok(status(1000, 1000, "", "1", "0000000000000000")));
        assert_eq!(v, Vetted::Serves);
        assert_eq!(killed, None);
        let (v, killed) = run(Ok("Name:\ts3d\nUid:\tgarbled\n".into()));
        assert!(matches!(v, Vetted::Killed(_)), "unparsable: {v:?}");
        assert_eq!(killed.map(|k| k.0), Some(4242));
        let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let (v, killed) = run(Err(denied));
        assert!(matches!(v, Vetted::Killed(_)), "unreadable: {v:?}");
        assert!(killed.is_some());
        let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
        let (v, killed) = run(Err(gone));
        assert_eq!(v, Vetted::Gone);
        assert_eq!(killed, None);
    }

    /// TESTREVIEW27 (sys_raw.rs:719): what init checks of every child it starts. s3d as meant (uid and
    /// gid 1000, no groups, no-new-privileges, no capability, a filter) passes; root, the log shipper's
    /// user, a gid of 0, a supplementary group, no-new-privileges unset, any capability, or no filter is
    /// named, and init kills that child.
    #[test]
    fn a_child_that_kept_a_privilege_is_named() {
        const NONE: &str = "0000000000000000";
        let store = RunAs::User(S3D_UID);
        let ok = proc_creds(&status(1000, 1000, "", "1", NONE)).unwrap();
        assert_eq!(ok.uids, vec![1000; 4]);
        assert_eq!(privilege_problem(&ok, store), None);
        assert_eq!(privilege_problem(&ok, RunAs::WhoStartsIt), None);
        let without = |text: String| text.replace("Seccomp:\t2", "Seccomp:\t0");
        for (text, what) in [
            (status(0, 0, "", "1", NONE), "uids"),
            (status(1001, 1001, "", "1", NONE), "uids"),
            (status(1000, 0, "", "1", NONE), "gids"),
            (status(1000, 1000, "0 6", "1", NONE), "groups"),
            (status(1000, 1000, "", "0", NONE), "no-new-privileges"),
            (
                status(1000, 1000, "", "1", "0000000000000400"),
                "capabilities",
            ),
            (
                status(1000, 1000, "", "1", "000001ffffffffff"),
                "capabilities",
            ),
            (without(status(1000, 1000, "", "1", NONE)), "filter"),
        ] {
            let c = proc_creds(&text).expect("reads");
            let why = privilege_problem(&c, store).unwrap_or_default();
            assert!(why.contains(what), "{what}: {why:?}");
        }
        // a mixed uid (a saved uid of 0 kept) counts too
        let mixed = status(1000, 1000, "", "1", NONE)
            .replace("Uid:\t1000\t1000\t1000\t1000", "Uid:\t1000\t1000\t0\t1000");
        let c = proc_creds(&mixed).unwrap();
        assert!(privilege_problem(&c, store).is_some());
        // this process's own status reads (the kernel's format, not only the one above)
        let own = std::fs::read_to_string("/proc/self/status").unwrap();
        assert!(proc_creds(&own).is_some(), "{own}");
        assert_eq!(proc_creds("Name:\tx\n"), None);
    }

    /// TESTREVIEW27 (sys_raw.rs:719): a child started the way init starts s3d has its user, no group and
    /// no capability, and of the handles of init only the line, as number 3. Needs root (the drop is a
    /// setuid): `cargo test -- --ignored` in the VM. (`ls` closes no filter: that half is
    /// `tests/locks.rs`.)
    #[test]
    #[ignore = "needs root: run in the VM with --ignored"]
    fn a_child_started_as_s3d_runs_unprivileged() {
        let started = |program: &str, words: &[&str]| {
            let (_line, theirs) = UnixStream::pair().unwrap();
            let mut cmd = Command::new(program);
            cmd.args(words).stdout(Stdio::piped());
            crate::util::sys_raw::begin_with(&mut cmd, RunAs::User(S3D_UID), theirs.into());
            String::from_utf8(cmd.output().expect("runs").stdout).unwrap()
        };
        let mut creds = proc_creds(&started("/bin/cat", &["/proc/self/status"])).expect("reads");
        creds.seccomp = Some(FILTERED);
        assert_eq!(
            privilege_problem(&creds, RunAs::User(S3D_UID)),
            None,
            "{creds:?}"
        );
        // 4 is the folder that `ls` reads
        let handles = started("/bin/ls", &["-1", "/proc/self/fd"]);
        assert_eq!(
            handles.split_whitespace().collect::<Vec<_>>(),
            ["0", "1", "2", "3", "4"]
        );
    }

    /// What the child says decides: only the one word counts.
    #[test]
    fn only_the_word_that_the_locks_are_closed_counts() {
        let said = |text: &[u8]| {
            let (line, theirs) = UnixStream::pair().unwrap();
            line.set_nonblocking(true).unwrap();
            assert_eq!(heard(&line), Heard::Nothing);
            (&theirs).write_all(text).unwrap();
            heard(&line)
        };
        assert_eq!(said(LOCKED.as_bytes()), Heard::Locked);
        assert_eq!(said(b"locked"), Heard::Else("locked".into()));
        assert_eq!(
            said(b"locked\nlocked\n"),
            Heard::Else("locked\nlocked\n".into())
        );
        let (line, theirs) = UnixStream::pair().unwrap();
        drop(theirs);
        assert_eq!(heard(&line), Heard::Ended);
    }

    /// The pipe takes the largest settings there are at once, and a child reads them to the end.
    #[test]
    fn the_settings_wait_in_the_pipe_for_the_child() {
        let settings = vec![b'x'; SETTINGS_MAX];
        let mut read = Vec::new();
        std::fs::File::from(pipe_with(&settings).unwrap())
            .read_to_end(&mut read)
            .unwrap();
        assert_eq!(read, settings);
        // more would make init wait for a child that is not there yet
        assert!(pipe_with(&vec![b'x'; SETTINGS_MAX * 4]).is_err());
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
        let mut s = Supervisor::s3d("/run/azlin/node.toml", &[], &Arc::default());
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
        let mut k = Supervisor::s3d("/run/azlin/node.toml", &[], &Arc::default());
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
        let mut oom = Supervisor::s3d("/run/azlin/node.toml", &[], &Arc::default());
        for _ in 0..3 {
            let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
            child.kill().unwrap();
            exits(&mut oom, child);
        }
        assert_eq!(oom.crashes.hang_count(now()), 0);
        assert_eq!(oom.crashes.count(now()), 3);
        assert_eq!(oom.crashes.rollback_due(now()), None);
        // an exit of the environment is neither
        let mut env = Supervisor::s3d("/run/azlin/node.toml", &[], &Arc::default());
        for _ in 0..3 {
            let child = Command::new("/bin/sh")
                .args(["-c", "exit 75"])
                .spawn()
                .unwrap();
            exits(&mut env, child);
        }
        assert_eq!(env.crashes.rollback_due(now()), None);
    }

    /// A program that is not there is a fault of the release and counts toward the rollback; a node.toml
    /// that is not there is none, since the release before this one could not start with it either. Both
    /// are tried again.
    #[test]
    fn a_failed_start_is_tried_again_after_the_backoff() {
        let dir = tempfile::tempdir().unwrap();
        let node_toml = dir.path().join("node.toml");
        let text = "node_id = 7\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"t\"\n";
        std::fs::write(&node_toml, text).unwrap();
        let there = node_toml.display().to_string();
        for (node_toml, counted) in [(there.as_str(), 1), ("/nonexistent/node.toml", 0)] {
            for s in [
                Supervisor::s3d(node_toml, &[], &Arc::default()),
                Supervisor::logship(node_toml),
            ] {
                let mut s = s.for_a_test("/nonexistent/azinit");
                let before = Instant::now();
                assert!(!s.start(), "no such binary or no such settings");
                assert!(s.child.is_none() && !s.is_locking());
                let due = s
                    .next_due()
                    .expect("nothing runs: the next try is scheduled");
                assert!(due >= before + s.backoff() - Duration::from_millis(50));
                let now = Secs::new(super::super::liveness::mono());
                assert_eq!(s.crashes.count(now), counted, "{node_toml}");
            }
        }
    }
}
