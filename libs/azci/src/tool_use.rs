//! `--tool NAME`: a program of the tool store inside a job.
//!
//! It comes from the user's own store, else from the local cache, which fills itself from
//! the master. Its file is kept in `<root>/tools` under its digest. A node gets the file
//! from the machine that starts the run, never from a store.

use std::{
    fs,
    io::Read,
    path::PathBuf,
    process::Stdio,
};

use crate::{
    bundled::Bundled,
    catalogue::Catalogue,
    engine::Runtime,
    guest_ca,
    job::Store,
    mesh::settings,
    node::Node,
    replicate::{self, Setup},
    secrets::Wanted,
    tools_list::{self, Guard},
};

/// A file sent to a node that is larger than this is refused.
const LARGEST_TOOL: u64 = crate::encoding::LARGEST_PLAIN;

/// A tool a job uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Used {
    /// The name of the command, if the file is a single program.
    pub name: String,
    /// `sha384:<hex>` of the file.
    pub digest: String,
    /// A package (`.webc`), else a single program (`.wasm`).
    pub package: bool,
}

impl Used {
    pub fn to_text(&self) -> String {
        let kind = if self.package { "webc" } else { "wasm" };
        format!("{kind}:{}:{}", self.name, self.digest)
    }

    /// Takes only what can stand in a file name and in a manifest.
    pub fn parse(text: &str) -> Option<Used> {
        let (kind, rest) = text.split_once(':')?;
        let (name, digest) = rest.split_once(':')?;
        let package = match kind {
            "webc" => true,
            "wasm" => false,
            _ => return None,
        };
        let hex = digest.strip_prefix("sha384:")?;
        let plain = !name.is_empty()
            && !name.starts_with('.')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c));
        let whole = hex.len() == 96 && hex.chars().all(|c| c.is_ascii_hexdigit());
        (plain && whole).then(|| Used {
            name: name.to_string(),
            digest: digest.to_string(),
            package,
        })
    }

    /// `sha384-<hex>`
    pub(crate) fn file_name(&self) -> String {
        self.digest.replace(':', "-")
    }
}

pub(crate) fn folder(store: &Store) -> PathBuf {
    store.root.join("tools")
}

/// The file of the tool on this machine: its plain bytes.
pub(crate) fn blob(store: &Store, used: &Used) -> PathBuf {
    folder(store).join("blobs").join(used.file_name())
}

/// A package every job runs from.
pub struct BasePackage {
    /// The name of the tool in the store.
    pub tool: &'static str,
    /// The name Wasmer asks for it by, and its version: where the file stands in the folder that is given to Wasmer. The
    /// published file does not carry them. `None`: nothing asks for it, and Wasmer gets the file with `--use`, whose programs stand in
    /// front of those of the shell.
    pub package: Option<&'static str>,
    pub version: &'static str,
    /// The target of its row in the store, with the engine that it needs.
    pub target: &'static str,
    /// `sha384:<hex>` of the file that `tools.json` pins by its SHA-256.
    pub digest: &'static str,
}

impl BasePackage {
    /// The version as Wasmer reads it in the folder of the base. The store adds `-r2` to the second build of one version, and for Wasmer
    /// that would be a version before 1.0.26, which it takes only when it is asked for by name.
    fn published(&self) -> &'static str {
        self.version.split_once("-r").map_or(self.version, |(version, _)| version)
    }
}

