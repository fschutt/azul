//! The Wasmer that runs the jobs. AzCI carries none. A machine that has none yet gets it
//! from the tool store, as the build of `wasmer` for its target. A node gets it from the
//! machine that adds it.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use azlin_secrets::Programs;

use crate::{
    engine::{Runtime, WasmerChild},
    job::{now_ms, Store},
    node::Node,
    replicate::{self, Setup},
    runner::run_tool,
};

pub const WASMER_VERSION: &str = "7.6.0";
/// A Wasmer sent to a node that is larger than this is refused.
const LARGEST: u64 = 2 << 30;

/// The target of the Wasmer for a system, as the tool store names it.
pub fn target(os: &str, cpu: &str) -> Option<&'static str> {
    match (os, cpu) {
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-gnu"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        _ => None,
    }
}

/// The official release file for this system and its SHA-256 (the digests of the release).
fn release() -> Result<(&'static str, &'static str), String> {
    release_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// [`release`] for a system. The release has a file for Apple silicon, for Linux on x86_64 and on aarch64 and for Windows, and
/// none for an Intel Mac.
fn release_for(os: &str, arch: &str) -> Result<(&'static str, &'static str), String> {
    match (os, arch) {
        ("macos", "aarch64") => Ok((
            "wasmer-darwin-arm64.tar.gz",
            "d3f071b3c09cf0ba847d0a734ee8da50fe37d4c97d2cea36a7230cf93cbe227a",
        )),
        ("linux", "x86_64") => Ok((
            "wasmer-linux-amd64.tar.gz",
            "82f7efcd2af16a79498d2edde4ea1b6588440c88e7ec82560feea92f6fd5c417",
        )),
        ("linux", "aarch64") => Ok((
            "wasmer-linux-aarch64.tar.gz",
            "e9371a45b30661c78810119b2a130f76762b52562f5a50881d1096e6eb3f0f10",
        )),
        ("macos", "x86_64") => Err(format!(
            "Wasmer {WASMER_VERSION} has no release for an Intel Mac (it has darwin-arm64, linux-amd64, linux-aarch64 and windows): install a Wasmer for this machine and set AZCI_WASMER"
        )),
        (os, arch) => Err(format!(
            "no pinned Wasmer for {os} {arch}: install Wasmer and set AZCI_WASMER"
        )),
    }
}

fn folder(store: &Store) -> PathBuf {
    store.root.join("wasmer").join(WASMER_VERSION)
}

fn binary(store: &Store) -> PathBuf {
    folder(store).join("bin/wasmer")
}

/// One line for each patch of the Wasmer here, kept when it came from the tool store.
fn patches_file(store: &Store) -> PathBuf {
    folder(store).join("patches")
}

/// The line among the patch lines of a build that is not a patch: the patch set of the engine, as the artifacts name it
/// (`Provenance::patch_set`). It travels with the lines and is kept in a file of its own.
const PATCH_SET_LINE: &str = "patch-set ";

fn patch_set_file(store: &Store) -> PathBuf {
    folder(store).join("patch-set")
}

/// The patch set of the Wasmer at `wasmer`, when it is the one AzCI took from the tool store and the record of the store
/// had every patch with its digest. A Wasmer named in `AZCI_WASMER` or taken from the official release has none.
pub fn patch_set_of(store: &Store, wasmer: &Path) -> Option<String> {
    if wasmer != binary(store) {
        return None;
    }
    let text = fs::read_to_string(patch_set_file(store)).ok()?;
    let set = text.trim();
    let whole = set.strip_prefix("sha384:").is_some_and(|hex| hex.len() == 96 && hex.chars().all(|c| c.is_ascii_hexdigit()));
    whole.then(|| set.to_string())
}

fn runs(wasmer: &Path) -> bool {
    WasmerChild::new(wasmer).version().is_some()
}

/// `$AZCI_WASMER`, else AzCI's own Wasmer, which is fetched first if it is not there yet.
/// Says nothing: a job's supervisor and a node call it for every step. A command that the
/// user types asks [`announced`].
pub fn find_wasmer(store: &Store) -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os("AZCI_WASMER").filter(|v| !v.is_empty()) {
        let named = PathBuf::from(named);
        return if runs(&named) {
            Ok(named)
        } else {
            Err(format!("AZCI_WASMER: {} does not run", named.display()))
        };
    }
    let own = binary(store);
    if !own.is_file() {
        fetch(store)?;
    }
    if !runs(&own) {
        return Err(format!("{} does not run on this machine", own.display()));
    }
    Ok(own)
}

