//! The cargo and the rustc of the person, asked by `azci cache pull` which toolchain this machine has and what a package depends on.
//!
//! Both read settings in the folder where they start and in every folder above it: `.cargo/config.toml` can name a `rustc-wrapper`, and
//! `rust-toolchain.toml` a toolchain by its path. In a checkout of somebody else these are programs of its author. So both start in a folder of the
//! system, where only its administrator writes. The name of the toolchain that the checkout wants is read here and given to them as `RUSTUP_TOOLCHAIN`.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_run_program::{Cap, End, Env, NotStarted, Output, Program, Ran, Run, Time, NETWORK, SYSTEM};

/// The most bytes of a `rust-toolchain.toml`.
const LARGEST: u64 = 64 << 10;
/// The most bytes of an answer. `cargo metadata` prints some megabytes for a large workspace.
const LARGEST_ANSWER: usize = 256 << 20;
/// rustup can fetch the toolchain first.
const LIMIT: Duration = Duration::from_secs(600);
/// Where cargo and rustup keep their files, and the toolchain that the person chose for this terminal.
static OF_RUST: [&str; 3] = ["CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN"];
static FILES: [&str; 2] = ["rust-toolchain", "rust-toolchain.toml"];

/// The toolchain that a folder asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pinned {
    /// None: the one that the person uses everywhere.
    Nowhere,
    /// Its name, like `1.90.0` or `nightly-2026-11-01`.
    Named(String),
}

/// cargo and rustc for the questions about one folder.
#[derive(Clone, Debug)]
pub struct Rust {
    cargo: PathBuf,
    rustc: PathBuf,
    pinned: Pinned,
    here: PathBuf,
}

impl Rust {
    /// For the folder `here`. The person can name other programs in `CARGO` and `RUSTC`.
    pub fn of(get: &dyn Fn(&str) -> Option<String>, here: &Path) -> Result<Rust, String> {
        let program = |variable: &str, name: &str| {
            let named = PathBuf::from(get(variable).filter(|text| !text.is_empty()).unwrap_or_else(|| name.to_string()));
            // a name is looked for in PATH, and a path is one of the folder where the person is
            if named.components().count() > 1 { here.join(named) } else { named }
        };
        let pinned = if get("RUSTUP_TOOLCHAIN").is_some_and(|name| !name.is_empty()) { Pinned::Nowhere } else { pinned(here)? };
        Ok(Rust { cargo: program("CARGO", "cargo"), rustc: program("RUSTC", "rustc"), pinned, here: here.to_path_buf() })
    }

    fn start(&self, program: &Path, args: &[&str]) -> Result<Ran, NotStarted> {
        let program = if program.components().count() > 1 { Program::file(std::path::absolute(program).unwrap_or_else(|_| program.to_path_buf())) } else { Program::OnPath(program.display().to_string().into()) };
        let run = Run::new(program, args, Env::ours(&[SYSTEM, NETWORK, &OF_RUST]), Time::AtMost(LIMIT)).folder(of_the_system()).out(Output::Kept(Cap::first(LARGEST_ANSWER).ends_over()));
        let run = match &self.pinned {
            Pinned::Named(name) => run.variable("RUSTUP_TOOLCHAIN", name),
            Pinned::Nowhere => run,
        };
        run.run()
    }

    /// What rustc prints for these arguments.
    pub fn rustc(&self, args: &[&str]) -> Result<String, String> {
        let ran = self.start(&self.rustc, args).map_err(|why| why.to_string())?;
        if ran.went_well() { Ok(ran.out.text().into_owned()) } else { Err(format!("{} {} {}", self.rustc.display(), args.join(" "), ran.end)) }
    }

    /// The answer of `cargo metadata` about the package or the workspace of the folder.
    pub fn metadata(&self) -> Result<String, String> {
        let shown = self.cargo.display().to_string();
        let manifest = self.here.ancestors().map(|folder| folder.join("Cargo.toml")).find(|file| file.is_file()).ok_or_else(|| format!("--graph: no Cargo.toml in {} or in a folder above it", self.here.display()))?;
        let manifest = manifest.to_str().ok_or_else(|| format!("--graph: {}: the path is not text", manifest.display()))?;
        let ran = self
            .start(&self.cargo, &["metadata", "--offline", "--format-version", "1", "--manifest-path", manifest])
            .map_err(|e| format!("--graph runs {shown} metadata and {shown} did not start ({e}); `azci cache pull --lock FILE` reads the packages of a Cargo.lock instead"))?;
        match ran.end {
            End::Code(0) => Ok(ran.out.text().into_owned()),
            End::Code(_) => Err(crate::cache_pull::graph_failure(&shown, &ran.err.text())),
            // it says nothing about the packages when somebody else ended it
            End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => Err(format!("--graph: {shown} metadata {}", ran.end)),
        }
    }
}

/// A folder where only the administrator writes, and with it every folder above it.
fn of_the_system() -> PathBuf {
    if cfg!(windows) { azlin_run_program::windows_folder() } else { PathBuf::from("/") }
}

/// Reads the file that rustup would read for the folder `here`: the first one there or above it.
fn pinned(here: &Path) -> Result<Pinned, String> {
    let Some(file) = here.ancestors().flat_map(|folder| FILES.map(|name| folder.join(name))).find(|file| file.is_file()) else { return Ok(Pinned::Nowhere) };
    let text = crate::fsio::read_text_capped(&file, LARGEST)?;
    channel(&text).map_err(|why| format!("{}: {why}. In another folder `azci cache pull --lock {}` copies the packages of this one", file.display(), here.join("Cargo.lock").display()))
}

/// The name in the text of a `rust-toolchain.toml`, or in the one line of the older `rust-toolchain`.
fn channel(text: &str) -> Result<Pinned, String> {
    let is_name = |name: &str| name.len() <= 100 && name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    let line = text.trim();
    if is_name(line) {
        return Ok(Pinned::Named(line.to_string()));
    }
    let table = text.parse::<toml::Table>().map_err(|_| "it is no toolchain file".to_string())?;
    let Some(toolchain) = table.get("toolchain").and_then(toml::Value::as_table) else { return Err("it has no [toolchain]".to_string()) };
    if toolchain.contains_key("path") {
        return Err("it names a toolchain by its path, and azci starts none out of a checkout".to_string());
    }
    match toolchain.get("channel").map(|name| name.as_str().filter(|name| is_name(name))) {
        None => Ok(Pinned::Nowhere),
        Some(Some(name)) => Ok(Pinned::Named(name.to_string())),
        Some(None) => Err("its channel is no name of a toolchain, like 1.90.0".to_string()),
    }
}

#[cfg(test)]
#[path = "cache_pull_rust_test.rs"]
mod tests;