/// What every runner of GitHub has: bash, the coreutils that its package depends on (`use: wasmer/coreutils@^1.0.19`), in front of them the GNU
/// coreutils (the first ones are uutils with an old libc: no chmod, a file they copy loses its mode, and `nice` always ends with 0), and dash as
/// `sh`. With them come the time zones and /etc/passwd.
pub static BASE: [BasePackage; 4] = [
    BasePackage {
        // its own name in the store: an azci from before takes the highest version of `bash` and refuses one that is not its pin
        tool: "azci-bash",
        package: Some("wasmer/bash"),
        version: "1.0.26-r2",
        target: "wasm32-wasix-e83",
        digest: "sha384:e3ecef0c6f947f22ea8607172cfee544e36b6403963a3c6c83e5f968424a55fe2fd72a4f572327491e0628e66665bd1c",
    },
    BasePackage {
        tool: "coreutils",
        package: Some("wasmer/coreutils"),
        version: "1.0.27",
        target: "wasm32-wasix",
        digest: "sha384:3a0eec50c20787e33d0c0da964c11302eab54a4904222f4b422647efe858805d97739e350efb6b9546d9cd15a620c622",
    },
    BasePackage {
        tool: "wasix-coreutils",
        package: None,
        version: "9.12-r3",
        target: "wasm32-wasix-e83",
        digest: "sha384:fb81bf266e87a121312f7034770dcb4682f52e31babf514de67c9972433071eaba4aeb509f99c2cc8a729cac1c3dcf91",
    },
    BasePackage {
        // sh is dash, as on a runner of GitHub; it stands in front of the sh of bash
        tool: "wasix-dash",
        package: None,
        version: "0.5.13.6-r3",
        target: "wasm32-wasix-e83",
        digest: "sha384:ba635390eea512444a082ddd4ff32304fedd87c536276830fb4ccb49c2ba957a9e07ef94b6d2a230973743e48209ae9a",
    },
];

/// The base package that this tool is: a package of the name and the digest that the base pins.
pub fn base_of(used: &Used) -> Option<&'static BasePackage> {
    BASE.iter().find(|base| used.package && base.tool == used.name && base.digest == used.digest)
}

pub fn is_base(used: &Used) -> bool {
    base_of(used).is_some()
}

/// Whether Wasmer finds the package in the folder of the base, and is not given it with `--use`.
pub fn in_registry(used: &Used) -> bool {
    base_of(used).is_some_and(|base| base.package.is_some())
}

/// The base that the names do not have.
fn base_besides(names: &[String]) -> Vec<&'static BasePackage> {
    BASE.iter().filter(|base| !names.iter().any(|named| named == base.tool)).collect()
}

/// The variable that lets a job go on with the registry of Wasmer as the source of bash and coreutils.
pub const BASE_REGISTRY: &str = "AZCI_BASE_REGISTRY";

/// [`fetch`] for the tools a job names, and after them the base the job runs from (what the job names of it is not
/// fetched twice). A base that the store lacks, or that differs from the pinned file, ends the job with a named blocker,
/// whether the store is the user's own or the master. `AZCI_BASE_REGISTRY=1` is the one way on: Wasmer asks its registry.
/// The base is fetched by its exact version: a newer build in the store is for a newer azci. The certificate authorities come last: the
/// newest list there is ([`guest_ca::bring`]).
pub fn fetch_for_job(store: &Store, names: &[String], wanted: &mut Wanted) -> Result<Vec<Used>, String> {
    // the shell of a job is the one of the base: `--tool bash` names what is there
    let names: Vec<String> = names.iter().filter(|name| *name != "bash" && *name != guest_ca::NAME).cloned().collect();
    if let Some(line) = replicate::own_store_line() {
        eprintln!("tools: {line}");
    }
    let mut tools = fetch(store, &names, wanted)?;
    let setup = Setup::from_env()?;
    let brought = base_besides(&names).into_iter().map(|base| bring_base(store, &setup, base)).collect::<Result<Vec<Used>, String>>();
    settle_base(brought, setup.own.is_some(), registry_allowed(), &mut tools)?;
    let say = &mut |line: String| eprintln!("tools: {line}");
    replicate::refresh_list(&setup, say);
    let guard = replicate::guard_by(&setup, tools_list::Rules::of(&settings::load(store)));
    tools.push(guest_ca::bring(store, &setup, &Bundled, &guard, say)?);
    Ok(tools)
}

/// Whether the user lets a job run from the bash and coreutils that Wasmer asks its registry for.
pub fn registry_allowed() -> bool {
    std::env::var_os(BASE_REGISTRY).is_some_and(|value| value == "1")
}

/// The command of a job that came from another machine, without the line for machines of an older azci: this one starts a job from its own
/// base only, and the command is shown and logged as the person wrote it.
pub fn received_command(command: &str) -> String {
    command.strip_prefix(SHELL_CHECK).unwrap_or(command).to_string()
}