/// [`find_wasmer`], and one line on stderr for each patch of a Wasmer that came from the
/// tool store with patches. Patching is never silent.
pub fn announced(store: &Store) -> Result<PathBuf, String> {
    let wasmer = find_wasmer(store)?;
    if wasmer == binary(store) {
        if let Ok(patches) = fs::read_to_string(patches_file(store)) {
            eprint!("{patches}");
        }
    }
    Ok(wasmer)
}

/// A build of Wasmer from the tool store.
struct Build {
    file: PathBuf,
    digest: String,
    /// One line for each of its patches.
    patches: Vec<String>,
}

/// The manifest of the tools. Its `engines` pin the Wasmer of each target by digest.
static MANIFEST: &str = include_str!("../../azci-tools/tools.json");

/// The digest (`sha384:<hex>`) that `manifest` pins for the Wasmer engine of `target`.
fn pinned_in(manifest: &str, target: &str) -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_str(manifest).ok()?;
    let wasmer = manifest.get("tools")?.as_array()?.iter().find(|tool| {
        tool.get("name").and_then(|v| v.as_str()) == Some("wasmer")
            && tool.get("version").and_then(|v| v.as_str()) == Some(WASMER_VERSION)
    })?;
    let hex = wasmer.get("engines")?.get(target)?.get("sha384")?.as_str()?;
    let whole = hex.len() == 96 && hex.chars().all(|c| c.is_ascii_hexdigit());
    whole.then(|| format!("sha384:{hex}"))
}

/// An engine of the store is used only when it is the one that is pinned for its target: the store says what it has, the
/// manifest says what is wanted.
fn of_store(store: &Store, setup: &Setup, target: &str) -> Result<Build, String> {
    of_pinned(store, setup, target, MANIFEST)
}

/// Whether the engine the store gave (`found`) is the pinned one.
fn is_the_pin(pin: &str, found: &str, target: &str) -> Result<(), String> {
    if found == pin {
        return Ok(());
    }
    let short = |digest: &str| digest.chars().take(19).collect::<String>();
    Err(format!(
        "the Wasmer of the tool store for {target} ({}) is not the pinned engine ({}): AZCI_WASMER names a Wasmer of your own",
        short(found),
        short(pin)
    ))
}

fn of_pinned(store: &Store, setup: &Setup, target: &str, manifest: &str) -> Result<Build, String> {
    let Some(pin) = pinned_in(manifest, target) else {
        let how = if target.ends_with("apple-darwin") { "macOS build + upload" } else { "build + upload" };
        return Err(format!("no pinned engine for {target}: build one with azci ({how})"));
    };
    let tools = store.root.join("tools");
    let wanted = ("wasmer", WASMER_VERSION, target);
    let brought = replicate::bring_build(setup, &Programs, wanted, &tools, &mut |line| {
        eprintln!("tools: {line}")
    })?
    .ok_or_else(|| format!("the tool store has no Wasmer {WASMER_VERSION} for {target}"))?;
    is_the_pin(&pin, &brought.digest, target)?;
    let mut patches = brought.tool.warnings();
    if let Some(set) = brought.tool.provenance.patch_set() {
        patches.push(format!("{PATCH_SET_LINE}{set}"));
    }
    Ok(Build {
        file: tools.join("blobs").join(brought.digest.replace(':', "-")),
        patches,
        digest: brought.digest,
    })
}

