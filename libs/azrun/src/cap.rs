//! The memory and the threads of an app: how much its processes may hold, and the hard caps that the kernel keeps.
//!
//! The runner keeps the limits of a version gently. A process that holds more than `memory_mb` for ten seconds starts anew between two requests, and
//! no process is added where the site or the server has no room for it. A program that takes memory faster than anybody looks, or in a place that
//! counts for no process (a file in memory that nobody mapped), meets a cap: the kernel ends it, and nobody else.
//!
//! Every number of an app is made in one place, [`Allowance::of`]: a cap always lies above the gentle limit it stands behind.
//!
//! A cap only acts where the others leave room for it. When the apps hold so much that the limit of the service is met before, the kernel chooses among
//! all apps, and that may be another one: the state says so ([`Standing::LittleRoom`]), and so does the end of a process ([`End::AllAppsCap`]).
//!
//! The caps are control groups below the one of the service, which its unit hands to the runner (`Delegate=memory pids`):
//!
//! | Group | Who is in it | Its cap |
//! |---|---|---|
//! | `runner` | azrun | none |
//! | `app-N` | nobody: it holds the groups of the processes of one version | [`Allowance::app_cap`] |
//! | `app-N/p-M` | one process of the app and what it starts; they end together | [`Allowance::process_cap`] |
//! | `job-N` | one job | [`Allowance::start_cap`] |
//! | `functions-N` | nobody: it holds the groups of the hosts of sandboxes, one host for each package that sites chose | [`Caps::functions`] |
//! | `functions-N/p-M` | a host and all its sandboxes; one of them ends, not all | the same |
//! | `hand-N` | a process of azrun that works in the folders of one site ([`crate::hand`]) | [`HAND_MIB`] |
//!
//! The service has a number of threads for azrun and all apps together (`TasksMax`). Without a limit of its own one app could take all of them, and azrun
//! could not start the thread for the next visitor of another site. So a version, a job and the server functions have a share of them ([`Tasks`]).
//! Example: an app starts threads without an end. At its share the kernel refuses it the next one, and the other sites notice nothing.
//!
//! Where the caps are in force, nothing starts outside of them: a process whose group the system refuses does not start, and the log says why.
//!
//! A host compiles the program of its sandboxes before the first one is there. A sandbox has no group of its own: it sets limits for itself ([`crate::sys::split::limit_memory`]). They do not count a file in
//! memory, but no file of such a process can grow at all ([`crate::sys::split::limit_files`]). Shared memory without a file counts for neither; the
//! engine asks for none.

use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread,
    time::Duration,
};

use azlin_sdt::sitemeta_run::RunLimits;

use crate::{child, room, sys, unit, words::Standing};

pub(crate) static RUNNER: &str = "runner";
static APP: &str = "app-";
static JOB: &str = "job-";
static FUNCTIONS: &str = "functions-";
static HAND: &str = "hand-";

/// What a process that works in the folders of a site may hold. It keeps at most the names of one folder and one buffer; a site that makes it need more
/// ends it, and nobody else.
pub const HAND_MIB: u64 = 128;
/// It has one thread. The others are for a C library that starts one.
const HAND_TASKS: u64 = 8;

/// The threads and processes that the groups may have.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tasks {
    /// The number for one version of an app, and for one job. The server functions of all sites together have [`Tasks::FUNCTIONS`] times as many.
    Each(u64),
    /// The system does not hand the control of the threads to the runner: the unit of an older release says `Delegate=memory`.
    NotHandedOver,
}

impl Tasks {
    /// The parts in which the number of the service is shared out: with the four versions that a runner has at first (`instances`), a job and the server
    /// functions, more than an eighth stays for azrun.
    const PARTS: u64 = 8;
    /// An engine has two threads for each processor and some for its program. Below this number a small app on a large server would not start.
    const LEAST: u64 = 512;
    const FUNCTIONS: u64 = 2;

    /// `service` is what the service may have (`TasksMax`), `None` for no limit.
    pub fn of(service: Option<u64>) -> Tasks {
        Tasks::Each(service.map_or(Tasks::LEAST, |all| (all / Tasks::PARTS).max(Tasks::LEAST)))
    }

    const fn for_functions(self) -> Tasks {
        match self {
            Tasks::Each(each) => Tasks::Each(each * Tasks::FUNCTIONS),
            Tasks::NotHandedOver => Tasks::NotHandedOver,
        }
    }

