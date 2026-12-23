//! The memory that is free for one more process: what the system says is available, and what the limit of the service leaves.

use std::{fs, path::Path};

/// The MiB of a line `NAME: N kB` of `/proc/meminfo`.
fn available(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| line.strip_prefix("MemAvailable:"))?.split_whitespace().next()?.parse::<u64>().ok().map(|kib| kib / 1024)
}

/// The MiB that a control group leaves: its limit less what its programs hold. The files that the system keeps for them do not count, it gives
/// them back. `None` for a group without a limit.
fn left(max: &str, stat: &str) -> Option<u64> {
    let max: u64 = max.trim().parse().ok()?;
    let held: u64 = stat.lines().filter_map(|line| line.split_once(' ')).filter(|(name, _)| matches!(*name, "anon" | "shmem" | "kernel")).filter_map(|(_, value)| value.trim().parse::<u64>().ok()).sum();
    Some(max.saturating_sub(held) / (1024 * 1024))
}

/// The MiB that are free for this program and what it starts. `None` on a system that does not say it.
#[must_use]
pub fn free_mib() -> Option<u64> {
    let mut free = available(&fs::read_to_string("/proc/meminfo").ok()?)?;
    let groups = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let own = groups.lines().find_map(|line| line.strip_prefix("0::/")).unwrap_or_default();
    let root = Path::new("/sys/fs/cgroup");
    // Every group above has its word, too.
    for group in root.join(own).ancestors().take_while(|dir| dir.starts_with(root) && *dir != root) {
        if let (Ok(max), Ok(stat)) = (fs::read_to_string(group.join("memory.max")), fs::read_to_string(group.join("memory.stat"))) {
            free = free.min(left(&max, &stat).unwrap_or(u64::MAX));
        }
    }
    Some(free)
}

#[cfg(test)]
#[path = "room_test.rs"]
mod tests;