/// One package of the base from the store: the build that the pin names, with the digest that the pin names.
fn bring_base(store: &Store, setup: &Setup, base: &BasePackage) -> Result<Used, String> {
    let build = (base.tool, base.version, base.target);
    let found = replicate::bring_build(setup, &Bundled, build, &folder(store), &mut |line| eprintln!("tools: {line}"))?
        .ok_or_else(|| format!("the tool store has no {} {}", base.tool, base.version))?;
    let used = Used { package: found.file.ends_with(".webc"), name: found.tool.name, digest: found.digest };
    if is_base(&used) {
        Ok(used)
    } else {
        Err(format!("the tool store has {} {} as {}, and a job runs from the file {}", base.tool, base.version, used.digest, base.digest))
    }
}

/// The first line of a job that another machine runs, and of one that runs from the registry of Wasmer: it ends the job when the shell there loses the
/// failures of a pipeline (every bash of this base before azci-bash 1.0.26 did), because each result of such a shell may be a false pass.
/// An azci from before does not know the base that comes with the job and starts its own.
pub const SHELL_CHECK: &str = "( set -o pipefail; false | true ) && { echo 'AzCI: the shell of this machine loses the failures of a pipeline, so the job is not run. Update azci on this machine.' >&2; exit 125; } || :\n";

/// The command of a job as it goes to another machine.
pub fn handed_command(command: &str) -> String {
    if crate::native_linux::is_step(command) {
        command.to_string()
    } else {
        format!("{SHELL_CHECK}{command}")
    }
}

/// What the fetch of the base means for the job: the files join the tools of the job, a failure ends the job with a blocker,
/// and only `registry_ok` lets the job go on with the registry of Wasmer.
fn settle_base(brought: Result<Vec<Used>, String>, own: bool, registry_ok: bool, tools: &mut Vec<Used>) -> Result<(), String> {
    match brought {
        Ok(brought) => tools.extend(brought),
        Err(why) if own => return Err(format!("{why}\nonly your tool store is asked, and a job runs from its bash and coreutils")),
        Err(why) if registry_ok => {
            eprintln!("tools: {why}");
            eprintln!("tools: {BASE_REGISTRY}=1: the job runs from the bash and coreutils that Wasmer asks its registry for, with the network and their latest versions");
        }
        Err(why) => {
            return Err(format!(
                "{why}\nblocker base-pin-unavailable: a job runs from the bash and coreutils of the tool store, pinned by digest; {BASE_REGISTRY}=1 lets Wasmer ask its registry for their latest versions"
            ));
        }
    }
    Ok(())
}

/// The folder that is given to Wasmer as a registry with the packages of the base, laid out as it reads them
/// (`<package>/<version>.webc`, for example `wasmer/bash/1.0.26.webc`). The files are links to those of the tool store,
/// or copies where a link is not possible. Made once for these two files.
pub fn registry(store: &Store, files: &[(&BasePackage, &Used)]) -> Result<PathBuf, String> {
    let key: Vec<String> = files.iter().map(|(_, used)| used.digest.trim_start_matches("sha384:").chars().take(16).collect()).collect();
    let root = folder(store).join("registry").join(key.join("-"));
    for (base, used) in files {
        let Some(package) = base.package else { continue };
        let file = root.join(package).join(format!("{}.webc", base.published()));
        if file.is_file() {
            continue;
        }
        let blob = blob(store, used);
        if !blob.is_file() {
            return Err(format!("the file of the tool {} is not on this machine", used.name));
        }
        let failed = |e: std::io::Error| format!("preparing the registry of the base: {e}");
        let there = file.parent().ok_or("the registry has no folder")?;
        fs::create_dir_all(there).map_err(failed)?;
        // under a name of its own until it is whole
        let part = there.join(format!("{}.{}.part", base.published(), std::process::id()));
        if fs::hard_link(&blob, &part).is_err() {
            fs::copy(&blob, &part).map_err(failed)?;
        }
        fs::rename(&part, &file).map_err(failed)?;
    }
    Ok(root)
}

