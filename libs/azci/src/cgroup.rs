//! Limits of cgroup v2 for a step, a native one or the engine of one in Wasmer: memory.max, pids.max and cpu.max, set by plain writes in a folder
//! below the cgroup that the service of this node owns (`Delegate=yes` in its unit).
//!
//! The folder of the step is `azci-steps/azci-step-CODE` below the cgroup of azci itself. The step enters it before its program starts, the
//! limits come from the node (three quarters of its memory for a native step, the limit of the job for one in Wasmer, 4096 processes, all its
//! cores but one), and when the step has ended the folder is emptied with `cgroup.kill` and removed. `azci-steps` holds all steps that run at
//! the same time and has a limit of its own, 85 percent of the memory of the node: azci is outside of it, so it lives when the steps together
//! ask for too much. A node that delegates fewer controllers says which one is missing in the log of the job, as `no cgroup limit: WHY`, and
//! the step runs with the limits that the node gives.

use std::{
    collections::BTreeSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

use crate::end::Full;

/// The words of the diagnostic in the log of a job when a limit is not set.
pub static DIAGNOSTIC: &str = "no cgroup limit";

/// The controllers a step is limited by.
static CONTROLLERS: [&str; 3] = ["memory", "pids", "cpu"];

/// The controllers of a step that `enabled` lacks, by name: the order of the list that a cgroup shows, so both lists of a text read alike.
fn missing(enabled: &BTreeSet<String>) -> Vec<&'static str> {
    let mut absent: Vec<&'static str> = CONTROLLERS.iter().copied().filter(|c| !enabled.contains(*c)).collect();
    absent.sort_unstable();
    absent
}

/// Where cgroup v2 is mounted.
static MOUNT: &str = "/sys/fs/cgroup";

/// The file that tells the cgroup of the process that reads it.
static OWN: &str = "/proc/self/cgroup";

/// A step may hold this share of the memory of the node, in percent.
const MEMORY_PERCENT: u64 = 75;

/// The folder of all steps that run at the same time, below the cgroup of azci.
static ALL_STEPS: &str = "azci-steps";

/// All steps together may hold this share of the memory of the node, in percent.
const TOGETHER_PERCENT: u64 = 85;

/// A step may hold at least this much memory (MiB), however small the node.
const MEMORY_FLOOR_MB: u64 = 256;

/// The most processes and threads of a step.
const MOST_PIDS: u64 = 4096;

/// The length of the period of `cpu.max`, in microseconds.
const CPU_PERIOD_US: u64 = 100_000;

/// The folder of a step has at most this many letters of the code of the job in its name.
const MOST_NAME: usize = 64;

/// How often and how long the removal of the folder of a step is tried while the kernel ends its processes.
const REMOVE_TRIES: u32 = 25;
const REMOVE_WAIT: Duration = Duration::from_millis(20);

/// Where the files of the cgroups are, and what the node holds.
#[derive(Clone, Debug)]
pub struct Source {
    /// The mount of cgroup v2.
    pub mount: PathBuf,
    /// The file that names the cgroup of azci (`0::/PATH`).
    pub own: PathBuf,
    /// The memory of the node in MiB, 0 when it is not known.
    pub memory_mb: u64,
    pub cores: u32,
}

impl Source {
    /// This node.
    pub fn here() -> Source {
        Source {
            mount: PathBuf::from(MOUNT),
            own: PathBuf::from(OWN),
            memory_mb: crate::plan::memory_mb(),
            cores: std::thread::available_parallelism().map_or(1, usize::from) as u32,
        }
    }

    /// This node, when its system has cgroups at all. `azci check` says what another system does ([`WITHOUT`]).
    pub fn of_linux() -> Option<Source> {
        cfg!(target_os = "linux").then(Source::here)
    }

    /// What all steps together may hold, in MiB; 0 when the memory of the node is not known.
    fn together_mb(&self) -> u64 {
        self.memory_mb * TOGETHER_PERCENT / 100
    }
}