    const fn for_a_hand(self) -> Tasks {
        match self {
            Tasks::Each(_) => Tasks::Each(HAND_TASKS),
            Tasks::NotHandedOver => Tasks::NotHandedOver,
        }
    }

    /// Writes the number into the group `dir`.
    fn set(self, dir: &Path) -> io::Result<()> {
        match self {
            Tasks::Each(most) => fs::write(dir.join("pids.max"), most.to_string()),
            Tasks::NotHandedOver => Ok(()),
        }
    }

    /// The controllers that a group hands on to the ones below it.
    const fn controllers(self) -> &'static str {
        match self {
            Tasks::Each(_) => "+memory +pids",
            Tasks::NotHandedOver => "+memory",
        }
    }
}

/// The MiB that a process may take at least until it has answered for the first time: the engine compiles the program inside it when no compiled one
/// is there yet, with a thread for each processor. PHP took 828 MiB for that on 4 processors; for more of them it is not measured, so the room grows.
const fn start_mib(processors: u64) -> u64 {
    1024 + 128 * if processors < 4 { 4 } else { processors }
}

/// How often and how long the removal of a group is tried while the kernel ends its processes.
const REMOVE_TRIES: u32 = 25;
const REMOVE_WAIT: Duration = Duration::from_millis(20);

/// What an app may hold, in MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowance {
    /// A process that holds more for a while starts anew between two requests (`memory_mb`).
    pub process: u64,
    /// A process that takes more is ended. It may have [`Allowance::process`] in the swap besides, so that an app at rest can go there.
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
    /// `service` is what all apps together may hold before the system slows them (`MemoryHigh` of the service). A cap above it would never act.
    #[must_use]
    pub fn of(limits: &RunLimits, service: Option<u64>, processors: u64) -> Allowance {
        let half_more = |mib: u64| mib.saturating_add(mib / 2);
        let most = service.map_or(u64::MAX, |service| service.max(limits.memory_mb));
        let process_cap = half_more(limits.memory_mb).min(most);
        let start_cap = process_cap.max(start_mib(processors).min(most));
        let site = limits.site_memory_mb.into_iter().chain(service).min();
        // One process is always possible.
        let app_cap = site.map(|site| half_more(site).min(most).max(start_cap));
        Allowance { process: limits.memory_mb, process_cap, start_cap, site, app_cap }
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
    /// The server functions of all sites together took more than they may.
    FunctionsCap { cap_mib: u64 },
    /// All apps together took more than the service gives them. The kernel chose this process, which need not be the one that took it.
    AllAppsCap { cap_mib: u64 },
    /// The memory of the server ran out.
    ServerMemory,
    /// It ended with this status, and whether the memory was the reason cannot be read.
    CauseNotRead(Option<ExitStatus>),
    /// By itself, or by a signal of somebody else than the kernel's guard of the memory.
    Status(ExitStatus),
    NotKnown,
}

impl End {
    /// Whether the system ended the process because of the memory.
    #[must_use]
    pub const fn is_for_memory(self) -> bool {
        match self {
            End::OwnCap { .. } | End::AppCap { .. } | End::FunctionsCap { .. } | End::AllAppsCap { .. } | End::ServerMemory => true,
            End::CauseNotRead(_) | End::Status(_) | End::NotKnown => false,
        }
    }
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            End::OwnCap { cap_mib } => write!(f, "it took more memory than its cap of {cap_mib} MiB, and the system ended it"),
            End::AppCap { cap_mib } => write!(f, "all processes of the app together took more memory than their cap of {cap_mib} MiB, and the system ended this one"),
            End::FunctionsCap { cap_mib } => write!(f, "the server functions of all sites together took more memory than their cap of {cap_mib} MiB, and the system ended this process"),
            End::AllAppsCap { cap_mib } => write!(f, "all apps of the server together took more memory than their share of {cap_mib} MiB, and the system ended this process"),
            End::ServerMemory => f.write_str("the memory of the server ran out, and the system ended it"),
            End::CauseNotRead(status) => write!(f, "{}; whether the memory was the reason cannot be read", child::describe(*status)),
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
    tasks: Tasks,
    /// What all apps together may hold before the system slows them, and at most, in MiB.
    slows_mib: Option<u64>,
    most_mib: Option<u64>,
    processors: u64,
    next: AtomicU64,
    /// What the server has free now, the swap with it, in MiB.
    free_mib: fn() -> Option<u64>,
    /// The groups of processes that are there, by folder.
    there: Arc<Mutex<BTreeMap<PathBuf, Entry>>>,
    /// The group of the server functions, from the first host on.
    functions: Mutex<Option<AppGroup>>,
}

