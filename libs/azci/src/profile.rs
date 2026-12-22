//! What a step needs copied to the machine that runs it, and what comes back from there.
//!
//! Every program has a default. Apple's signing tools get only the files they name; every
//! other program gets the checkout. Build caches stay where they were made. A step can say
//! it itself, in front of its command: `@send=dist/App.app,app.entitlements` or
//! `@send=all`, and `@back=target/release/app` or `@back=all`.
//!
//! A program that runs in WASM can also need a setting of its own: a variable, a flag of
//! `wasmer run`, or a line of shell in front of the job. They are in [`RUNS`] and apply to a
//! job that uses the tool.

use std::{
    fs,
    path::{Component, Path},
};

/// Programs that read only what they are given.
static NAMED_ONLY: [&str; 2] = ["codesign", "xcrun"];
/// Folders under `target` that cargo fills for itself.
static CARGO_CACHES: [&str; 4] = ["deps", "build", "incremental", ".fingerprint"];
/// More files than this are not sent for one step by name.
const MOST_FILES: usize = 200_000;

/// What a tool needs to run in WASM besides its files.
pub struct Runs {
    pub name: &'static str,
    /// Variables it is given, unless the job sets them.
    pub variables: &'static [(&'static str, &'static str)],
    /// Flags of `wasmer run`, each flag with its value.
    pub flags: &'static [&'static [&'static str]],
    /// Lines of shell that run before the command of the job.
    pub shell: &'static [&'static str],
}

/// cargo and rustc: HOME is a folder they can write to (the guest's /tmp), and the main
/// thread of the guest gets 32 MiB of stack. Without it rustc overflows its stack.
/// A program of the guest has no path of its own to ask for, so the variables name the
/// places: cargo is the command `/usr/bin/cargo` (`CARGO`), and rustc is the file of its
/// package, with the library next to it (`RUSTC`, `RUSTC_SYSROOT`). Without them cargo
/// stops with "couldn't get the path to cargo executable", and cannot start rustc. A guest
/// has no file locks, so cargo builds without the incremental cache (`CARGO_INCREMENTAL=0`). The
/// tool store does not hold such settings yet; when it does, they move into its entries.
///
/// ruby and gem are programs of wasm32-unknown-wasip1: such a program starts in the folder `/`
/// whatever folder the shell is in. `ruby -C "$PWD"` moves a ruby command to the folder of the
/// shell before it opens its script, and RUBYOPT loads `azci-cwd.rb` of the package, which does
/// the same for the commands that start the program directly (gem, make, xargs).
/// RUBYOPT also loads rubygems, which a ruby.wasm leaves unloaded, so `require "rubygems/package"`
/// and `Gem::Specification` work as on a machine with its own Ruby.
///
/// git takes the output of a step for a terminal (the engine says so of every output of a guest) and starts the pager `less`, which is not there.
static RUNS: [Runs; 5] = [
    Runs {
        name: "git",
        variables: &[("GIT_PAGER", "cat")],
        flags: &[],
        shell: &[],
    },
    Runs {
        name: "cargo",
        variables: &[("HOME", "/tmp"), ("CARGO", "/usr/bin/cargo"), ("CARGO_INCREMENTAL", "0")],
        flags: &[&["--stack-size", "33554432"]],
        shell: &[],
    },
    Runs {
        name: "rustc",
        variables: &[("HOME", "/tmp"), ("RUSTC", "/rust/bin/rustc.wasm"), ("RUSTC_SYSROOT", "/rust")],
        flags: &[&["--stack-size", "33554432"]],
        shell: &[],
    },
    // clang looks for its library next to the folder it was found in: /usr/lib for /usr/bin. The package has it in /lib.
    Runs {
        name: "clang",
        variables: &[("CCC_OVERRIDE_OPTIONS", "# +-resource-dir=/lib/clang/16")],
        flags: &[],
        shell: &[],
    },
    Runs {
        name: "ruby",
        variables: &[("RUBYOPT", "-rrubygems -r/usr/local/lib/azci-cwd.rb")],
        flags: &[],
        shell: &["ruby() { command ruby -C \"$PWD\" \"$@\"; }"],
    },
];

/// What the tools of a job ask for, each setting once.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Defaults {
    pub variables: Vec<(String, String)>,
    /// The arguments in front of the program, `--stack-size 33554432` and so on.
    pub flags: Vec<String>,
    /// Lines of shell that run before the command of the job, each once.
    pub shell: Vec<String>,
}

/// The settings of the tools by these names. A tool without any asks for nothing: that
/// includes `diff`, which has no `--version` and needs none.
pub fn defaults<'a>(tools: impl IntoIterator<Item = &'a str>) -> Defaults {
    let mut wanted = Defaults::default();
    for tool in tools {
        let Some(runs) = RUNS.iter().find(|runs| runs.name == tool) else {
            continue;
        };
        for (name, value) in runs.variables {
            if !wanted.variables.iter().any(|(there, _)| there == name) {
                wanted.variables.push((name.to_string(), value.to_string()));
            }
        }
        for flag in runs.flags {
            let there = wanted.flags.windows(flag.len()).any(|part| part == *flag);
            if !there {
                wanted.flags.extend(flag.iter().map(|part| part.to_string()));
            }
        }
        for line in runs.shell {
            if !wanted.shell.iter().any(|there| there == line) {
                wanted.shell.push(line.to_string());
            }
        }
    }
    wanted
}