/// The line of `azci check` on a system without cgroups.
pub static WITHOUT: &str = "memory: this system has no cgroups, so azci looks at the memory of each step five times a second and ends one that is over its limit";

/// The memory that a step may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Memory {
    /// The share of the node that a native step gets.
    OfNode,
    /// The limit of the job, in megabytes.
    Megabytes(u64),
    /// The owner of this machine took the limit away: only the limit of all steps together holds.
    NoLimit,
}

/// What a step may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// 0 leaves the step unlimited in memory (the memory of the node is unknown).
    pub memory_mb: u64,
    pub pids: u64,
    /// Percent of one core: 700 is seven cores.
    pub cpu_percent: u64,
}

impl Limits {
    /// The limits of a node with this memory and these cores: a step leaves one core to the node.
    pub fn of_node(memory_mb: u64, cores: u32) -> Limits {
        let memory = if memory_mb == 0 { 0 } else { (memory_mb * MEMORY_PERCENT / 100).max(MEMORY_FLOOR_MB).min(memory_mb) };
        Limits { memory_mb: memory, pids: MOST_PIDS, cpu_percent: u64::from(cores.saturating_sub(1).max(1)) * 100 }
    }

    /// The text of `cpu.max`: the quota for the cores of the step, and the period; `max` on a node of one core.
    fn cpu_text(&self, cores: u32) -> String {
        if self.cpu_percent >= u64::from(cores.max(1)) * 100 {
            format!("max {CPU_PERIOD_US}")
        } else {
            format!("{} {CPU_PERIOD_US}", self.cpu_percent * CPU_PERIOD_US / 100)
        }
    }
}

/// The cgroup of azci, from the text of the file `/proc/self/cgroup`: the path of the line of the unified hierarchy.
pub fn own_path(text: &str) -> Result<String, String> {
    let line = text.lines().find_map(|line| line.strip_prefix("0::")).ok_or_else(|| "the file of the cgroups of this process has no line 0:: of cgroup v2".to_string())?;
    let path = line.trim().trim_end_matches(" (deleted)");
    Ok(path.to_string())
}

/// The controllers a cgroup hands to its children.
fn enabled_in(base: &Path) -> BTreeSet<String> {
    fs::read_to_string(base.join("cgroup.subtree_control")).unwrap_or_default().split_whitespace().map(str::to_string).collect()
}

/// A folder name of letters, digits, `-` and `_`.
fn clean(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(MOST_NAME).collect()
}

/// Removes the folder of a step. The kernel takes a moment to end its processes, so the removal is tried again.
fn remove(dir: &Path) -> io::Result<()> {
    let mut removed = fs::remove_dir(dir);
    for _ in 0..REMOVE_TRIES {
        if removed.is_ok() {
            break;
        }
        thread::sleep(REMOVE_WAIT);
        removed = fs::remove_dir(dir);
    }
    removed
}

/// The folder of a running step with its limits.
#[derive(Debug)]
pub struct Group {
    pub dir: PathBuf,
    procs: fs::File,
    /// The `memory.max` of the step in MiB, where it is set.
    memory_mb: Option<u64>,
    /// The folder of all steps with their `memory.max` in MiB, and how often that was reached before this step began.
    together: Option<(PathBuf, u64, u64)>,
    /// How often the kernel ended a process of this folder, and how often its memory was used up, before this step began: an azci that was ended by force
    /// leaves the folder of its step, and a step with the same name gets it.
    before: (u64, u64),
    /// The limits that are set, as `memory.max 6144 MiB`.
    pub set: Vec<String>,
    /// The limits that are not set, each with the reason: `cpu: ...`.
    pub lost: Vec<String>,
}