/// Makes `file` the Wasmer of this machine, if it runs here.
fn install(store: &Store, file: &Path, patches: &[String]) -> Result<(), String> {
    let own = binary(store);
    let failed = |e: std::io::Error| format!("{}: {e}", own.display());
    let beside = store.root.join("wasmer");
    fs::create_dir_all(&beside).map_err(failed)?;
    let part = beside.join(format!("incoming.{}", std::process::id()));
    let _ = fs::remove_file(&part);
    // one copy on the disk where that works
    if fs::hard_link(file, &part).is_err() {
        fs::copy(file, &part).map_err(failed)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&part, fs::Permissions::from_mode(0o755)).map_err(failed)?;
    }
    if !runs(&part) {
        let _ = fs::remove_file(&part);
        return Err("the Wasmer of the tool store does not run on this machine".to_string());
    }
    fs::create_dir_all(folder(store).join("bin")).map_err(failed)?;
    let (set, lines): (Vec<&String>, Vec<&String>) = patches.iter().partition(|line| line.starts_with(PATCH_SET_LINE));
    let lines: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(patches_file(store), lines).map_err(failed)?;
    // the set of the Wasmer that was here before is not the set of this one
    match set.first().and_then(|line| line.strip_prefix(PATCH_SET_LINE)) {
        Some(set) => fs::write(patch_set_file(store), format!("{set}\n")).map_err(failed)?,
        None => {
            let _ = fs::remove_file(patch_set_file(store));
        }
    }
    fs::rename(&part, &own).map_err(failed)
}

/// Puts a Wasmer under the data folder, from the tool store. A tool store of the user's
/// own is the only place asked. Without one, the official release is the way out when the
/// master cannot give one.
fn fetch(store: &Store) -> Result<(), String> {
    let (os, cpu) = (std::env::consts::OS, std::env::consts::ARCH);
    let target = target(os, cpu)
        .ok_or_else(|| format!("no Wasmer for {os} {cpu}: set AZCI_WASMER"))?;
    let setup = Setup::from_env()?;
    eprintln!("tools: no Wasmer here yet, getting {WASMER_VERSION} for {target}");
    let from_store = of_store(store, &setup, target)
        .and_then(|build| install(store, &build.file, &build.patches));
    let Err(why) = from_store else {
        return Ok(());
    };
    if setup.own.is_some() {
        return Err(format!(
            "{why}\nonly your tool store is asked; AZCI_WASMER names a Wasmer of your own"
        ));
    }
    eprintln!("tools: {why}");
    eprintln!("tools: taking the official release from github.com, without our patches");
    official(store)
}

pub fn sha256(file: &Path) -> Result<String, String> {
    // Linux has sha256sum, macOS has shasum.
    let out = run_tool(Command::new("sha256sum").arg(file))
        .or_else(|_| run_tool(Command::new("shasum").args(["-a", "256"]).arg(file)))?;
    String::from_utf8_lossy(&out)
        .split_whitespace()
        .next()
        .map(str::to_string)
        .ok_or_else(|| "no checksum".to_string())
}

/// Downloads the pinned official release into the data folder.
fn official(store: &Store) -> Result<(), String> {
    let target = folder(store);
    let (file, expected) = release()?;
    let url = format!(
        "https://github.com/wasmerio/wasmer/releases/download/v{WASMER_VERSION}/{file}"
    );
    let download = store
        .root
        .join("wasmer")
        .join(format!("download-{}", now_ms()));
    let unpacked = download.join("unpacked");
    let archive = download.join(file);
    fs::create_dir_all(&unpacked).map_err(|e| format!("{}: {e}", unpacked.display()))?;
    eprintln!("downloading {url} (about 320 MB)");
    run_tool(
        Command::new("curl")
            .args(["--fail", "--location", "--retry", "3", "--proto", "=https", "--progress-bar"])
            .arg("--output")
            .arg(&archive)
            .arg(&url),
    )
    // a small Linux may have wget only
    .or_else(|_| {
        run_tool(Command::new("wget").args(["--https-only", "-nv", "-O"]).arg(&archive).arg(&url))
    })?;
    let found = sha256(&archive)?;
    if found != expected {
        let _ = fs::remove_file(&archive);
        return Err(format!(
            "the checksum of {file} is wrong: expected {expected}, got {found}"
        ));
    }
    eprintln!("checksum ok, unpacking");
    run_tool(Command::new("tar").arg("-xzf").arg(&archive).arg("-C").arg(&unpacked))?;
    fs::rename(&unpacked, &target).map_err(|e| format!("{}: {e}", target.display()))?;
    let _ = fs::remove_file(&archive);
    let _ = fs::remove_dir(&download);
    Ok(())
}

