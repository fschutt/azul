//! The memory of the server that the apps may take: what the system says is available, and what the limit of the service leaves.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

/// The text that the system gives about a process, such as `/proc/4711/status`. It holds the name of the process, and a process may choose its name:
/// `prctl(PR_SET_NAME, "\xff")` is allowed and is no UTF-8. Such bytes come out as `U+FFFD`, so that the process cannot hide its other lines this way.
///
/// # Errors
///
/// The error of the system, for example when the process has ended.
pub(crate) fn text_of(path: impl AsRef<Path>) -> io::Result<String> {
    fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// The MiB of a line `NAME: N kB` of `/proc/meminfo`.
fn field(meminfo: &str, name: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?.split_whitespace().next()?.parse::<u64>().ok().map(|kib| kib / 1024)
}

/// The MiB that the programs of a control group hold. The files that the system keeps for them do not count, it gives them back.
pub(crate) fn held(stat: &str) -> u64 {
    let sum = |names: &[&str]| -> u64 { stat.lines().filter_map(|line| line.split_once(' ')).filter(|(name, _)| names.contains(name)).filter_map(|(_, value)| value.trim().parse::<u64>().ok()).sum() };
    // Before Linux 5.18 the memory of the kernel is told in its parts only.
    let kernel = if stat.lines().any(|line| line.starts_with("kernel ")) { sum(&["kernel"]) } else { sum(&["kernel_stack", "pagetables", "percpu", "sock", "slab_unreclaimable"]) };
    (sum(&["anon", "shmem"]) + kernel) / (1024 * 1024)
}

/// The MiB of a limit; `None` for `max`.
fn limit(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok().map(|bytes| bytes / (1024 * 1024))
}

/// The control group of this process and the ones above it, without the root. `None` when the system does not say it: then nobody knows the limit.
fn groups() -> Option<Vec<PathBuf>> {
    let text = fs::read_to_string("/proc/self/cgroup").ok()?;
    let own = text.lines().find_map(|line| line.strip_prefix("0::/")).unwrap_or_default();
    let root = Path::new("/sys/fs/cgroup");
    root.join(own).ancestors().take_while(|dir| dir.starts_with(root) && *dir != root).map(Path::to_path_buf).collect::<Vec<_>>().into()
}

/// The control group that the runner has from its service, whether it stands in it or already in the one that it made for itself.
pub(crate) fn own_group() -> Option<PathBuf> {
    let own = groups()?.into_iter().next()?;
    Some(if own.ends_with(crate::cap::RUNNER) { own.parent()?.to_path_buf() } else { own })
}

/// The lower one of the two limits of a group: above `memory.high` its programs are slowed, so that is where the room ends.
fn limit_of(group: &Path) -> Option<u64> {
    ["memory.high", "memory.max"].iter().filter_map(|name| limit(&fs::read_to_string(group.join(name)).ok()?)).min()
}

/// The memory of the machine in MiB.
#[must_use]
pub fn total_mib() -> Option<u64> {
    field(&fs::read_to_string("/proc/meminfo").ok()?, "MemTotal")
}

/// The MiB that the server has free, the ones of the swap with them. `None` on a system that does not say it.
#[must_use]
pub fn free_with_swap_mib() -> Option<u64> {
    let meminfo = fs::read_to_string("/proc/meminfo").ok()?;
    Some(field(&meminfo, "MemAvailable")? + field(&meminfo, "SwapFree")?)
}

/// The MiB that are free for this program and what it starts. `None` on a system that does not say it.
#[must_use]
pub fn free_mib() -> Option<u64> {
    let mut free = field(&fs::read_to_string("/proc/meminfo").ok()?, "MemAvailable")?;
    for group in groups()? {
        if let (Some(most), Ok(stat)) = (limit_of(&group), fs::read_to_string(group.join("memory.stat"))) {
            free = free.min(most.saturating_sub(held(&stat)));
        }
    }
    Some(free)
}

/// The MiB that the service holds, and the most that it may: the figures of `azproxy status`. `None` for a runner without a limit.
#[must_use]
pub fn of_the_service() -> Option<(u64, u64)> {
    let own = own_group()?;
    let most = limit(&fs::read_to_string(own.join("memory.max")).ok()?)?;
    Some((held(&fs::read_to_string(own.join("memory.stat")).ok()?), most))
}

/// What the service of the runner may hold, in MiB: from the first number on the system slows its programs, at the second it ends one. `None` for a
/// runner without a limit.
#[derive(Clone, Copy, Debug)]
pub struct Service {
    pub slows_mib: Option<u64>,
    pub most_mib: Option<u64>,
}

#[must_use]
pub fn service() -> Service {
    let own = own_group();
    Service { slows_mib: own.as_deref().and_then(limit_of), most_mib: own.and_then(|own| limit(&fs::read_to_string(own.join("memory.max")).ok()?)) }
}

/// The time that all processors were idle, and all of their time, in ticks: the first line of `/proc/stat`. A processor that waits for a disk
/// is idle.
fn ticks(stat: &str) -> Option<(u64, u64)> {
    let numbers: Vec<u64> = stat.lines().next()?.strip_prefix("cpu ")?.split_whitespace().take(8).filter_map(|word| word.parse().ok()).collect();
    (numbers.len() == 8).then(|| (numbers[3] + numbers[4], numbers.iter().sum()))
}

/// The shortest time between two looks at the processors, and the longest: an older look says nothing about now.
const LOOK_AFTER: Duration = Duration::from_secs(1);
const LOOK_WITHIN: Duration = Duration::from_secs(5);

#[derive(Debug)]
struct Look {
    at: Instant,
    ticks: (u64, u64),
    /// The idle part of the time before this look, in thousandths.
    idle: Option<u64>,
}

/// How much of the processors is idle: an app that waits for its database leaves them free, and one more process can use them.
#[derive(Debug, Default)]
pub struct Processors {
    last: Mutex<Option<Look>>,
}

impl Processors {
    /// The idle part of the last second or more, in thousandths of all processors. `None` at the first look, and on a system that does not say it.
    pub fn idle(&self) -> Option<u64> {
        self.look(Instant::now(), || ticks(&fs::read_to_string("/proc/stat").ok()?))
    }

    fn look(&self, now: Instant, read: impl FnOnce() -> Option<(u64, u64)>) -> Option<u64> {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let before = last.as_ref().filter(|look| now.duration_since(look.at) <= LOOK_WITHIN);
        if let Some(look) = before.filter(|look| now.duration_since(look.at) < LOOK_AFTER) {
            return look.idle;
        }
        let ticks = read()?;
        let idle = before.and_then(|look| (ticks.0.saturating_sub(look.ticks.0) * 1000).checked_div(ticks.1.saturating_sub(look.ticks.1)));
        *last = Some(Look { at: now, ticks, idle });
        idle
    }
}

/// Whether `idle` thousandths of `cores` processors are enough for one more process: half a processor, and an eighth of all.
#[must_use]
pub fn is_idle_enough(idle: u64, cores: usize) -> bool {
    let cores = cores as u64;
    idle * cores >= 500.max(cores * 125)
}

/// How early the system ends a process of an app when the memory of the machine runs out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The only process of an app, or its first one.
    OfAnApp,
    /// One of the others of an app: the app goes on without it.
    OneOfSeveral,
}

