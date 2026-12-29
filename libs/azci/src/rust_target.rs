//! The target that a cargo command of a workflow is about, against the ones that the compiler of the WASM lane can build for.
//!
//! `cargo check` on a runner of GitHub reads the code for the runner itself: `cfg(target_os = "linux")` is in. The compiler of the store is a
//! WebAssembly program, and without `--target` it reads the code for `wasm32-wasip1`. So a green check there says nothing about the Linux code.
//! A command that only checks goes to a native node when it asks for another target. A command that builds and runs its own programs (`cargo
//! test`) runs them as WebAssembly, and the result says so.

use std::path::Path;

use crate::{
    shell::Command,
    workflow::{Arch, Os, Platform},
};

/// The targets whose standard library is in the row `rustc` of the store. The first is the one without `--target`.
pub static STANDARD: [&str; 2] = ["wasm32-wasip1", "wasm32-unknown-unknown"];
/// The most bytes of a `.cargo/config.toml`.
const MOST_CONFIG: u64 = 1 << 20;

/// What a command asks for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Asked {
    /// `--target`, `CARGO_BUILD_TARGET` or `build.target` names it.
    Named(String),
    /// Nothing names one: the machine that runs the job.
    Runner(String),
    /// It is made up while the step runs.
    InTheRun,
}

/// What a command does with the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// Its only result is that the code is fine for the target.
    Checks,
    /// It makes programs, and may start them.
    Builds,
}

impl Work {
    /// `None` for a command of cargo that compiles nothing.
    pub fn of(sub: &str) -> Option<Work> {
        match sub {
            "check" | "c" | "clippy" => Some(Work::Checks),
            "build" | "b" | "test" | "t" | "run" | "r" | "bench" | "rustc" => Some(Work::Builds),
            _ => None,
        }
    }
}

/// The target of a command in the WASM lane.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Checked {
    /// The one that is asked for.
    AsAsked(String),
    /// The programs are built for `got`, and run as that.
    Instead { asked: String, got: &'static str },
    /// The compiler of the store cannot say anything about it.
    NotHere { asked: String },
    /// Known only when the step runs.
    InTheRun,
}

impl Checked {
    /// What the result says about it; `None` when it is as asked.
    pub fn text(&self) -> Option<String> {
        match self {
            Checked::AsAsked(_) => None,
            Checked::Instead { asked, got } => Some(format!("Rust is built and tested for {got}, not for {asked}")),
            Checked::NotHere { asked } => Some(format!("Rust for {asked} is not checked in WASM")),
            Checked::InTheRun => Some("the target of a cargo command is known only when the job runs".to_string()),
        }
    }
}

impl Checked {
    pub fn json(&self) -> serde_json::Value {
        match self {
            Checked::AsAsked(target) => serde_json::json!({"asked": target, "checked": target}),
            Checked::Instead { asked, got } => serde_json::json!({"asked": asked, "checked": got}),
            Checked::NotHere { asked } => serde_json::json!({"asked": asked, "checked": null}),
            Checked::InTheRun => serde_json::json!({"asked": null, "checked": null}),
        }
    }
}

/// The name that Rust has for a runner; `None` when the file does not say what it is.
fn of_runner(platform: &Platform) -> Option<String> {
    let cpu = match platform.arch {
        Arch::X64 => "x86_64",
        Arch::Arm64 => "aarch64",
        // the label says no processor: those of GitHub are x86-64, but for its Macs
        Arch::Unknown if platform.os == Os::Mac => "aarch64",
        Arch::Unknown => "x86_64",
    };
    match platform.os {
        Os::Linux => Some(format!("{cpu}-unknown-linux-gnu")),
        Os::Mac => Some(format!("{cpu}-apple-darwin")),
        Os::Windows => Some(format!("{cpu}-pc-windows-msvc")),
        Os::Unknown => None,
    }
}

fn named(text: &str) -> Asked {
    let text = text.trim_matches(['"', '\'']);
    if text.is_empty() || text.contains(['$', '`']) { Asked::InTheRun } else { Asked::Named(text.to_string()) }
}

/// `build.target` of the checkout.
pub fn of_config(root: &Path) -> Option<String> {
    let read = |file: &str| crate::fsio::read_inside(root, file, MOST_CONFIG).ok().flatten();
    let text = read(".cargo/config.toml").or_else(|| read(".cargo/config"))?;
    let table: toml::Table = text.parse().ok()?;
    table.get("build")?.get("target")?.as_str().map(str::to_string)
}

/// The targets that a command asks for: its words first, then its variables, those of the step (`env`), and the settings of the checkout.
pub fn asked(command: &Command, env: Option<&str>, config: Option<&str>, platform: &Platform) -> Vec<Asked> {
    let mut found = Vec::new();
    let mut words = command.args.iter().map(String::as_str).take_while(|word| *word != "--");
    while let Some(word) = words.next() {
        if word == "--target" {
            found.push(words.next().map_or(Asked::InTheRun, named));
        } else if let Some(value) = word.strip_prefix("--target=") {
            found.push(named(value));
        }
    }
    if !found.is_empty() {
        return found;
    }
    let own = command.env.iter().find_map(|text| text.strip_prefix("CARGO_BUILD_TARGET="));
    match own.or(env).or(config).filter(|text| !text.is_empty()) {
        Some(text) => vec![named(text)],
        None => vec![of_runner(platform).map_or(Asked::InTheRun, Asked::Runner)],
    }
}

/// What the WASM lane makes of it.
pub fn checked(work: Work, asked: Asked) -> Checked {
    match (asked, work) {
        (Asked::InTheRun, _) => Checked::InTheRun,
        (Asked::Named(target), _) if STANDARD.contains(&target.as_str()) => Checked::AsAsked(target),
        (Asked::Runner(asked), Work::Builds) => Checked::Instead { asked, got: STANDARD[0] },
        (Asked::Named(asked) | Asked::Runner(asked), _) => Checked::NotHere { asked },
    }
}

#[cfg(test)]
#[path = "rust_target_test.rs"]
mod tests;