/// The tools behind the names, with their files on this machine. Says what is patched,
/// before anything runs, and notes in `wanted` which variables they read.
/// A tool of the master is taken when the signed list names it; the base of every job is pinned by digest and stands on its pins.
pub fn fetch(store: &Store, names: &[String], wanted: &mut Wanted) -> Result<Vec<Used>, String> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let setup = Setup::from_env()?;
    replicate::refresh_list(&setup, &mut |line| eprintln!("tools: {line}"));
    let guard = replicate::guard_by(&setup, tools_list::Rules::of(&settings::load(store)));
    say_old_list(&setup);
    let brought = replicate::bring_with(&setup, &Bundled, names, &folder(store), &guard, &mut |line| {
        eprintln!("tools: {line}")
    })?;
    let mut tools = Vec::new();
    for found in brought {
        let tool = found.tool;
        eprintln!("tools: this run uses {} {}", tool.name, tool.version);
        for warning in tool.warnings() {
            eprintln!("{warning}");
        }
        let reads = tool.variables.into_iter().map(|v| (v, tool.name.clone()));
        wanted.read_by_tools.extend(reads);
        let used = Used {
            package: found.file.ends_with(".webc"),
            name: tool.name,
            digest: found.digest,
        };
        if Used::parse(&used.to_text()).is_none() {
            return Err(format!("{:?} cannot be the name of a command", used.name));
        }
        tools.push(used);
    }
    Ok(tools)
}

/// The `wasmer.toml` of a tool that is a single program: a command of its name, and one for each program that the tool installs
/// (`gpg` for gpg-sign, `ruff` for wasix-ruff).
fn manifest(tool: &str) -> String {
    let mut text = "[package]\nname = \"azci/tool\"\nversion = \"0.1.0\"\n\
         description = \"a tool of the azci tool store\"\n\n\
         [[module]]\nname = \"program\"\nsource = \"program.wasm\"\n"
        .to_string();
    let programs = Catalogue::programs_of(tool).iter().copied().filter(|program| *program != tool);
    for command in std::iter::once(tool).chain(programs) {
        text.push_str(&format!("\n[[command]]\nname = \"{command}\"\nmodule = \"program\"\nrunner = \"wasi\"\n"));
    }
    text
}

/// What `wasmer run --use` takes for a tool: its package. For a single program one is
/// built, once.
pub fn package(store: &Store, engine: &dyn Runtime, used: &Used) -> Result<PathBuf, String> {
    let blob = blob(store, used);
    if !blob.is_file() {
        return Err(format!("the file of the tool {} is not on this machine", used.name));
    }
    let ready = folder(store).join("ready");
    // the package of a single program carries the names of its commands: `2` is the form that can have more than one
    let form = if used.package { "" } else { "2-" };
    let key = format!("{}-{form}{}", used.name, used.file_name());
    let package = ready.join(format!("{key}.webc"));
    if package.is_file() {
        return Ok(package);
    }
    let failed = |e: std::io::Error| format!("preparing the tool {}: {e}", used.name);
    let work = ready.join(format!("{key}.{}", std::process::id()));
    fs::create_dir_all(&work).map_err(failed)?;
    let made = work.join("made.webc");
    if used.package {
        fs::copy(&blob, &made).map_err(failed)?;
    } else {
        let source = work.join("source");
        fs::create_dir_all(&source).map_err(failed)?;
        fs::copy(&blob, source.join("program.wasm")).map_err(failed)?;
        fs::write(source.join("wasmer.toml"), manifest(&used.name)).map_err(failed)?;
        let watch = crate::host_panic::Watch::new()?;
        let reach = crate::engine_lock::Reach { write: vec![work.clone()], kept: crate::engine_lock::Kept::here(store)?, ..crate::engine_lock::Reach::nothing(crate::engine_lock::Lock::of(store)?) };
        let mut start = engine.command(&["package".to_string(), "build".to_string(), "--out".to_string(), made.display().to_string(), source.display().to_string()], &reach)?;
        watch.give(start.command());
        // the engine makes its folders where these name them
        start.command().envs(crate::engine_lock::OWN_FOLDERS.iter().map(|(name, folder)| (name, work.join(folder))));
        let out = start.output().map_err(failed)?;
        // a panic of the engine fails the build whatever its exit code
        if let Some(reason) = crate::host_panic::reason_in_output(&String::from_utf8_lossy(&out.stderr), watch.tag()) {
            return Err(format!("preparing the tool {}: {reason}", used.name));
        }
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            return Err(format!("preparing the tool {}: {}", used.name, why.trim()));
        }
    }
    fs::rename(&made, &package).map_err(failed)?;
    let _ = fs::remove_dir_all(&work);
    Ok(package)
}

