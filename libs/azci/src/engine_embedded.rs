//! Wasmer inside this program. The engine of the tool store, the fork of Wasmer at one commit (`ENGINE_REV`), is linked as a library
//! (feature `embedded`, Cranelift and Singlepass only: LLVM stays in `azci-build`). It is not run in the process of AzCI: the
//! supervisor starts this same file with the name `azci-wasmer` as `argv[0]` and the arguments of `wasmer`, and `main` hands such a
//! start to [`serve`]. So the supervisor still has a process to watch, to kill and to measure, a guest that crashes takes no
//! node agent with it, and the command line is the one of the binary engine, every flag with the same meaning. A link or a copy of
//! this file named `azci-wasmer` is a `wasmer` too: `azci regress run --engine <it>` runs the cases against it.
//!
//! The compiled modules the tool store holds are loaded as the binary engine loads them, and the key is the same: the module, the
//! version, the patch set (the one of the patches of `tools.json`, which is the one of the commit), the compiler family, the settings,
//! the target and the CPU baseline. A module with no artifact for this machine is compiled here with Cranelift, as the binary engine
//! does it. The engine keeps its compiled modules in a folder of its own, named by its version, its patch set and the CPU
//! baseline, so a module it compiles or replaces never lands in the cache of the binary engine, and the cache of the binary engine
//! never holds what this one compiled.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

use serde_json::Value;

use crate::{
    artifact::Machine,
    engine::Runtime,
    job::Store,
    replicate,
    runtime::{MANIFEST, WASMER_VERSION},
};

/// The name the engine process runs under (`argv[0]`).
pub const ARG0: &str = "azci-wasmer";

/// The commit of the fork of Wasmer in `Cargo.toml` (a test holds the two together). It is the sixteen-patch commit 8653a67f00 of the fork plus eight commits
/// that apply `seek-pipe-espipe.patch`, `stdio-isatty.patch`, `argv-bytes.patch`, `exit-keeps-trap-code.patch`, `join-exit-code.patch`,
/// `host-fs-set-times.patch`, `child-env-list.patch` and `dup2-refuses-preopen.patch` of the tool store. The older chain was written beside the patch files, so its tree is not byte for byte v7.6.0 with
/// the patch files applied (ledger row R6 of the ELF toolchain report); the eight new patch files, applied in order, give exactly the change of the eight commits.
#[cfg(test)]
const ENGINE_REV: &str = "ae60cd11f1b68709848fa016e2284fbc9f2a6dfa";

/// The patch set of that commit as the artifacts of the store name it: the sha384 of the sha384 of each patch file of
/// `tools.json`, one per line. `tools.json` with other patches than the commit has is a new commit to pin.
pub const ENGINE_PATCH_SET: &str = "sha384:87e063e326692637697ce59585cb123bd66fee36f499166f8e571bd0d3b64f91f9e99e66f1e55797ceb2e30c752ef2cc";

/// Whether this build has Wasmer in it. Wasmer ends a guest and takes a trap by unwinding, so a build that aborts on a panic has
/// it linked and cannot use it (`--profile azci-embedded` unwinds).
pub const BUILT_IN: bool = cfg!(all(feature = "embedded", panic = "unwind"));

/// The patch set the artifacts of the store are keyed by for the Wasmer of `manifest`: its patch files, as the manifest lists them.
pub fn patch_set_of_manifest(manifest: &str) -> Option<String> {
    let manifest: Value = serde_json::from_str(manifest).ok()?;
    let wasmer = manifest.get("tools")?.as_array()?.iter().find(|tool| {
        tool.get("name").and_then(Value::as_str) == Some("wasmer") && tool.get("version").and_then(Value::as_str) == Some(WASMER_VERSION)
    })?;
    let patches = wasmer.get("patches")?.as_array()?;
    if patches.is_empty() {
        return None;
    }
    let mut lines = String::new();
    for patch in patches {
        let sha = patch.get("sha384")?.as_str()?;
        if sha.len() != 96 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        lines.push_str(sha);
        lines.push('\n');
    }
    replicate::sha384(|out| out.write_all(lines.as_bytes()).map_err(|e| e.to_string())).ok()
}

/// The folder name of the cache of this engine: the version, the first digits of the patch set, the CPU baseline.
pub fn cache_name(patch_set: &str, baseline: &str) -> String {
    let digits: String = patch_set.strip_prefix("sha384:").unwrap_or(patch_set).chars().take(12).collect();
    format!("wasmer-{WASMER_VERSION}-{digits}-{baseline}")
}

/// Whether a process was started as the engine: its `argv[0]` names `azci-wasmer`, by a path or not.
pub fn is_engine_call(argv0: Option<&OsStr>) -> bool {
    argv0.is_some_and(|name| Path::new(name).file_name() == Some(OsStr::new(ARG0)))
}