/// The cgroup that holds the folders of the steps, and what it hands down.
struct Home {
    base: PathBuf,
    enabled: BTreeSet<String>,
    /// The controllers that it refused to hand down, each with the reason.
    refused: Vec<(&'static str, String)>,
}

impl Home {
    fn complete(&self) -> bool {
        missing(&self.enabled).is_empty()
    }
}

/// What `base` hands down. With `change`, a controller that it keeps for itself is handed down, one by one, so a failing write leaves
/// the others to proceed.
fn hand_down(base: PathBuf, change: bool) -> Home {
    let mut enabled = enabled_in(&base);
    let mut refused = Vec::new();
    for controller in missing(&enabled).into_iter().filter(|_| change) {
        // the file is the one that the kernel shows in every cgroup: a folder that lacks it is an ordinary folder, and the write leaves it as it is; the
        // text replaces what the file held, as it does with a write by `fs::write`
        let wrote = fs::OpenOptions::new().write(true).truncate(true).open(base.join("cgroup.subtree_control")).and_then(|mut file| file.write_all(format!("+{controller}").as_bytes()));
        match wrote {
            Ok(()) => {
                enabled.insert(controller.to_string());
            }
            Err(e) => refused.push((controller, e.to_string())),
        }
    }
    Home { base, enabled, refused }
}

/// The cgroup for the folders of the steps: the cgroup of azci, or the one above it. The kernel refuses to hand controllers down from a
/// cgroup that holds processes: a unit that runs azci in a subgroup (`DelegateSubgroup=`) keeps the cgroup above it empty.
fn home_of(source: &Source, change: bool) -> Result<Home, String> {
    let text = fs::read_to_string(&source.own).map_err(|e| format!("{}: {e}", source.own.display()))?;
    let own = own_path(&text)?;
    let own_dir = source.mount.join(own.trim_start_matches('/'));
    if !own_dir.is_dir() {
        return Err(format!("{} is not a folder: cgroup v2 is not mounted at {}", own_dir.display(), source.mount.display()));
    }
    let first = hand_down(own_dir.clone(), change);
    if !first.complete() {
        let above = own_dir.parent().filter(|parent| parent.starts_with(&source.mount) && *parent != source.mount.as_path());
        if let Some(parent) = above {
            let second = hand_down(parent.to_path_buf(), change);
            // more is enough: the systemd of Ubuntu 22.04 gives a user memory and pids, and never cpu
            if second.enabled.len() > first.enabled.len() && (!change || may_make_in(parent)) {
                return Ok(second);
            }
        }
    }
    Ok(first)
}

/// Makes the folder `dir`; one that is there is used again.
fn folder(dir: &Path) -> Result<(), String> {
    match fs::create_dir(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => Ok(()),
        Err(e) => Err(format!("{}: {e}; the unit of this node needs Delegate=yes", dir.display())),
    }
}

/// How often the event `name` happened in this cgroup itself, and not in one below it. `None`: the kernel does not tell.
fn events(dir: &Path, name: &str) -> Option<u64> {
    let text = fs::read_to_string(dir.join("memory.events.local")).ok()?;
    text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' ')?.trim().parse().ok())
}

/// The folder of all steps in `base`, with the limit that they have together: the folder of the next step goes there. The folder stays when the
/// steps have ended, because another azci may be about to use it.
fn all_steps(source: &Source, above: &Home) -> Result<(Home, u64), String> {
    let dir = above.base.join(ALL_STEPS);
    folder(&dir)?;
    let most = source.together_mb();
    if most == 0 {
        return Err("the memory of this node is unknown".to_string());
    }
    fs::write(dir.join("memory.max"), (most << 20).to_string()).map_err(|e| format!("{}: {e}", dir.join("memory.max").display()))?;
    let home = hand_down(dir, true);
    // it hands down whatever it gets, or a step would lose a limit for it
    match above.enabled.iter().find(|controller| !home.enabled.contains(*controller)) {
        None => Ok((home, most)),
        Some(controller) => Err(format!("{} does not hand down {controller}", home.base.display())),
    }
}

