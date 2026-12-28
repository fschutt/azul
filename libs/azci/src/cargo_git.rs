//! Rust packages that come from a git repository, against the cargo of the WASM lane.
//!
//! A `Cargo.toml` can take a package from git: `pptx-model = { git = "https://github.com/...", rev = "..." }`. `Cargo.lock` then has
//! `source = "git+https://github.com/...?rev=...#COMMIT"`. cargo reads the packages of the whole workspace before it builds the first one, so
//! `cargo check -p a` needs the repository too when only `b` uses it. The cargo of the store refuses to fetch from git, so every such command
//! ends with an error in a WASM job, and `azci check` sends the job to a native node.

use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

use crate::shell::Command;

/// The most bytes of a `Cargo.lock` that is read.
const MOST_LOCK: u64 = 16 << 20;
/// The most repositories that are named for one command.
const MOST_REPOSITORIES: usize = 8;

/// The subcommands that read every package of the workspace. `cargo fmt` and `cargo new` do not.
static READS_PACKAGES: [&str; 24] = [
    "build", "b", "check", "c", "clippy", "doc", "d", "run", "r", "test", "t", "bench", "fix", "rustc", "rustdoc", "fetch", "metadata", "tree",
    "vendor", "package", "publish", "update", "generate-lockfile", "pkgid",
];

/// A git repository that packages of a `Cargo.lock` come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    /// The address, without a login and without the commit.
    pub address: String,
    /// The first of its packages, by name.
    pub package: String,
    /// How many packages come from it.
    pub packages: usize,
}

/// Where a step stands when it starts cargo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folder {
    /// Below the checkout; empty for the checkout itself.
    At(PathBuf),
    /// Made up while the step runs, or outside of the checkout.
    NotKnown,
}

impl Default for Folder {
    fn default() -> Folder {
        Folder::At(PathBuf::new())
    }
}

impl Folder {
    /// The folder after `cd to`, or the one of a `working-directory`.
    pub fn enter(&self, to: &str) -> Folder {
        let Folder::At(here) = self else { return Folder::NotKnown };
        if to.is_empty() || to.starts_with(['-', '~']) || to.contains(['$', '`', '*', '\\']) {
            return Folder::NotKnown;
        }
        let mut folder = here.clone();
        for part in Path::new(to).components() {
            match part {
                Component::CurDir => {}
                Component::Normal(name) => folder.push(name),
                Component::ParentDir if folder.pop() => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Folder::NotKnown,
            }
        }
        Folder::At(folder)
    }
}

/// The repositories that `command` needs, by the `Cargo.lock` next to its package or in a folder above it.
pub fn needed(root: &Path, folder: &Folder, command: &Command, sub: &str) -> Vec<Repository> {
    if !READS_PACKAGES.contains(&sub) {
        return Vec::new();
    }
    let folder = match manifest_path(command) {
        Some(file) => folder.enter(file.strip_suffix("Cargo.toml").map_or(file, |folder| if folder.is_empty() { "." } else { folder })),
        None => folder.clone(),
    };
    let Folder::At(folder) = folder else { return Vec::new() };
    let lock = folder.ancestors().find_map(|at| crate::fsio::read_inside(root, at.join("Cargo.lock").to_str()?, MOST_LOCK).ok().flatten());
    lock.map(|text| of_lock(&text)).unwrap_or_default()
}

fn manifest_path(command: &Command) -> Option<&str> {
    let mut words = command.args.iter().map(String::as_str).take_while(|word| *word != "--");
    while let Some(word) = words.next() {
        if word == "--manifest-path" {
            return words.next();
        }
        if let Some(value) = word.strip_prefix("--manifest-path=") {
            return Some(value);
        }
    }
    None
}

/// The git repositories of a `Cargo.lock`, in the order of their addresses.
pub fn of_lock(text: &str) -> Vec<Repository> {
    let table: toml::Table = text.parse().unwrap_or_default();
    let mut found: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for package in table.get("package").and_then(toml::Value::as_array).into_iter().flatten() {
        let word = |key: &str| package.get(key).and_then(toml::Value::as_str);
        let (Some(name), Some(source)) = (word("name"), word("source")) else { continue };
        let Some(address) = source.strip_prefix("git+") else { continue };
        let address = address.split(['?', '#']).next().unwrap_or(address);
        found.entry(crate::ci_watch::without_login(address)).or_default().push(name);
    }
    let of = |(address, mut names): (String, Vec<&str>)| {
        names.sort_unstable();
        names.first().map(|first| Repository { address, package: (*first).to_string(), packages: names.len() })
    };
    found.into_iter().filter_map(of).take(MOST_REPOSITORIES).collect()
}

#[cfg(test)]
#[path = "cargo_git_test.rs"]
mod tests;