/// The group of a process, as [`Caps::standing`] looks at it.
#[derive(Clone, Debug)]
struct Entry {
    cap_mib: Arc<AtomicU64>,
    /// The group above it with its cap, when there is one below the one of the service.
    all: Option<(PathBuf, u64)>,
}

/// The caps of one more process.
struct Numbers {
    /// The one for all processes together.
    all_mib: Option<u64>,
    cap_mib: u64,
    /// What it may have in the swap besides.
    swap_mib: u64,
    /// The threads of all of them together.
    tasks: Tasks,
}

impl Default for Caps {
    /// The one of a runner that a person started.
    fn default() -> Caps {
        Caps::new(Err(Standing::ByHand), Tasks::NotHandedOver, room::Service { slows_mib: None, most_mib: None, tasks: None })
    }
}

/// The value of `oom` or `oom_kill` in the text of `memory.events`; `None` when it cannot be read.
fn count(dir: &Path, file: &str, name: &str) -> Option<u64> {
    fs::read_to_string(dir.join(file)).ok()?.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.trim().parse().ok())
}

/// The MiB that the processes of a group hold; `None` when it cannot be read.
fn held_in(dir: &Path) -> Option<u64> {
    fs::read_to_string(dir.join("memory.stat")).ok().map(|stat| room::held(&stat))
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

/// Whom the system ends when the cap of a group is met.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ends {
    /// All that are in it: the helpers of a process end with it, half an app would answer nobody.
    Together,
    /// The one with the most memory, the sandboxes before their host.
    OneOfThem,
}

/// Makes a group with a cap for a process and what it starts, which may have `swap_mib` in the swap besides. `tasks` is `None` where the group above it has
/// the number for all.
fn group_of_a_process(dir: PathBuf, cap_mib: u64, swap_mib: u64, tasks: Option<Tasks>, ends: Ends, above: Vec<Above>) -> io::Result<Group> {
    fs::create_dir(&dir)?;
    let set = || -> io::Result<File> {
        tasks.map_or(Ok(()), |tasks| tasks.set(&dir))?;
        fs::write(dir.join("memory.max"), (cap_mib << 20).to_string())?;
        fs::write(dir.join("memory.oom.group"), if ends == Ends::Together { "1" } else { "0" })?;
        // A kernel without swap has no such file.
        if dir.join("memory.swap.max").exists() {
            fs::write(dir.join("memory.swap.max"), (swap_mib << 20).to_string())?;
        }
        File::create(dir.join("cgroup.procs"))
    };
    match set() {
        Ok(procs) => Ok(Group { dir, procs, cap_mib: Arc::new(AtomicU64::new(cap_mib)), ends, told: Mutex::default(), above, _listed: None }),
        Err(error) => {
            remove(&dir);
            Err(error)
        }
    }
}

/// Where a process begins.
#[derive(Debug)]
pub enum Place {
    /// The caps are not in force on this server ([`Caps::standing`] says why).
    NoCaps,
    Capped(Group),
}

impl Place {
    /// Starts a process in this place with `start`.
    ///
    /// # Errors
    ///
    /// The error of the system when the program cannot be started, or cannot be put into its group. It does not run without one then.
    pub fn start(self, start: impl FnOnce(Option<&Group>) -> io::Result<Child>) -> io::Result<(Child, Place)> {
        match self {
            Place::Capped(group) => Ok((start(Some(&group))?, Place::Capped(group))),
            Place::NoCaps => Ok((start(None)?, Place::NoCaps)),
        }
    }

    /// Why the system ended one of several processes in this place since the last call; `None` when it ended none because of the memory.
    pub fn one_ended_for_memory(&self) -> Option<End> {
        match self {
            Place::Capped(group) => group.one_ended_for_memory(),
            Place::NoCaps => None,
        }
    }

