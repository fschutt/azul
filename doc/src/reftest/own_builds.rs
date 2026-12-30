//! The builds that the agents of this run started, among all programs of the computer.
//!
//! An agent has no right to run cargo, and a program that it starts can still do it. With dozens of agents that stops the
//! machine, so the runner ends such builds. It ends only its own: a build in another window, the editor's rust-analyzer and the
//! `cargo run` that started azul-doc go on.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use azlin_run_program::{Env, Program, Ran, Run, Time, SYSTEM};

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

/// `ps` and `kill` answer at once.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

fn ask(program: &'static str, words: &[&str]) -> Result<Ran, String> {
    Run::new(
        Program::on_path(program),
        words,
        Env::ours(&[SYSTEM]),
        Time::AtMost(ANSWER_WITHIN),
    )
    .run()
    .map_err(|why| why.to_string())
}

/// Ends the builds that this run has started, by force. An error says why the list of programs could not be read.
pub(super) fn end() -> Result<(), String> {
    let listed = ask("ps", &["-axo", "pid=,ppid=,comm="])?;
    if !listed.went_well() {
        return Err(format!("ps: {}", listed.end));
    }
    for pid in below(std::process::id(), &listed.out.text()) {
        // How it ends does not matter: a build that has ended in the meantime is what we want.
        ask("kill", &["-9", &pid.to_string()])?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "own_builds_test.rs"]
mod tests;
