//! The memory of the server that the apps may take: what the system says is available, and what the limit of the service leaves.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// The MiB of a line `NAME: N kB` of `/proc/meminfo`.
fn field(meminfo: &str, name: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?.split_whitespace().next()?.parse::<u64>().ok().map(|kib| kib / 1024)
}

/// The MiB that the programs of a control group hold. The files that the system keeps for them do not count, it gives them back.
fn held(stat: &str) -> u64 {
    let bytes: u64 = stat.lines().filter_map(|line| line.split_once(' ')).filter(|(name, _)| matches!(*name, "anon" | "shmem" | "kernel")).filter_map(|(_, value)| value.trim().parse::<u64>().ok()).sum();
    bytes / (1024 * 1024)
}

/// The MiB of a limit; `None` for `max`.
fn limit(text: &str) -> Option<u64> {
    text.trim().parse::<u64>().ok().map(|bytes| bytes / (1024 * 1024))
}

/// The control group of this process and the ones above it, without the root.
fn groups() -> Vec<PathBuf> {
    let text = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let own = text.lines().find_map(|line| line.strip_prefix("0::/")).unwrap_or_default();
    let root = Path::new("/sys/fs/cgroup");
    root.join(own).ancestors().take_while(|dir| dir.starts_with(root) && *dir != root).map(Path::to_path_buf).collect()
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

/// The MiB that are free for this program and what it starts. `None` on a system that does not say it.
#[must_use]
pub fn free_mib() -> Option<u64> {
    let mut free = field(&fs::read_to_string("/proc/meminfo").ok()?, "MemAvailable")?;
    for group in groups() {
        if let (Some(most), Ok(stat)) = (limit_of(&group), fs::read_to_string(group.join("memory.stat"))) {
            free = free.min(most.saturating_sub(held(&stat)));
        }
    }
    Some(free)
}

/// The MiB that the service holds, and the most that it may: the figures of `azproxy status`. `None` for a runner without a limit.
#[must_use]
pub fn of_the_service() -> Option<(u64, u64)> {
    let own = groups().into_iter().next()?;
    let most = limit(&fs::read_to_string(own.join("memory.max")).ok()?)?;
    Some((held(&fs::read_to_string(own.join("memory.stat")).ok()?), most))
}

/// Marks a process as the first that the system ends when the memory of the machine runs out: an app starts again, the proxy must not end.
/// Raising the mark needs no right. A system without it has another rule.
pub fn ends_first(pid: u32) {
    let _ = fs::write(format!("/proc/{pid}/oom_score_adj"), "1000");
}

#[cfg(test)]
#[path = "room_test.rs"]
mod tests;
