//! The memory of an app: how much its processes may hold, and the hard caps that the kernel keeps.
//!
//! The runner keeps the limits of a version gently. A process that holds more than `memory_mb` for ten seconds starts anew between two requests, and
//! no process is added where the site or the server has no room for it. A program that takes memory faster than anybody looks, or in a place that
//! counts for no process (a file in memory that nobody mapped), meets a cap: the kernel ends it, and nobody else.
//!
//! Every number is made in one place, [`Allowance::of`]: a cap always lies above the gentle limit it stands behind.
//!
//! The caps are control groups below the one of the service, which its unit hands to the runner (`Delegate=memory`):
//!
//! | Group | Who is in it | Its cap |
//! |---|---|---|
//! | `runner` | azrun, and the host of the sandboxes of server functions | none |
//! | `app-N` | nobody: it holds the groups of the processes of one version | [`Allowance::app_cap`] |
//! | `app-N/p-M` | one process of the app and what it starts; they end together | [`Allowance::process_cap`] |
//! | `job-N` | one job | [`Allowance::start_cap`] |
//!
//! A sandbox of a server function has no group: the limits it sets for itself hold ([`crate::sys::split::limit_memory`]). They do not count a file in
//! memory, but no file of such a process can grow at all ([`crate::sys::split::limit_files`]).

use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::Duration,
};

use azlin_sdt::sitemeta_run::RunLimits;

use crate::{child, room, sys, unit};

pub(crate) static RUNNER: &str = "runner";
static APP: &str = "app-";
static JOB: &str = "job-";

/// The MiB that a process may take at least until it has answered for the first time: the engine compiles the program inside it when no compiled one
/// is there yet. PHP took 828 MiB for that on 4 processors.
const START_MIB: u64 = 1536;

/// How often and how long the removal of a group is tried while the kernel ends its processes.
const REMOVE_TRIES: u32 = 25;
const REMOVE_WAIT: Duration = Duration::from_millis(20);

/// What an app may hold, in MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowance {
    /// A process that holds more for a while starts anew between two requests (`memory_mb`).
    pub process: u64,
    /// A process that takes more is ended.
    pub process_cap: u64,
    /// The same until the process has answered for the first time, and for a job.
    pub start_cap: u64,
    /// No process is added with which all processes of the site would hold more, and one goes when they do: `site_memory_mb`, and no more than the
    /// service gives all apps. `None` where neither is known.
    pub site: Option<u64>,
    /// When all processes of a version together take more, one of them is ended. The last tenth of what the service may take stays for the others,
    /// whatever one app does.
    pub app_cap: Option<u64>,
}

impl Allowance {
    /// `service` is what all apps together may hold before the system slows them (`MemoryHigh` of the service).
    #[must_use]
    pub fn of(limits: &RunLimits, service: Option<u64>) -> Allowance {
        let half_more = |mib: u64| mib.saturating_add(mib / 2);
        let process_cap = half_more(limits.memory_mb);
        let start_cap = process_cap.max(START_MIB);
        let site = limits.site_memory_mb.into_iter().chain(service).min();
        // One process is always possible: where the service has less than that, the limit of the service is the one that counts.
        let app_cap = site.map(|site| service.map_or(half_more(site), |service| half_more(site).min(service)).max(start_cap));
        Allowance { process: limits.memory_mb, process_cap, start_cap, site, app_cap }
    }
}

/// Whether the caps are in force on this server, and why not.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    InForce,
    /// The unit of the service is from before the caps.
    OlderUnit,
    /// A person started the runner, not the service manager.
    ByHand,
    /// The kernel has no control groups of version 2.
    NoGroups,
    /// The system does not hand the control of memory to the runner.
    NoController,
    /// The system refused a group.
    Refused,
}

impl Standing {
    pub const ALL: [Standing; 6] = [Standing::InForce, Standing::OlderUnit, Standing::ByHand, Standing::NoGroups, Standing::NoController, Standing::Refused];