/// What is copied to the machine before the step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Needs {
    /// Every file git knows.
    Checkout,
    /// Only the files and folders the command names.
    Named,
    /// Only these files and folders.
    Only(Vec<String>),
}

/// Which of the files a step wrote come back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Back {
    NotCaches,
    All,
    /// Only these files and folders.
    Only(Vec<String>),
}

fn list(text: &str) -> Vec<String> {
    text.split(',')
        .map(|p| p.trim_start_matches("./").trim_end_matches('/').to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

impl Back {
    /// `""`, `"all"` or `"a,b"`.
    pub fn parse(text: &str) -> Back {
        match text {
            "" => Back::NotCaches,
            "all" => Back::All,
            paths => Back::Only(list(paths)),
        }
    }

    /// As it travels to a node.
    pub fn to_text(&self) -> String {
        match self {
            Back::NotCaches => String::new(),
            Back::All => "all".to_string(),
            Back::Only(paths) => paths.join(","),
        }
    }

    pub fn takes(&self, path: &str) -> bool {
        match self {
            Back::NotCaches => !is_cache(path),
            Back::All => true,
            Back::Only(wanted) => wanted.iter().any(|folder| {
                path.strip_prefix(folder.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            }),
        }
    }
}

/// A file of a build cache: it is of use only on the machine that made it.
pub fn is_cache(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.contains(&"node_modules") {
        return true;
    }
    if parts
        .windows(2)
        .any(|two| two[0] == ".cargo" && (two[1] == "registry" || two[1] == "git"))
    {
        return true;
    }
    let folders = &parts[..parts.len() - 1];
    folders
        .iter()
        .position(|p| *p == "target")
        .is_some_and(|at| folders[at + 1..].iter().any(|p| CARGO_CACHES.contains(p)))
}

/// A line of the steps file, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// The line without `@send=` and `@back=`.
    pub command: String,
    pub needs: Needs,
    pub back: Back,
}

pub fn parse(line: &str) -> Step {
    let mut needs = None;
    let mut back = Back::NotCaches;
    // other `@` words say where the step runs and stay
    let mut kept = String::new();
    let mut rest = line.trim_start();
    while rest.starts_with('@') {
        let (word, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if let Some(value) = word.strip_prefix("@send=") {
            needs = Some(match value {
                "all" => Needs::Checkout,
                paths => Needs::Only(list(paths)),
            });
        } else if let Some(value) = word.strip_prefix("@back=") {
            back = Back::parse(value);
        } else {
            kept.push_str(word);
            kept.push(' ');
        }
        rest = after.trim_start();
    }
    Step {
        needs: needs.unwrap_or_else(|| default_needs(rest)),
        command: format!("{kept}{rest}"),
        back,
    }
}

/// The name of the program a command starts, after `NAME=value` words.
fn program(command: &str) -> &str {
    let word = command
        .split_whitespace()
        .find(|w| !w.contains('='))
        .unwrap_or("");
    crate::shell::program_base(word)
}

/// Only what is named, when every program of the command line reads only that.
fn default_needs(command: &str) -> Needs {
    let mut parts = command
        .split(['&', ';', '|'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .peekable();
    if parts.peek().is_some() && parts.all(|p| NAMED_ONLY.contains(&program(p))) {
        Needs::Named
    } else {
        Needs::Checkout
    }
}

/// `path` without `./`, if it cannot leave the folder it is relative to.
fn inside(path: &str) -> Option<&str> {
    let mut path = path;
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    let path = path.trim_end_matches('/');
    let stays = !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
    stays.then_some(path)
}

/// The files under `path`. A link counts as a file and is not followed.
fn walk(top: &Path, path: &str, found: &mut Vec<String>) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{path}: {e}");
    if !fs::symlink_metadata(top.join(path)).map_err(failed)?.is_dir() {
        if found.len() >= MOST_FILES {
            return Err(format!("a step can name at most {MOST_FILES} files"));
        }
        found.push(path.to_string());
        return Ok(());
    }
    for entry in fs::read_dir(top.join(path)).map_err(failed)? {
        let name = entry.map_err(failed)?.file_name();
        let name = name.to_str().ok_or("a file name is not UTF-8")?;
        walk(top, &format!("{path}/{name}"), found)?;
    }
    Ok(())
}

/// The files to send for a step, relative to the checkout. `tracked`: what git knows.
pub fn files(step: &Step, tracked: &[String], checkout: &Path) -> Result<Vec<String>, String> {
    let there = |path: &str| fs::symlink_metadata(checkout.join(path)).is_ok();
    let mut found = Vec::new();
    match &step.needs {
        Needs::Checkout => return Ok(tracked.to_vec()),
        Needs::Only(paths) => {
            for path in paths {
                let path = inside(path)
                    .filter(|p| there(p))
                    .ok_or_else(|| format!("{path:?} is not a file or folder of the checkout"))?;
                walk(checkout, path, &mut found)?;
            }
        }
        // a word that names nothing here is an option or its value
        Needs::Named => {
            for word in step.command.split_whitespace() {
                let word = crate::shell::unquote(word);
                let word = match word.split_once('=') {
                    Some((option, value)) if option.starts_with('-') => value,
                    _ => word,
                };
                if let Some(path) = inside(word).filter(|p| !p.starts_with('-') && there(p)) {
                    walk(checkout, path, &mut found)?;
                }
            }
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}

#[cfg(test)]
#[path = "profile_test.rs"]
mod tests;