/// Puts the files of the tools on a node that does not have them yet.
pub fn give(node: &Node, store: &Store, tools: &[Used]) -> Result<(), String> {
    give_heard(node, store, tools, &mut |_, _| {})
}

/// [`give`], and for each tool `heard(already_there, milliseconds)`: how long the question took when the node had
/// it, how long the question and the sending took when it had not.
pub fn give_heard(node: &Node, store: &Store, tools: &[Used], heard: &mut dyn FnMut(bool, u64)) -> Result<(), String> {
    for used in tools {
        let began = std::time::Instant::now();
        let ssh = |e: std::io::Error| format!("ssh: {e}");
        let there = node
            .azci(&["__has-tool".to_string(), used.to_text()])
            .stdin(Stdio::null())
            .output()
            .map_err(ssh)?;
        if there.status.success() && there.stdout.starts_with(b"yes") {
            heard(true, began.elapsed().as_millis() as u64);
            continue;
        }
        let file = blob(store, used);
        let file = fs::File::open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let sent = node
            .azci(&["__take-tool".to_string(), used.to_text()])
            .stdin(file)
            .status()
            .map_err(ssh)?;
        if !sent.success() {
            return Err(format!("the tool {} did not reach {}", used.name, node.name));
        }
        heard(false, began.elapsed().as_millis() as u64);
    }
    Ok(())
}

fn say_old_list(setup: &Setup) {
    if setup.own.is_some() {
        return;
    }
    if let Some(line) = tools_list::old_look(&setup.cache, crate::clock::now_s()) {
        eprintln!("warning: {line}");
    }
}

/// The tools of a job that another machine sends, judged by the signed list of this machine before the job starts: the pinned base stands
/// on its pins, and so does the list of authorities that this azci carries, unless the signed list has withdrawn it; every other file has
/// to be on the list.
pub fn judge_handed(store: &Store, tools: &[Used]) -> Result<(), String> {
    if tools.iter().any(guest_ca::is_own) {
        // the kept list answers, no network is asked
        guest_ca::still_good(&replicate::guard_by(&Setup::from_env()?, tools_list::Rules::of(&settings::load(store))))?;
    }
    let handed: Vec<&Used> = tools.iter().filter(|used| !is_base(used) && !guest_ca::is_own(used)).collect();
    if handed.is_empty() {
        return Ok(());
    }
    let setup = Setup::from_env()?;
    replicate::refresh_list(&setup, &mut |line| eprintln!("tools: {line}"));
    say_old_list(&setup);
    judge_with(&replicate::guard_by(&setup, tools_list::Rules::of(&settings::load(store))), &handed)
}

fn judge_with(guard: &Guard, handed: &[&Used]) -> Result<(), String> {
    handed.iter().try_for_each(|used| guard.handed(&used.name, &used.digest))
}

/// `__has-tool`, on a node.
pub fn has(store: &Store, used: &Used) -> bool {
    blob(store, used).is_file()
}

/// `__take-tool`, on a node: the file comes over `from` and is kept if it has its digest.
pub fn take(store: &Store, used: &Used, from: impl Read) -> Result<(), String> {
    let blob = blob(store, used);
    let failed = |e: std::io::Error| format!("{}: {e}", blob.display());
    fs::create_dir_all(folder(store).join("blobs")).map_err(failed)?;
    let part = blob.with_extension(format!("{}.part", std::process::id()));
    let mut file = fs::File::create(&part).map_err(failed)?;
    std::io::copy(&mut from.take(LARGEST_TOOL), &mut file).map_err(failed)?;
    drop(file);
    let found = replicate::sha384_of(&part)?;
    if found != used.digest {
        let _ = fs::remove_file(&part);
        return Err(format!("what arrived of {} does not have its digest: it has {found} and the pinned digest is {}", used.name, used.digest));
    }
    fs::rename(&part, &blob).map_err(failed)
}

#[cfg(test)]
#[path = "tool_use_test.rs"]
mod tests;