    /// The word in the state of the runner.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Standing::InForce => "in-force",
            Standing::OlderUnit => "older-unit",
            Standing::ByHand => "by-hand",
            Standing::NoGroups => "no-groups",
            Standing::NoController => "no-controller",
            Standing::Refused => "refused",
        }
    }

    #[must_use]
    pub fn of_word(word: &str) -> Option<Standing> {
        Standing::ALL.into_iter().find(|standing| standing.word() == word)
    }

    /// The sentence for the log and the status.
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Standing::InForce => "in force: an app that takes too much ends alone",
            Standing::OlderUnit => "NOT in force: the service of the app runner is older than the cap: run azproxy install --runner for it once",
            Standing::ByHand => "not in force: a person started the app runner, not its service",
            Standing::NoGroups => "NOT in force: this system has no control groups of version 2",
            Standing::NoController => "NOT in force: the system does not hand the control of memory to the app runner (Delegate=memory)",
            Standing::Refused => "NOT in force: the system refused a control group to the app runner",
        }
    }
}

/// How a process ended.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// It took more than its own cap.
    OwnCap { cap_mib: u64 },
    /// All processes of the app together took more than the app may.
    AppCap { cap_mib: u64 },
    /// The memory of the server, or of the service, ran out.
    ServerMemory,
    /// By itself, or by a signal of somebody else than the kernel's guard of the memory.
    Status(ExitStatus),
    NotKnown,
}

impl End {
    /// Whether a cap of the app ended the process.
    #[must_use]
    pub const fn is_by_a_cap(self) -> bool {
        match self {
            End::OwnCap { .. } | End::AppCap { .. } => true,
            End::ServerMemory | End::Status(_) | End::NotKnown => false,
        }
    }
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            End::OwnCap { cap_mib } => write!(f, "it took more memory than its cap of {cap_mib} MiB, and the system ended it"),
            End::AppCap { cap_mib } => write!(f, "all processes of the app together took more memory than their cap of {cap_mib} MiB, and the system ended this one"),
            End::ServerMemory => f.write_str("the memory of the server ran out, and the system ended it"),
            End::Status(status) => f.write_str(&child::describe(Some(*status))),
            End::NotKnown => f.write_str(&child::describe(None)),
        }
    }
}

/// What came of putting the usual cap in the place of the one for the start.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Narrowed {
    Done,
    /// The process holds more than that now, and the lower cap would end it.
    HoldsMore,
}

/// The groups of a runner.
#[derive(Debug)]
pub struct Caps {
    /// The group of the service, or why there are no caps.
    home: Result<PathBuf, Standing>,
    /// What all apps together may hold before the system slows them, in MiB.
    service_mib: Option<u64>,
    next: AtomicU64,
}

impl Default for Caps {
    /// The one of a runner that a person started.
    fn default() -> Caps {
        Caps { home: Err(Standing::ByHand), service_mib: None, next: AtomicU64::new(0) }
    }
}

/// The value of `oom` or `oom_kill` in the text of `memory.events`.
fn count(dir: &Path, file: &str, name: &str) -> u64 {
    fs::read_to_string(dir.join(file)).ok().and_then(|text| text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.trim().parse().ok())).unwrap_or(0)
}

/// Ends what is in a group and in the ones below it, and removes them. What cannot be removed holds a process that the kernel still ends; the next
/// start of the runner finds it.
fn remove(dir: &Path) {
    // drop: a kernel before 5.14 has no such file, and the runner has ended the processes it knows by then; whoever is left keeps the group from its removal.
    let _ = OpenOptions::new().write(true).open(dir.join("cgroup.kill")).and_then(|mut kill| kill.write_all(b"1"));
    for below in fs::read_dir(dir).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())) {
        remove(&below.path());
    }
    for _ in 0..REMOVE_TRIES {
        match fs::remove_dir(dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => thread::sleep(REMOVE_WAIT),
            Ok(()) | Err(_) => return,
        }
    }
}

