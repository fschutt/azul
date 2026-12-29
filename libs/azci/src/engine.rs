//! The program that runs the guest of a job. Everything of AzCI that starts the engine or asks it something goes through
//! [`Runtime`]. There is one engine today, the `wasmer` command line in a child process of its own ([`WasmerChild`]). Another one,
//! Wasmer linked into this program and started as `azci __run <job>` in a child of its own, takes the place of [`Runtime::command`]
//! and nothing else of AzCI changes: the supervisor still has a process to watch, to kill and to measure, and the relays still read
//! its two streams.
//!
//! The name of the trait is not `Engine`: that is the choice of backend of a job (`job::Engine`, Cranelift, Singlepass, LLVM, V8).

use std::path::{Path, PathBuf};

use crate::{
    engine_embedded::WasmerEmbedded,
    engine_lock::{Lock, Reach, Setting, Start},
    job::{Engine as Backend, Store},
    runtime,
    tool_use::Used,
};

/// What AzCI needs of the engine.
pub trait Runtime {
    /// What `--version` prints, for example `wasmer 7.6.0`. An error says why the engine does not run.
    fn version(&self) -> Result<String, String>;
    /// Whether the engine knows a feature of its command line, by the name of the feature (`napi`, `volume-ro`). An error says why not.
    fn has(&self, feature: &str) -> Result<bool, String>;
    /// The process that runs the guest with these arguments (`run ...`, `package build ...`), behind the lock that `reach` asks for: there is no
    /// way to an engine without one. The caller sets its streams, adds the variables that this run needs, and starts it.
    fn command(&self, args: &[String], reach: &Reach) -> Result<Start, String>;
    /// The file of the engine, where its patch set and its cache of compiled modules are looked up beside it.
    fn program(&self) -> &Path;
    /// The patch set the compiled modules of the tool store are keyed by, when this engine is the one they were made for.
    /// `None`: no compiled module of the store is looked up for it.
    fn patch_set(&self, store: &Store) -> Option<String> {
        let _ = store;
        None
    }
    /// Whether the engine must never work on a compiled module of the store itself: it is given a link to the file, and the file is
    /// checked after the run. The binary engine takes the file, as it always did.
    fn keeps_stored(&self) -> bool {
        false
    }
    /// The folder in which the engine keeps its compiled modules, when it has one of its own. `None`: the one of Wasmer
    /// (`WASMER_CACHE_DIR`, `WASMER_DIR`, the home folder).
    fn cache_dir(&self) -> Option<PathBuf> {
        None
    }
}

/// The `wasmer` command line, started as a child process for each run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmerChild {
    program: PathBuf,
}

impl WasmerChild {
    pub fn new(program: impl Into<PathBuf>) -> WasmerChild {
        WasmerChild { program: program.into() }
    }
}

impl Runtime for WasmerChild {
    fn version(&self) -> Result<String, String> {
        version_of(self)
    }

    fn has(&self, feature: &str) -> Result<bool, String> {
        knows(self, feature)
    }

    fn command(&self, args: &[String], reach: &Reach) -> Result<Start, String> {
        Start::new(&self.program, args, None, reach)
    }

    fn program(&self) -> &Path {
        &self.program
    }

    fn patch_set(&self, store: &Store) -> Option<String> {
        runtime::patch_set_of(store, &self.program)
    }
}

/// Asks the engine about itself, for example `wasmer --version`. No WebAssembly program runs, so on a machine without a lock the question is asked all the
/// same: the state of the machine names the engine, and says that its jobs are refused.
fn ask(engine: &dyn Runtime, args: &[&str]) -> Result<std::process::Output, String> {
    // the engines of the tests are shell scripts, which start other programs
    let lock = if cfg!(test) { Lock::Off } else { Lock::with(Setting::On).unwrap_or(Lock::Off) };
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    engine.command(&args, &Reach::nothing(lock))?.output().map_err(|e| format!("{}: {e}", engine.program().display()))
}