impl Mark {
    /// The number that the system adds, in thousandths of the memory.
    const fn number(self) -> &'static str {
        match self {
            Mark::OfAnApp => "800",
            Mark::OneOfSeveral => "1000",
        }
    }
}

/// Marks a process as one that the system ends before any other program: an app starts again, the proxy must not end. Raising the mark needs no
/// right.
///
/// # Errors
///
/// The error of the system: one without this mark has another rule, and a process that has ended already needs none.
pub fn ends_first(pid: u32, mark: Mark) -> io::Result<()> {
    fs::write(format!("/proc/{pid}/oom_score_adj"), mark.number())
}

/// As [`ends_first`], for a process that another one names: it is marked only when it is a child of `parent`. A host of sandboxes that somebody broke
/// into could name the runner itself, and the system would end the runner first when the memory runs out.
///
/// # Errors
///
/// `PermissionDenied` for a process that is no child of `parent`, else the error of the system.
pub fn child_ends_first(pid: u32, parent: u32, mark: Mark) -> io::Result<()> {
    // The open folder stays the one of this process. When it ends and its number goes to another one, the reads and writes below fail.
    let folder = fs::File::open(format!("/proc/{pid}"))?;
    let at = |name: &str| format!("/proc/self/fd/{}/{name}", std::os::fd::AsRawFd::as_raw_fd(&folder));
    let text = text_of(at("stat"))?;
    if parent_of(&text) != Some(parent) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("process {pid} was not started by process {parent}")));
    }
    fs::write(at("oom_score_adj"), mark.number())
}

/// The process that started the process `pid`.
pub(crate) fn parent(pid: u32) -> Option<u32> {
    parent_of(&text_of(format!("/proc/{pid}/stat")).ok()?)
}

/// How the system writes the time of a process: in hundredths of a second, on x86-64 and on ARM64 (`USER_HZ`).
const TICKS_IN_A_SECOND: u64 = 100;

/// What the system says of the time that the processors worked for a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spent {
    Known(Duration),
    /// There is no such process any more. A system without `/proc` answers the same.
    Gone,
    /// The process may be there, and the system does not say it. Whoever has a limit for the time takes this for over the limit.
    NotKnown,
}

/// `ESRCH`.
const NO_SUCH_PROCESS: i32 = 3;

/// The time that the processors worked for the process `pid` with all its threads. Unlike the clock it stands still while others have the processors.
#[must_use]
pub fn spent(pid: u32) -> Spent {
    match text_of(format!("/proc/{pid}/stat")) {
        Ok(text) => spent_in(&text).map_or(Spent::NotKnown, Spent::Known),
        // The second one comes when the process ends between the opening of the file and the reading.
        Err(error) if error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(NO_SUCH_PROCESS) => Spent::Gone,
        Err(_) => Spent::NotKnown,
    }
}

/// The fields 14 and 15 of `/proc/PID/stat`: the time in the program, and the time in the system for it.
fn spent_in(stat: &str) -> Option<Duration> {
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let mut ticks = || fields.next()?.parse::<u64>().ok();
    Some(Duration::from_millis((ticks()? + ticks()?).saturating_mul(1000 / TICKS_IN_A_SECOND)))
}

/// What a process has, by `/proc/PID/status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Holds {
    /// The memory that it may write to, which is what the system counts for the limit `RLIMIT_DATA`.
    pub(crate) data_bytes: u64,
    pub(crate) threads: u64,
}

pub(crate) fn holds(pid: u32) -> Option<Holds> {
    holds_in(&text_of(format!("/proc/{pid}/status")).ok()?)
}

fn holds_in(status: &str) -> Option<Holds> {
    let number = |name: &str| status.lines().find_map(|line| line.strip_prefix(name))?.split_whitespace().next()?.parse::<u64>().ok();
    Some(Holds { data_bytes: number("VmData:")? * 1024, threads: number("Threads:")? })
}

/// The parent in the text of `/proc/PID/stat`: `4711 (name) S 4700 ...`. The name may hold anything, also `)`: the fields are counted after the last one.
fn parent_of(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
#[path = "room_test.rs"]
mod tests;