/// Makes a group with a cap for a process.
fn group_of_a_process(dir: PathBuf, cap_mib: u64) -> io::Result<Group> {
    fs::create_dir(&dir)?;
    let set = || -> io::Result<File> {
        fs::write(dir.join("memory.max"), (cap_mib << 20).to_string())?;
        // The helpers of a process end with it: half an app would answer nobody.
        fs::write(dir.join("memory.oom.group"), "1")?;
        // A kernel without swap has no such file.
        if dir.join("memory.swap.max").exists() {
            fs::write(dir.join("memory.swap.max"), "0")?;
        }
        File::create(dir.join("cgroup.procs"))
    };
    match set() {
        Ok(procs) => Ok(Group { dir, procs, cap_mib: AtomicU64::new(cap_mib), app: None }),
        Err(error) => {
            remove(&dir);
            Err(error)
        }
    }
}

impl Caps {
    /// Takes the group that the unit of this service hands to the runner: the runner itself goes into a group below it, because a group that holds
    /// processes hands nothing on. Groups that an earlier runner left are removed. The error is what the system said, for the log.
    pub fn take(var: &dyn Fn(&str) -> Option<String>) -> (Caps, Option<io::Error>) {
        let service_mib = room::before_it_slows();
        let without = |standing, error| (Caps { home: Err(standing), service_mib, next: AtomicU64::new(0) }, error);
        match unit::unit_of(var) {
            unit::Unit::ByHand => return without(Standing::ByHand, None),
            unit::Unit::WithoutNumber => return without(Standing::OlderUnit, None),
            unit::Unit::Number(number) if number < unit::CAPS_SINCE => return without(Standing::OlderUnit, None),
            unit::Unit::Number(_) => {}
        }
        let Some(own) = room::own_group() else { return without(Standing::NoGroups, None) };
        match prepare(&own) {
            Ok(()) => (Caps { home: Ok(own), service_mib, next: AtomicU64::new(0) }, None),
            Err((standing, error)) => without(standing, error),
        }
    }

    /// Groups in the folder `home`, for a test: no kernel looks at them.
    #[cfg(test)]
    pub(crate) fn at(home: PathBuf, service_mib: Option<u64>) -> Caps {
        Caps { home: Ok(home), service_mib, next: AtomicU64::new(0) }
    }

    pub fn standing(&self) -> Standing {
        match self.home {
            Ok(_) => Standing::InForce,
            Err(standing) => standing,
        }
    }

    /// What an app with these limits may hold on this server.
    #[must_use]
    pub fn allowance(&self, limits: &RunLimits) -> Allowance {
        Allowance::of(limits, self.service_mib)
    }

    fn number(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst)
    }

    /// The group for the processes of one version; `None` where the caps are not in force.
    ///
    /// # Errors
    ///
    /// What the system says.
    pub fn app(&self, allowance: &Allowance) -> io::Result<Option<AppGroup>> {
        let Ok(home) = &self.home else { return Ok(None) };
        let dir = home.join(format!("{APP}{}", self.number()));
        fs::create_dir(&dir)?;
        let app = AppGroup { dir, cap_mib: allowance.app_cap, next: AtomicU64::new(0) };
        if let Some(cap) = app.cap_mib {
            fs::write(app.dir.join("memory.max"), (cap << 20).to_string())?;
        }
        fs::write(app.dir.join("cgroup.subtree_control"), "+memory")?;
        Ok(Some(app))
    }

    /// The group of a job; `None` where the caps are not in force. It has its own beside the app: a job that takes too much ends no page.
    ///
    /// # Errors
    ///
    /// What the system says.
    pub fn job(&self, allowance: &Allowance) -> io::Result<Option<Group>> {
        let Ok(home) = &self.home else { return Ok(None) };
        group_of_a_process(home.join(format!("{JOB}{}", self.number())), allowance.start_cap).map(Some)
    }
}