/// What the engine answers to `--version`.
pub(crate) fn version_of(engine: &dyn Runtime) -> Result<String, String> {
    let out = ask(engine, &["--version"])?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).lines().map(str::trim).filter(|line| !line.is_empty()).take(3).collect::<Vec<_>>().join(" ");
        return Err(format!("{}: {}", out.status, crate::textfmt::head(&said, 400)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether the engine has a feature: the flag of the feature is in its help.
pub(crate) fn knows(engine: &dyn Runtime, feature: &str) -> Result<bool, String> {
    let flag = match feature {
        "napi" => "--experimental-napi",
        // ours, so a Wasmer that AZCI_WASMER names may lack them: mounts that a guest only reads; every connection of the guest led to one address
        // of this machine; a loopback of their own for the guests of a job
        "volume-ro" => "--volume-ro",
        "net-via" => "--net-via",
        "net-loopback" => "--net-loopback",
        other => return Err(format!("unknown engine feature {other:?}")),
    };
    let out = ask(engine, &["run", "--help"])?;
    Ok(String::from_utf8_lossy(&out.stdout).contains(flag))
}

/// Which engine runs the guests: the `wasmer` of the tool store as a child process, or the Wasmer inside this program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Binary,
    Embedded,
}

/// What runs the guests when nobody chose: the Wasmer inside this program when the build has one (`--profile azci-embedded --features
/// embedded`), else the `wasmer` of the tool store. `AZCI_ENGINE=binary` takes the store's one in every build.
pub const DEFAULT: Choice = if crate::engine_embedded::BUILT_IN { Choice::Embedded } else { Choice::Binary };

impl Choice {
    /// The word of the choice, as `AZCI_ENGINE` names it.
    pub fn name(self) -> &'static str {
        match self {
            Choice::Binary => "binary",
            Choice::Embedded => "embedded",
        }
    }

    /// The engine in effect: the choice in `AZCI_ENGINE`, else the default. An unreadable value is the default here; the run itself says so.
    pub fn in_effect() -> Choice {
        Choice::parse(asked().as_deref()).unwrap_or(DEFAULT)
    }
}

/// What the environment of azci asks for: `AZCI_ENGINE`, else `binary` where `AZCI_WASMER` names a program, which nothing else would run.
fn asked() -> Option<String> {
    asked_by(std::env::var("AZCI_ENGINE").ok(), std::env::var_os("AZCI_WASMER"))
}

fn asked_by(engine: Option<String>, wasmer: Option<std::ffi::OsString>) -> Option<String> {
    let program = || wasmer.filter(|named| !named.is_empty()).map(|_| Choice::Binary.name().to_string());
    engine.filter(|named| !named.trim().is_empty()).or_else(program)
}

impl Choice {
    /// The choice named in `AZCI_ENGINE` (`binary` or `embedded`); an unnamed choice is the default.
    pub fn parse(named: Option<&str>) -> Result<Choice, String> {
        match named.map(str::trim) {
            None | Some("") => Ok(DEFAULT),
            Some("binary") => Ok(Choice::Binary),
            Some("embedded") => Ok(Choice::Embedded),
            Some(other) => Err(format!("AZCI_ENGINE={other}: the engines are binary and embedded")),
        }
    }
}

/// The engine for a job on `backend`. `wasmer` is the binary of the tool store, which stays the engine of everything the embedded one
/// cannot run: an LLVM or a V8 job. A choice of `embedded` that this build cannot serve is an error, never a silent fall back.
pub fn select(choice: Choice, backend: Backend, wasmer: PathBuf, store: &Store) -> Result<Box<dyn Runtime>, String> {
    if choice == Choice::Embedded {
        let engine = WasmerEmbedded::new(store)?;
        if matches!(backend, Backend::Cranelift | Backend::Singlepass) {
            return Ok(Box::new(engine));
        }
        eprintln!(
            "AzCI: the Wasmer inside AzCI has Cranelift and Singlepass, this job runs on {}: the Wasmer of the tool store runs it",
            backend.name()
        );
    }
    Ok(Box::new(WasmerChild::new(wasmer)))
}

/// [`select`] with the choice in `AZCI_ENGINE`.
pub fn select_from_env(backend: Backend, wasmer: PathBuf, store: &Store) -> Result<Box<dyn Runtime>, String> {
    select(Choice::parse(asked().as_deref())?, backend, wasmer, store)
}

/// Whether a job with these tools needs an engine with N-API: node is one, and npm, npx and yarn come with it.
pub(crate) fn needs_napi(tools: &[Used]) -> bool {
    tools.iter().any(|tool| tool.name == "node")
}

/// The choice for a job with these tools. The Wasmer inside AzCI has no N-API, so where nobody chose, such a job gets the Wasmer of the tool store.
fn choice_for(named: Option<&str>, default: Choice, tools: &[Used]) -> Result<Choice, String> {
    match named.map(str::trim) {
        None | Some("") if needs_napi(tools) => Ok(Choice::Binary),
        None | Some("") => Ok(default),
        named => Choice::parse(named),
    }
}

/// [`select_from_env`] for a job with these tools.
pub fn select_for(backend: Backend, tools: &[Used], wasmer: PathBuf, store: &Store) -> Result<Box<dyn Runtime>, String> {
    select(choice_for(asked().as_deref(), DEFAULT, tools)?, backend, wasmer, store)
}

#[cfg(test)]
#[path = "engine_test.rs"]
mod tests;
