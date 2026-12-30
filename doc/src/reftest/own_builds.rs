//! The builds that the agents of this run started, among all programs of the computer.
//!
//! An agent has no right to run cargo, and a program that it starts can still do it. With dozens of agents that stops the
//! machine, so the runner ends such builds. It ends only its own: a build in another window, the editor's rust-analyzer and the
//! `cargo run` that started azul-doc go on.

use std::{
    collections::{BTreeMap, BTreeSet},
    process::Command,
};

/// The programs that are ended.
const BUILDS: [&str; 5] = [
    "cargo",
    "rustc",
    "rust-analyzer",
    "ra-multiplex",
    "ra_multiplex",
];

/// The numbers of the builds below the program `own`, in what `ps -axo pid=,ppid=,comm=` printed.
fn below(own: u32, printed: &str) -> Vec<u32> {
    let mut children: BTreeMap<u32, Vec<(u32, &str)>> = BTreeMap::new();
    for line in printed.lines() {
        let mut words = line.trim_start().splitn(2, char::is_whitespace);
        let Some(pid) = words.next().and_then(|word| word.parse().ok()) else {
            continue;
        };
        let mut words = words
            .next()
            .unwrap_or("")
            .trim_start()
            .splitn(2, char::is_whitespace);
        let Some(parent) = words.next().and_then(|word| word.parse().ok()) else {
            continue;
        };
        // macOS prints the whole path, Linux the name.
        let path = words.next().unwrap_or("").trim();
        let name = path.rsplit('/').next().unwrap_or(path);
        children.entry(parent).or_default().push((pid, name));
    }
    let mut found = Vec::new();
    let mut seen = BTreeSet::from([own]);
    let mut open = vec![own];
    while let Some(parent) = open.pop() {
        for (pid, name) in children.get(&parent).into_iter().flatten() {
            if seen.insert(*pid) {
                open.push(*pid);
                if BUILDS.contains(name) {
                    found.push(*pid);
                }
            }
        }
    }
    found.sort_unstable();
    found
}

/// Ends the builds that this run has started, by force. An error says why the list of programs could not be read.
pub(super) fn end() -> Result<(), String> {
    let listed = Command::new("ps")
        .args(["-axo", "pid=,ppid=,comm="])
        .output()
        .map_err(|why| format!("ps does not start: {why}"))?;
    if !listed.status.success() {
        return Err(format!("ps ended with {}", listed.status));
    }
    for pid in below(std::process::id(), &String::from_utf8_lossy(&listed.stdout)) {
        // One that has ended in the meantime is what we want.
        if let Err(why) = Command::new("kill").args(["-9", &pid.to_string()]).output() {
            return Err(format!("kill does not start: {why}"));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "own_builds_test.rs"]
mod tests;