    /// How the process ended, for one that has ended with `status`.
    pub fn how(&self, status: Option<ExitStatus>) -> End {
        match self {
            Place::Capped(group) => group.how(status),
            Place::NoCaps => status.map_or(End::NotKnown, End::Status),
        }
    }

    /// The cap of the process in MiB, while it has one.
    #[must_use]
    pub fn cap_mib(&self) -> Option<u64> {
        match self {
            Place::Capped(group) => Some(group.cap_mib.load(Ordering::SeqCst)),
            Place::NoCaps => None,
        }
    }

    /// Puts the cap lower, when the process holds less than that; nothing is to do for one without a cap.
    ///
    /// # Errors
    ///
    /// What the system says.
    pub fn narrow(&self, cap_mib: u64) -> io::Result<Narrowed> {
        match self {
            Place::Capped(group) => group.narrow(cap_mib),
            Place::NoCaps => Ok(Narrowed::Done),
        }
    }

    /// Notes that the process is still there: a limit above it that was met until now has not ended it.
    pub fn is_there(&self) {
        match self {
            Place::Capped(group) => group.is_there(),
            Place::NoCaps => {}
        }
    }
}

impl Caps {
    fn new(home: Result<PathBuf, Standing>, tasks: Tasks, service: room::Service) -> Caps {
        let processors = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) as u64;
        Caps { home, tasks, slows_mib: service.slows_mib, most_mib: service.most_mib, processors, next: AtomicU64::new(0), free_mib: room::free_with_swap_mib, there: Arc::default(), functions: Mutex::default() }
    }

    /// Takes the group that the unit of this service hands to the runner: the runner itself goes into a group below it, because a group that holds
    /// processes hands nothing on. Groups that an earlier runner left are removed. The error is what the system said, for the log.
    pub fn take(var: &dyn Fn(&str) -> Option<String>) -> (Caps, Option<io::Error>) {
        let service = room::service();
        match unit::began(var) {
            unit::Began::ByHand => return (Caps::new(Err(Standing::ByHand), Tasks::NotHandedOver, service), None),
            unit::Began::Service => {}
        }
        let Some(own) = room::own_group() else { return (Caps::new(Err(Standing::NoGroups), Tasks::NotHandedOver, service), None) };
        match prepare(&own, Tasks::of(service.tasks)) {
            Ok(tasks) => (Caps::new(Ok(own), tasks, service), None),
            Err((standing, error)) => (Caps::new(Err(standing), Tasks::NotHandedOver, service), error),
        }
    }

    /// Groups in the folder `home`, for a test: no kernel looks at them.
    #[cfg(test)]
    pub(crate) fn at(home: PathBuf, service_mib: u64) -> Caps {
        Caps { processors: 4, free_mib: || Some(100_000), ..Caps::new(Ok(home), Tasks::Each(700), room::Service { slows_mib: Some(service_mib), most_mib: Some(service_mib), tasks: None }) }
    }

    /// How the caps stand now.
    pub fn standing(&self) -> Standing {
        match &self.home {
            Err(standing) => *standing,
            Ok(home) => match self.tasks {
                // Said before the question of the room: it does not go away by itself.
                Tasks::NotHandedOver => Standing::MemoryOnly,
                Tasks::Each(_) => self.has_room(home),
            },
        }
    }

    /// Whether each process that is there could go up to its cap, with what all the others hold now: the ones of its own app, too.
    fn has_room(&self, home: &Path) -> Standing {
        let there = self.there.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if there.is_empty() {
            return Standing::InForce;
        }
        let (Some(held), Some(free)) = (held_in(home), (self.free_mib)()) else { return Standing::NotMeasured };
        for (dir, entry) in there {
            let cap = entry.cap_mib.load(Ordering::SeqCst);
            // What the app holds, and what it would hold with the process at its cap.
            let read = || -> Option<(u64, u64)> {
                let own = held_in(&dir)?;
                let Some((above, above_cap)) = &entry.all else { return Some((own, cap)) };
                let app = held_in(above)?;
                Some((app, (app.saturating_sub(own) + cap).min(*above_cap)))
            };
            let Some((app, then)) = read() else {
                if dir.exists() {
                    return Standing::NotMeasured;
                }
                // It has ended since the list was read.
                continue;
            };
            // Above the first limit of the service the system slows every app, and ends none for its own cap.
            if self.slows_mib.is_some_and(|slows| held.saturating_sub(app) + then > slows) || then.saturating_sub(app) > free {
                return Standing::LittleRoom;
            }
        }
        Standing::InForce
    }

    /// Notes the group of a process for as long as the returned value lives.
    fn list(&self, group: &Group) -> Listed {
        let all = group.above.iter().find_map(|above| match above.whose {
            Whose::App | Whose::Functions => Some((above.dir.clone(), above.cap_mib)),
            Whose::AllApps => None,
        });
        self.there.lock().unwrap_or_else(PoisonError::into_inner).insert(group.dir.clone(), Entry { cap_mib: Arc::clone(&group.cap_mib), all });
        Listed { dir: group.dir.clone(), there: Arc::clone(&self.there) }
    }

    /// What an app with these limits may hold on this server.
    #[must_use]
    pub fn allowance(&self, limits: &RunLimits) -> Allowance {
        Allowance::of(limits, self.slows_mib, self.processors)
    }

    /// The limit of the service, which lies above every group.
    fn above_all(&self, home: &Path) -> Option<Above> {
        self.most_mib.map(|cap_mib| Above::of(home, Whose::AllApps, cap_mib))
    }

    /// A name that no group has: one of an earlier run that could not be removed keeps its own.
    fn name(&self, home: &Path, kind: &str) -> String {
        loop {
            let name = format!("{kind}{}", self.next.fetch_add(1, Ordering::SeqCst));
            if !home.join(&name).exists() {
                return name;
            }
        }
    }

    /// The group above the processes of a version, or above the hosts of the server functions.
    fn group_of_all(&self, home: &Path, kind: &str, numbers: &Numbers, ends: Ends) -> io::Result<AppGroup> {
        let dir = home.join(self.name(home, kind));
        fs::create_dir(&dir)?;
        let all = AppGroup { dir, cap_mib: numbers.all_mib, next: AtomicU64::new(0) };
        if let Some(cap) = all.cap_mib {
            fs::write(all.dir.join("memory.max"), (cap << 20).to_string())?;
        }
        if ends == Ends::OneOfThem && all.dir.join("memory.swap.max").exists() {
            // Several hosts have no more of the swap together than one.
            fs::write(all.dir.join("memory.swap.max"), (numbers.swap_mib << 20).to_string())?;
        }
        numbers.tasks.set(&all.dir)?;
        fs::write(all.dir.join("cgroup.subtree_control"), numbers.tasks.controllers())?;
        Ok(all)
    }

    /// The place for one more process in the group `all`, which is made when it is not there.
    fn one_more(&self, all: &mut Option<AppGroup>, kind: &str, numbers: &Numbers, ends: Ends) -> io::Result<Place> {
        let Ok(home) = &self.home else { return Ok(Place::NoCaps) };
        if all.is_none() {
            *all = Some(self.group_of_all(home, kind, numbers, ends)?);
        }
        let Some(all) = all.as_ref() else { return Err(io::ErrorKind::NotFound.into()) };
        let whose = match ends {
            Ends::Together => Whose::App,
            Ends::OneOfThem => Whose::Functions,
        };
        let above = all.cap_mib.map(|cap_mib| Above::of(&all.dir, whose, cap_mib)).into_iter().chain(self.above_all(home)).collect();
        let dir = all.dir.join(format!("p-{}", all.next.fetch_add(1, Ordering::SeqCst)));
        Ok(self.listed(group_of_a_process(dir, numbers.cap_mib, numbers.swap_mib, None, ends, above)?))
    }

    /// The place for one more process of a version. Its group `app` is made when it is not there.
    ///
    /// # Errors
    ///
    /// What the system says when it refuses the group: the process does not start then.
    pub fn process(&self, app: &mut Option<AppGroup>, allowance: &Allowance, cap_mib: u64) -> io::Result<Place> {
        self.one_more(app, APP, &Numbers { all_mib: allowance.app_cap, cap_mib, swap_mib: allowance.process, tasks: self.tasks }, Ends::Together)
    }

    /// The place of a job. It has its own group beside the app: a job that takes too much ends no page.
    ///
    /// # Errors
    ///
    /// As [`Caps::process`].
    pub fn job(&self, allowance: &Allowance) -> io::Result<Place> {
        self.alone(JOB, allowance.start_cap, allowance.process, self.tasks)
    }

    /// The place of a process that works in the folders of a site.
    ///
    /// # Errors
    ///
    /// As [`Caps::process`].
    pub fn hand(&self) -> io::Result<Place> {
        self.alone(HAND, HAND_MIB, 0, self.tasks.for_a_hand())
    }

    /// A group with one process, right below the one of the service.
    fn alone(&self, kind: &str, cap_mib: u64, swap_mib: u64, tasks: Tasks) -> io::Result<Place> {
        let Ok(home) = &self.home else { return Ok(Place::NoCaps) };
        let group = group_of_a_process(home.join(self.name(home, kind)), cap_mib, swap_mib, Some(tasks), Ends::Together, self.above_all(home).into_iter().collect())?;
        Ok(self.listed(group))
    }

    /// What the server functions of all sites may hold together, in MiB: half of what the service gives, so that the apps keep the other half, and at
    /// least what the compiler needs, which is more than half on a small server.
    fn functions_mib(&self) -> u64 {
        let half = self.slows_mib.or_else(room::total_mib).unwrap_or(0) / 2;
        half.max(start_mib(self.processors).min(self.slows_mib.unwrap_or(u64::MAX)))
    }

    /// The place for a host of sandboxes: it compiles their program and splits them off, all in this group. The hosts have one cap together. When it is
    /// met, the system ends one process, a sandbox before its host.
    ///
    /// # Errors
    ///
    /// As [`Caps::process`].
    pub fn functions(&self) -> io::Result<Place> {
        let cap = self.functions_mib();
        let mut all = self.functions.lock().unwrap_or_else(PoisonError::into_inner);
        self.one_more(&mut all, FUNCTIONS, &Numbers { all_mib: Some(cap), cap_mib: cap, swap_mib: cap, tasks: self.tasks.for_functions() }, Ends::OneOfThem)
    }

    /// The place in `group`, which counts for the room from now on.
    fn listed(&self, mut group: Group) -> Place {
        group._listed = Some(self.list(&group));
        Place::Capped(group)
    }
}