/// [`make_with`] for a native step: its memory is the share of the node.
pub fn make(source: &Source, code: &str) -> Result<Group, String> {
    make_with(source, code, Memory::OfNode)
}

/// Makes the folder of the step `code` in the folder of all steps, which is in the cgroup of azci (or the one above it), and sets the limits the
/// node gives. An error is the reason that no limit is set at all.
pub fn make_with(source: &Source, code: &str, memory: Memory) -> Result<Group, String> {
    let mut home = home_of(source, true)?;
    let mut set = Vec::new();
    let mut lost = Vec::new();
    let mut together = None;
    if home.enabled.contains("memory") {
        match all_steps(source, &home) {
            Ok((all, most)) => {
                together = Some((all.base.clone(), most, events(&all.base, "oom").unwrap_or(0)));
                home = all;
            }
            Err(why) => lost.push(format!("memory of all steps together: {why}")),
        }
    }
    let Home { base, enabled, refused } = home;
    let dir = base.join(format!("azci-step-{}", clean(code)));
    folder(&dir)?;
    let before = (events(&dir, "oom_kill").unwrap_or(0), events(&dir, "oom").unwrap_or(0));
    let mut limits = Limits::of_node(source.memory_mb, source.cores);
    match memory {
        Memory::OfNode => {}
        Memory::Megabytes(mb) => limits.memory_mb = mb,
        Memory::NoLimit => limits.memory_mb = 0,
    }
    let mut memory_mb = None;
    for controller in CONTROLLERS {
        if !enabled.contains(controller) {
            let why = refused.iter().find(|(name, _)| *name == controller).map_or(String::new(), |(_, e)| format!(" ({e})"));
            lost.push(format!("{controller}: {} does not hand it to its children{why}", base.display()));
            continue;
        }
        let (file, value, said) = match controller {
            "memory" if memory == Memory::NoLimit => continue,
            "memory" if limits.memory_mb == 0 => {
                lost.push("memory: the memory of this node is unknown".to_string());
                continue;
            }
            "memory" => ("memory.max", (limits.memory_mb << 20).to_string(), format!("memory.max {} MiB", limits.memory_mb)),
            "pids" => ("pids.max", limits.pids.to_string(), format!("pids.max {}", limits.pids)),
            _ => ("cpu.max", limits.cpu_text(source.cores), format!("cpu.max {} percent", limits.cpu_percent)),
        };
        match fs::write(dir.join(file), value) {
            Ok(()) => {
                set.push(said);
                if controller == "memory" {
                    memory_mb = Some(limits.memory_mb);
                }
            }
            Err(e) => lost.push(format!("{file}: {e}")),
        }
    }
    if enabled.contains("memory") {
        // the kernel ends the whole step and not one process of it, and swap is not more memory. An older kernel without the files does the rest.
        for (file, value) in [("memory.oom.group", "1"), ("memory.swap.max", "0")] {
            if dir.join(file).exists() {
                if let Err(e) = fs::write(dir.join(file), value) {
                    lost.push(format!("{file}: {e}"));
                }
            }
        }
    }
    if set.is_empty() && together.is_none() {
        let _ = fs::remove_dir(&dir);
        return Err(lost.join("; "));
    }
    match fs::File::create(dir.join("cgroup.procs")) {
        Ok(procs) => Ok(Group { dir, procs, memory_mb, together, before, set, lost }),
        Err(e) => {
            let _ = fs::remove_dir(&dir);
            Err(format!("{}: {e}", dir.join("cgroup.procs").display()))
        }
    }
}