/// Makes the group of the service ready for the ones of the apps.
fn prepare(home: &Path) -> Result<(), (Standing, Option<io::Error>)> {
    let offered = fs::read_to_string(home.join("cgroup.controllers")).map_err(|error| (Standing::NoGroups, Some(error)))?;
    if !offered.split_whitespace().any(|name| name == "memory") {
        return Err((Standing::NoController, None));
    }
    let refused = |error: io::Error| (Standing::Refused, Some(error));
    for left in fs::read_dir(home).map_err(refused)?.flatten() {
        let name = left.file_name();
        if name.to_str().is_some_and(|name| name.starts_with(APP) || name.starts_with(JOB)) {
            remove(&left.path());
        }
    }
    let runner = home.join(RUNNER);
    if !runner.is_dir() {
        fs::create_dir(&runner).map_err(refused)?;
    }
    // 0 is the process that writes it.
    fs::write(runner.join("cgroup.procs"), "0").map_err(refused)?;
    fs::write(home.join("cgroup.subtree_control"), "+memory").map_err(refused)?;
    // One for a try: what an app would be refused is known before the first one starts.
    group_of_a_process(home.join(format!("{JOB}try")), START_MIB).map(drop).map_err(refused)
}

/// The group of one version of an app. It is removed, with what is still in it, when this is dropped.
#[derive(Debug)]
pub struct AppGroup {
    dir: PathBuf,
    cap_mib: Option<u64>,
    next: AtomicU64,
}

impl AppGroup {
    /// A group for one more process of the app.
    ///
    /// # Errors
    ///
    /// What the system says.
    pub fn process(&self, cap_mib: u64) -> io::Result<Group> {
        let mut group = group_of_a_process(self.dir.join(format!("p-{}", self.next.fetch_add(1, Ordering::SeqCst))), cap_mib)?;
        group.app = self.cap_mib.map(|cap_mib| Above { cap_mib, reached: count(&self.dir, "memory.events.local", "oom"), dir: self.dir.clone() });
        Ok(group)
    }
}

impl Drop for AppGroup {
    fn drop(&mut self) {
        remove(&self.dir);
    }
}

/// The group of the app of a process, and how often it had reached its cap when the process began.
#[derive(Debug)]
struct Above {
    dir: PathBuf,
    cap_mib: u64,
    reached: u64,
}

/// The group of one process and what it starts. Whoever is still in it ends when this is dropped.
#[derive(Debug)]
pub struct Group {
    dir: PathBuf,
    procs: File,
    cap_mib: AtomicU64,
    app: Option<Above>,
}

impl Group {
    /// Makes the program of `command` begin in this group.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn enter(&self, command: &mut Command) -> io::Result<()> {
        sys::enter_group(command, self.procs.try_clone()?);
        Ok(())
    }

    #[must_use]
    pub fn cap_mib(&self) -> u64 {
        self.cap_mib.load(Ordering::SeqCst)
    }

    /// Puts the cap lower, when the process holds less than that.
    ///
    /// # Errors
    ///
    /// What the system says.
    pub fn narrow(&self, cap_mib: u64) -> io::Result<Narrowed> {
        if cap_mib < self.cap_mib() {
            if room::held(&fs::read_to_string(self.dir.join("memory.stat"))?) >= cap_mib {
                return Ok(Narrowed::HoldsMore);
            }
            fs::write(self.dir.join("memory.max"), (cap_mib << 20).to_string())?;
            self.cap_mib.store(cap_mib, Ordering::SeqCst);
        }
        Ok(Narrowed::Done)
    }

    /// How the process ended, for one that has ended with `status`.
    pub fn how(&self, status: Option<ExitStatus>) -> End {
        if count(&self.dir, "memory.events", "oom_kill") == 0 {
            return status.map_or(End::NotKnown, End::Status);
        }
        if count(&self.dir, "memory.events", "oom") > 0 {
            return End::OwnCap { cap_mib: self.cap_mib() };
        }
        match &self.app {
            Some(app) if count(&app.dir, "memory.events.local", "oom") > app.reached => End::AppCap { cap_mib: app.cap_mib },
            Some(_) | None => End::ServerMemory,
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        remove(&self.dir);
    }
}

#[cfg(test)]
#[path = "cap_test.rs"]
mod tests;