/// Makes the group of the service ready for the ones of the apps. Returns `tasks`, or that the system does not hand the control of the threads over.
fn prepare(home: &Path, tasks: Tasks) -> Result<Tasks, (Standing, Option<io::Error>)> {
    let offered = fs::read_to_string(home.join("cgroup.controllers")).map_err(|error| (Standing::NoGroups, Some(error)))?;
    let offers = |controller: &str| offered.split_whitespace().any(|name| name == controller);
    if !offers("memory") {
        return Err((Standing::NoController, None));
    }
    let tasks = if offers("pids") { tasks } else { Tasks::NotHandedOver };
    let refused = |error: io::Error| (Standing::Refused, Some(error));
    for left in fs::read_dir(home).map_err(refused)?.flatten() {
        let name = left.file_name();
        if name.to_str().is_some_and(|name| [APP, JOB, FUNCTIONS, HAND].iter().any(|kind| name.starts_with(kind))) {
            remove(&left.path());
        }
    }
    let runner = home.join(RUNNER);
    if !runner.is_dir() {
        fs::create_dir(&runner).map_err(refused)?;
    }
    // 0 is the process that writes it.
    fs::write(runner.join("cgroup.procs"), "0").map_err(refused)?;
    fs::write(home.join("cgroup.subtree_control"), tasks.controllers()).map_err(refused)?;
    // One for a try: what an app would be refused is known before the first one starts.
    group_of_a_process(home.join(format!("{JOB}try")), start_mib(1), 0, Some(tasks), Ends::Together, Vec::new()).map(|_| tasks).map_err(refused)
}