impl Group {
    /// Makes the program of `command` start inside the folder: the new process writes its own number into `cgroup.procs` before
    /// the program runs.
    pub fn enter(&self, command: &mut Command) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::{io::Write, os::unix::process::CommandExt};
            let procs = self.procs.try_clone()?;
            // SAFETY: the closure runs in the new process before the program starts and makes one write call on a file that is open already.
            unsafe {
                command.pre_exec(move || (&procs).write_all(b"0"));
            }
        }
        #[cfg(not(unix))]
        {
            let _ = command;
        }
        Ok(())
    }

    /// The line of the log of the job: what is limited, and what is not with the reason.
    pub fn lines(&self) -> Vec<String> {
        let all = self.together.as_ref().map(|(_, mb, _)| format!("memory.max {mb} MiB for all steps together"));
        let limits: Vec<String> = self.set.iter().cloned().chain(all).collect();
        let mut lines = vec![format!("azci: cgroup limits of the step: {} ({})", limits.join(", "), self.dir.display())];
        for why in &self.lost {
            lines.push(format!("azci: {DIAGNOSTIC}: {why}"));
        }
        lines
    }

    /// Whose memory was used up when the kernel ended a process of the step. `None`: it ended none.
    fn full(&self) -> Option<Full> {
        let (kills_before, own_before) = self.before;
        if events(&self.dir, "oom_kill").unwrap_or(0) <= kills_before {
            return None;
        }
        let own = events(&self.dir, "oom").unwrap_or(0).saturating_sub(own_before);
        let more = |(dir, _, before): &&(PathBuf, u64, u64)| events(dir, "oom").unwrap_or(0) > *before;
        Some(match (self.memory_mb.filter(|_| own > 0), self.together.as_ref().filter(more)) {
            (Some(mb), _) => Full::Memory(mb),
            (None, Some((_, mb, _))) => Full::MemoryTogether(*mb),
            (None, None) => Full::MemoryOfMachine,
        })
    }

    /// Ends what is left in the folder, removes it, and tells what the kernel did to the step.
    pub fn end(self) -> GroupEnd {
        let mut notes = Vec::new();
        let full = self.full();
        if let Some(full) = full {
            notes.push(format!("azci: {}", full.text()));
        }
        if let Some(peak) = fs::read_to_string(self.dir.join("memory.peak")).ok().and_then(|text| text.trim().parse::<u64>().ok()) {
            notes.push(format!("azci: the step held at most {} MiB of memory", peak >> 20));
        }
        // every process of the folder ends, even one that left the process group of the step
        let _ = fs::write(self.dir.join("cgroup.kill"), "1");
        if let Err(e) = remove(&self.dir) {
            notes.push(format!("azci: the folder {} stays: {e}", self.dir.display()));
        }
        GroupEnd { full, notes }
    }
}

/// What the kernel did to a step.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupEnd {
    /// The memory that was used up, when the kernel ended a process of the step for it.
    pub full: Option<Full>,
    /// Lines for the log of the job.
    pub notes: Vec<String>,
}

/// Whether this user may make a folder in `dir`.
fn may_make_in(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: `path` is a C string that lives through the call, and access reads it only.
        std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK | libc::X_OK) } == 0)
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        false
    }
}

/// What this node gives a step, as a look at the files: the cgroup of azci (or the one above it), the controllers it hands down, and
/// whether this user may make a folder in it. Every file stays as it is. An error is the reason that a step runs with no limit or with fewer.
pub fn look(source: &Source) -> Result<String, String> {
    let Home { base, enabled, .. } = home_of(source, false)?;
    let absent = missing(&enabled);
    if !may_make_in(&base) {
        return Err(format!("{} refuses folders from this user: the unit of this node needs Delegate=pids memory cpu", base.display()));
    }
    if !absent.is_empty() {
        let handed = if enabled.is_empty() { "an empty list".to_string() } else { enabled.iter().cloned().collect::<Vec<_>>().join(" ") };
        return Err(format!("{} hands down {handed}, and {} are missing: the unit of this node needs Delegate=pids memory cpu and DelegateSubgroup=azci", base.display(), absent.join(" ")));
    }
    Ok(format!("{} hands down {} and takes folders from this user", base.display(), enabled.iter().cloned().collect::<Vec<_>>().join(" ")))
}

#[cfg(test)]
#[path = "cgroup_test.rs"]
mod tests;