/// Runs Wasmer with the arguments this process was started with and ends with its exit code. Wasmer exits the process itself when
/// the guest ends; a start that returns is a run that went well.
///
/// A panic of the engine ends the process at once with 134, on any thread: Wasmer 7.6.0 would end with 0 after a panic of a worker
/// thread, and it calls `exit` itself, so nothing here could wrap its threads. The hook first prints what Rust prints, then the line
/// of a host panic with the tag of the run ([`host_panic::line`]) when the supervisor gave one. An unwind that Wasmer starts to end
/// a guest is no panic and does not reach the hook.
#[cfg(all(feature = "embedded", panic = "unwind"))]
pub fn serve() -> ExitCode {
    use crate::host_panic;
    let tag = std::env::var(host_panic::TAG_ENV).ok().filter(|tag| host_panic::is_tag(tag));
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        if let Some(tag) = &tag {
            let place = info.location().map_or_else(|| "an unknown place".to_string(), |at| format!("{}:{}:{}", at.file(), at.line(), at.column()));
            let payload = info.payload();
            let message = payload.downcast_ref::<&str>().copied().or_else(|| payload.downcast_ref::<String>().map(String::as_str)).unwrap_or("Box<dyn Any>");
            eprintln!("{}", host_panic::line(tag, &place, message));
        }
        eprintln!("AzCI: the engine panicked (host), the run failed");
        std::process::exit(host_panic::PANIC_EXIT);
    }));
    match std::panic::catch_unwind(wasmer_cli::run_cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::from(host_panic::PANIC_EXIT as u8),
    }
}

#[cfg(not(all(feature = "embedded", panic = "unwind")))]
pub fn serve() -> ExitCode {
    if cfg!(feature = "embedded") {
        eprintln!("AzCI: Wasmer is linked into this build, which aborts on a panic and so cannot end a guest: build with --profile azci-embedded");
    } else {
        eprintln!("AzCI: this build has no Wasmer inside (cargo build --profile azci-embedded --features embedded)");
    }
    ExitCode::from(127)
}

/// Whether the first argument is `__run`: `azci __run <arguments of wasmer>` is `azci-wasmer <arguments of wasmer>`.
pub fn is_run_call(first: Option<&OsStr>) -> bool {
    first == Some(OsStr::new("__run"))
}

/// `azci __run <arguments of wasmer>`: this process becomes the engine, with the name `azci-wasmer`, the arguments after `__run`
/// and the process id it has (the supervisor watches that one). It ends only when the engine could not be started.
#[cfg(unix)]
pub fn run_hidden() -> ExitCode {
    let own = match std::env::current_exe() {
        Ok(own) => own,
        Err(why) => {
            eprintln!("AzCI: the file of this program: {why}");
            return ExitCode::from(127);
        }
    };
    let mut command = Command::new(own);
    std::os::unix::process::CommandExt::arg0(&mut command, ARG0);
    command.args(std::env::args_os().skip(2));
    let why = std::os::unix::process::CommandExt::exec(&mut command);
    eprintln!("AzCI: starting the Wasmer inside AzCI: {why}");
    ExitCode::from(127)
}

#[cfg(not(unix))]
pub fn run_hidden() -> ExitCode {
    eprintln!("AzCI: the Wasmer inside AzCI is for Linux and macOS");
    ExitCode::from(127)
}

/// The engine that is this program, started as `azci-wasmer`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmerEmbedded {
    program: PathBuf,
    cache: PathBuf,
}

impl WasmerEmbedded {
    /// The engine of this program, with its cache folder under the data folder of `store`. An error says why this build or this
    /// system has none.
    pub fn new(store: &Store) -> Result<WasmerEmbedded, String> {
        if !BUILT_IN {
            return Err(if cfg!(feature = "embedded") {
                "this AzCI aborts on a panic, so Wasmer inside it cannot end a guest: build with --profile azci-embedded".to_string()
            } else {
                "this AzCI has no Wasmer inside it: build with --profile azci-embedded --features embedded".to_string()
            });
        }
        if !cfg!(unix) {
            return Err("the Wasmer inside AzCI is for Linux and macOS".to_string());
        }
        let program = std::env::current_exe().map_err(|e| format!("the file of this program: {e}"))?;
        let baseline = Machine::here().and_then(|machine| machine.baselines.first().copied()).unwrap_or("base");
        Ok(WasmerEmbedded { cache: store.root.join("engine").join(cache_name(ENGINE_PATCH_SET, baseline)), program })
    }

    /// The process that runs the engine, without arguments.
    fn start(&self) -> Command {
        let mut command = Command::new(&self.program);
        #[cfg(unix)]
        std::os::unix::process::CommandExt::arg0(&mut command, ARG0);
        crate::private::like_the_user(&mut command);
        command
    }
}

impl Runtime for WasmerEmbedded {
    fn version(&self) -> Option<String> {
        let out = self.start().arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// The engine has no N-API (the build of the store has it on x86-64 and not on Arm: V8 is a download at build time).
    fn has(&self, feature: &str) -> Result<bool, String> {
        match feature {
            "napi" | "net-via" => Ok(false),
            "volume-ro" => Ok(true),
            other => Err(format!("unknown engine feature {other:?}")),
        }
    }

    fn command(&self, args: &[String]) -> Command {
        let mut command = self.start();
        command.args(args).env("WASMER_CACHE_DIR", &self.cache);
        command
    }

    fn program(&self) -> &Path {
        &self.program
    }

    fn patch_set(&self, _: &Store) -> Option<String> {
        patch_set_of_manifest(MANIFEST).filter(|set| set == ENGINE_PATCH_SET)
    }

    fn cache_dir(&self) -> Option<PathBuf> {
        Some(self.cache.clone())
    }

    fn keeps_stored(&self) -> bool {
        true
    }
}

#[cfg(test)]
#[path = "engine_embedded_test.rs"]
mod tests;