/// The entry of a group that is there ([`Caps::list`]).
#[derive(Debug)]
struct Listed {
    dir: PathBuf,
    there: Arc<Mutex<BTreeMap<PathBuf, Entry>>>,
}

impl Drop for Listed {
    fn drop(&mut self) {
        self.there.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.dir);
    }
}

/// The group of one version of an app, or of the server functions. It is removed, with what is still in it, when this is dropped.
#[derive(Debug)]
pub struct AppGroup {
    dir: PathBuf,
    cap_mib: Option<u64>,
    next: AtomicU64,
}

impl Drop for AppGroup {
    fn drop(&mut self) {
        remove(&self.dir);
    }
}

/// Whose limit lies above a process.
#[derive(Clone, Copy, Debug)]
enum Whose {
    App,
    Functions,
    AllApps,
}

/// A limit above a process, and how often it had been met when the process was last seen.
#[derive(Debug)]
struct Above {
    dir: PathBuf,
    whose: Whose,
    cap_mib: u64,
    /// `None` when it could not be read.
    met: Mutex<Option<u64>>,
}

impl Above {
    fn of(dir: &Path, whose: Whose, cap_mib: u64) -> Above {
        Above { dir: dir.to_path_buf(), whose, cap_mib, met: Mutex::new(count(dir, "memory.events.local", "oom")) }
    }