/// Which Wasmer this machine would use, without fetching anything: what the program says about itself when it is
/// there, and the digest of the pinned release. The path of a Wasmer named in `AZCI_WASMER` is not part of it.
pub fn build_id(store: &Store) -> String {
    let (program, pinned) = match std::env::var_os("AZCI_WASMER").filter(|v| !v.is_empty()) {
        Some(named) => (PathBuf::from(named), None),
        None => (binary(store), release().ok().map(|(_, digest)| digest)),
    };
    let said = WasmerChild::new(&program).version();
    match (said, pinned) {
        (Some(said), Some(digest)) => format!("{said} (pinned release {})", &digest[..16]),
        (Some(said), None) => format!("{said} (named in AZCI_WASMER)"),
        (None, Some(digest)) => format!("wasmer {WASMER_VERSION} not installed here (pinned release {})", &digest[..16]),
        (None, None) => "no Wasmer".to_string(),
    }
}

/// `__has-wasmer`, on a node.
pub fn has(store: &Store) -> bool {
    runs(&binary(store))
}

/// `__take-wasmer <digest> [patch line]...`, on a node: the program comes over `from`.
pub fn take(
    store: &Store,
    digest: &str,
    patches: &[String],
    from: impl Read,
) -> Result<(), String> {
    let beside = store.root.join("wasmer");
    let failed = |e: std::io::Error| format!("{}: {e}", beside.display());
    fs::create_dir_all(&beside).map_err(failed)?;
    let sent = beside.join(format!("sent.{}", std::process::id()));
    let mut file = fs::File::create(&sent).map_err(failed)?;
    std::io::copy(&mut from.take(LARGEST), &mut file).map_err(failed)?;
    drop(file);
    let kept = match replicate::sha384_of(&sent) {
        Ok(found) if found == digest => install(store, &sent, patches),
        Ok(_) => Err("what arrived of Wasmer does not have its digest".to_string()),
        Err(why) => Err(why),
    };
    let _ = fs::remove_file(&sent);
    kept
}

fn send(node: &Node, build: &Build) -> Result<(), String> {
    for line in build.patches.iter().filter(|line| !line.starts_with(PATCH_SET_LINE)) {
        eprintln!("{line}");
    }
    eprintln!("tools: sending Wasmer {WASMER_VERSION} to {}", node.name);
    let file = fs::File::open(&build.file)
        .map_err(|e| format!("{}: {e}", build.file.display()))?;
    let mut args = vec!["__take-wasmer".to_string(), build.digest.clone()];
    args.extend(build.patches.iter().cloned());
    let sent = node
        .azci(&args)
        .stdin(file)
        .status()
        .map_err(|e| format!("ssh: {e}"))?;
    if sent.success() {
        Ok(())
    } else {
        Err(format!("Wasmer did not reach {}", node.name))
    }
}

/// Puts a Wasmer on a node that has none, from the tool store of this machine. False when
/// there is none to give and the node has to fetch one itself.
pub fn give(node: &Node, store: &Store, os: &str, cpu: &str) -> Result<bool, String> {
    let there = node
        .azci(&["__has-wasmer".to_string()])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ssh: {e}"))?;
    if there.status.success() && there.stdout.starts_with(b"yes") {
        return Ok(true);
    }
    let target = target(os, cpu).ok_or_else(|| {
        release_for(os, cpu).err().unwrap_or_else(|| format!("no Wasmer for {os} {cpu}"))
    })?;
    let setup = Setup::from_env()?;
    match of_store(store, &setup, target).and_then(|build| send(node, &build)) {
        Ok(()) => Ok(true),
        Err(why) if setup.own.is_none() => {
            eprintln!("tools: {why}");
            Ok(false)
        }
        Err(why) => Err(why),
    }
}

#[cfg(test)]
#[path = "runtime_test.rs"]
mod tests;