    /// Whether the limit was met since; `None` when it cannot be read.
    fn is_met(&self) -> Option<bool> {
        let before = (*self.met.lock().unwrap_or_else(PoisonError::into_inner))?;
        Some(count(&self.dir, "memory.events.local", "oom")? > before)
    }

    fn end(&self) -> End {
        match self.whose {
            Whose::App => End::AppCap { cap_mib: self.cap_mib },
            Whose::Functions => End::FunctionsCap { cap_mib: self.cap_mib },
            Whose::AllApps => End::AllAppsCap { cap_mib: self.cap_mib },
        }
    }
}

/// The group of one process and what it starts. Whoever is still in it ends when this is dropped.
#[derive(Debug)]
pub struct Group {
    dir: PathBuf,
    procs: File,
    cap_mib: Arc<AtomicU64>,
    ends: Ends,
    /// The ends that somebody has heard of already ([`Group::one_ended_for_memory`]).
    told: Mutex<Counted>,
    /// The limits above it, the nearest one first.
    above: Vec<Above>,
    _listed: Option<Listed>,
}

/// What the kernel counts for a group.
#[derive(Clone, Copy, Debug, Default)]
struct Counted {
    /// How many of its processes the kernel ended because of the memory.
    ended: u64,
    /// How often the group met its own cap and nothing could be given back.
    met: u64,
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

    fn narrow(&self, cap_mib: u64) -> io::Result<Narrowed> {
        if cap_mib < self.cap_mib.load(Ordering::SeqCst) {
            if room::held(&fs::read_to_string(self.dir.join("memory.stat"))?) >= cap_mib {
                return Ok(Narrowed::HoldsMore);
            }
            fs::write(self.dir.join("memory.max"), (cap_mib << 20).to_string())?;
            self.cap_mib.store(cap_mib, Ordering::SeqCst);
        }
        Ok(Narrowed::Done)
    }

    fn is_there(&self) {
        let now: Vec<Option<u64>> = self.above.iter().map(|above| count(&above.dir, "memory.events.local", "oom")).collect();
        // The kernel counts the end of a process before it ends it.
        if self.counted().is_some_and(|now| now.ended <= self.told().ended) {
            for (above, now) in self.above.iter().zip(now) {
                *above.met.lock().unwrap_or_else(PoisonError::into_inner) = now;
            }
        }
    }

    fn counted(&self) -> Option<Counted> {
        Some(Counted { ended: count(&self.dir, "memory.events", "oom_kill")?, met: count(&self.dir, "memory.events", "oom")? })
    }

    fn told(&self) -> Counted {
        *self.told.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn one_ended_for_memory(&self) -> Option<End> {
        let now = self.counted()?;
        let how = self.how(None);
        how.is_for_memory().then(|| {
            let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
            told.ended += 1;
            // Of several that ended together each one is told, for the same reason.
            if told.ended == now.ended {
                told.met = now.met;
            }
            drop(told);
            self.is_there();
            how
        })
    }

    /// How the process ended, for one that has ended with `status`.
    fn how(&self, status: Option<ExitStatus>) -> End {
        let told = self.told();
        let Some(now) = self.counted() else { return End::CauseNotRead(status) };
        if now.ended <= told.ended {
            return status.map_or(End::NotKnown, End::Status);
        }
        if now.met > told.met {
            let cap_mib = self.cap_mib.load(Ordering::SeqCst);
            return match self.ends {
                Ends::Together => End::OwnCap { cap_mib },
                Ends::OneOfThem => End::FunctionsCap { cap_mib },
            };
        }
        for above in &self.above {
            match above.is_met() {
                Some(true) => return above.end(),
                Some(false) => {}
                None => return End::CauseNotRead(status),
            }
        }
        End::ServerMemory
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
