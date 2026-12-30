//! The Wasmer that runs the jobs. AzCI carries none. A machine that has none yet gets it
//! from the tool store, as the build of `wasmer` for its target. A node gets it from the
//! machine that adds it.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use crate::{
    bundled::Bundled,
    engine::{Runtime, WasmerChild},
    job::Store,
    node::Node,
    replicate::{self, Setup},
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

/// What to look at when the Wasmer of the tool store does not run. The Linux engines are built on Ubuntu 24.04.
fn what_to_check() -> &'static str {
    if std::env::consts::OS == "linux" {
        " (the engine needs a libc and a libgcc as new as those of Ubuntu 24.04 or Debian 13: `ldd` on the file names what is missing)"
    } else {
        ""
    }
}

/// Why a system has no Wasmer in the tool store.
fn no_engine_for(os: &str, cpu: &str) -> String {
    if os == "windows" {
        return "not supported on Windows yet: running a job in a WebAssembly guest (the tool store has no Wasmer for Windows; AZCI_WASMER names a Wasmer of your own)".to_string();
    }
    if os == "macos" && cpu == "x86_64" {
        return "the tool store has no Wasmer for this machine yet (an Intel Mac): AZCI_WASMER names a Wasmer of your own".to_string();
    }
    format!("the tool store has no Wasmer for {os} {cpu} yet: AZCI_WASMER names a Wasmer of your own")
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

/// The digest of the Wasmer that AzCI took from the tool store, beside it. A Wasmer without it, or with another one than the
/// manifest pins, is not one of the store's builds and is replaced, never used (see [`is_pinned_build`]).
fn digest_file(store: &Store) -> PathBuf {
    folder(store).join("digest")
}

/// What the check of the bytes of the Wasmer saw last: the mark, the pin and the stamp of the file (see [`stamp_of`]), kept for a
/// file that had settled (see [`STAMP_GRACE_S`]). The file is read again when the stamp changes.
fn seen_file(store: &Store) -> PathBuf {
    folder(store).join("digest-seen")
}

/// The digest (`sha384:<hex>`) the manifest of this build pins for the Wasmer of this system.
fn pin_for_here() -> Option<String> {
    pinned_in(MANIFEST, target(std::env::consts::OS, std::env::consts::ARCH)?)
}

/// The seconds that the last change of a file lies behind the moment of keeping its stamp, at least (more than): the rule of git for a
/// file that is racily clean. The change time of a file has the grain of a clock tick, so a file that is replaced within the tick of
/// its last change keeps its size, its inode and its change time. A stamp is therefore kept only for a file that changed longer ago
/// than this; any later replacement has a change time that differs from the kept one by more than this. For a younger file the
/// bytes are hashed at every start until it is old enough.
const STAMP_GRACE_S: i64 = 2;

/// The first word of a kept stamp. A stamp kept by an earlier AzCI begins with the pin and differs from every stamp kept under the
/// rule, so the bytes are hashed once more and the stamp is kept again.
const STAMP_MARK: &str = "settled-1";

/// The stamp of a file, and the second of its last change.
struct Stamp {
    /// Its size and the times of its last change, and on Unix its inode and the change time of its inode (the system sets that time
    /// at every write, so a file that was written or replaced has another one).
    text: String,
    /// The change time on Unix, the modification time elsewhere, in seconds since 1970.
    changed_s: i64,
}

impl Stamp {
    /// Whether the last change of the file lies more than [`STAMP_GRACE_S`] behind `now_s`; a change after `now_s` is too young.
    fn is_settled_at(&self, now_s: i64) -> bool {
        now_s.saturating_sub(self.changed_s) > STAMP_GRACE_S
    }
}

fn stamp_of(file: &Path) -> Option<Stamp> {
    let meta = fs::metadata(file).ok()?;
    let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(Stamp {
            text: format!("{} {} {} {}.{}", meta.len(), modified.as_nanos(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
            changed_s: meta.ctime(),
        })
    }
    #[cfg(not(unix))]
    {
        Some(Stamp { text: format!("{} {}", meta.len(), modified.as_nanos()), changed_s: i64::try_from(modified.as_secs()).ok()? })
    }
}

/// The seconds since 1970 on the clock of this machine; 0 when the clock lies before 1970, so that every file is too young.
fn now_s() -> i64 {
    i64::try_from(crate::clock::now_s()).unwrap_or(0)
}

/// Whether the Wasmer under the data folder is the build the manifest pins: it is there, the digest kept when it came from the
/// store is the pinned one, and the bytes of the file have that digest. Anything else (a Wasmer put there by an older AzCI, by
/// hand, or from another source, or a file that was changed after it came) fails closed: it is refused.
fn is_pinned_build(store: &Store) -> bool {
    let Some(pin) = pin_for_here() else {
        return false;
    };
    is_pinned_build_as(store, &pin)
}

/// [`is_pinned_build`] for the digest `pin`, at the moment of this machine's clock.
fn is_pinned_build_as(store: &Store, pin: &str) -> bool {
    is_pinned_build_at(store, pin, now_s())
}

/// [`is_pinned_build`] for the digest `pin`, with the moment `now_s` (seconds since 1970) in which the stamp may be kept. The bytes
/// are hashed when the stamp of the file differs from the one kept after the last hashing; a file with an unchanged stamp is read
/// once. The stamp is kept only for a file that is settled at `now_s` (see [`STAMP_GRACE_S`]).
fn is_pinned_build_at(store: &Store, pin: &str, now_s: i64) -> bool {
    let own = binary(store);
    if !own.is_file() || !fs::read_to_string(digest_file(store)).is_ok_and(|text| text.trim() == pin) {
        return false;
    }
    let Some(stamp) = stamp_of(&own) else {
        return false;
    };
    let seen = format!("{STAMP_MARK} {pin} {}", stamp.text);
    if fs::read_to_string(seen_file(store)).is_ok_and(|text| text.trim() == seen) {
        return true;
    }
    if replicate::sha384_of(&own).is_ok_and(|found| found == pin) {
        if stamp.is_settled_at(now_s) {
            let _ = crate::private::write(&seen_file(store), format!("{seen}\n"));
        } else {
            let _ = fs::remove_file(seen_file(store));
        }
        return true;
    }
    false
}

/// The patch set of the Wasmer at `wasmer`, when it is the one AzCI took from the tool store and the record of the store
/// had every patch with its digest. A Wasmer named in `AZCI_WASMER` has none.
pub fn patch_set_of(store: &Store, wasmer: &Path) -> Option<String> {
    if wasmer != binary(store) {
        return None;
    }
    let text = fs::read_to_string(patch_set_file(store)).ok()?;
    let set = text.trim();
    let whole = set.strip_prefix("sha384:").is_some_and(|hex| hex.len() == 96 && hex.chars().all(|c| c.is_ascii_hexdigit()));
    whole.then(|| set.to_string())
}

/// How long a job waits for the Wasmer that another job of this machine fetches: some hundred megabytes over a slow line.
const FETCH_WAIT: Duration = Duration::from_secs(1800);

/// Fetches the Wasmer unless it is there: the jobs that start together fetch into the same files, so one does it and the others wait for it.
fn once(store: &Store, wait: Duration, is_there: &dyn Fn() -> bool, fetch: &dyn Fn() -> Result<(), String>) -> Result<(), String> {
    let folder = store.root.join("wasmer");
    crate::private::make_folder(&folder).map_err(|e| crate::fsio::io_error(&folder, &e))?;
    let lock = folder.join("fetch.lock");
    let _alone = crate::fsio::lock_file_for(&lock, wait)?.ok_or_else(|| format!("{}: another job has been fetching the Wasmer for {} minutes", lock.display(), wait.as_secs() / 60))?;
    if is_there() { Ok(()) } else { fetch() }
}

fn runs(wasmer: &Path) -> Result<(), String> {
    WasmerChild::new(wasmer).version().map(|_| ())
}

/// `$AZCI_WASMER`, else AzCI's own Wasmer, which is fetched first if it is not there or is not the pinned build of the store.
/// Says nothing: a job's supervisor and a node call it for every step. A command that the
/// user types asks [`announced`].
pub fn find_wasmer(store: &Store) -> Result<PathBuf, String> {
    if let Some(named) = std::env::var_os("AZCI_WASMER").filter(|v| !v.is_empty()) {
        let named = PathBuf::from(named);
        crate::processor::Machine::here().check(&named).map_err(|why| format!("AZCI_WASMER: {why}"))?;
        return runs(&named).map(|()| named.clone()).map_err(|why| format!("AZCI_WASMER: {} does not run ({why})", named.display()));
    }
    let own = binary(store);
    if !is_pinned_build(store) {
        once(store, FETCH_WAIT, &|| is_pinned_build(store), &|| fetch(store))?;
    }
    crate::processor::Machine::here().check(&own).map_err(|why| why.to_string())?;
    runs(&own).map_err(|why| format!("{} does not run on this machine: {why}{}", own.display(), what_to_check()))?;
    Ok(own)
}

/// What a job has to know when `manifest` still pins an engine from before for `target`: that engine takes every stdin for a terminal, so an
/// interpreter that reads its program there goes on after an error and ends with 0.
fn old_engine_line(manifest: &str, target: &str) -> Option<String> {
    let stale = engine_in(manifest, target)?.get("stale").and_then(serde_json::Value::as_bool).unwrap_or(false);
    stale.then(|| {
        format!(
            "warning: the engine for this machine ({target}) is older than this azci. A program that comes over stdin (`python3 - <<X`) can fail and end with 0, and exit codes above 79 arrive as 79. Put the program in a file, or run the job on x86-64 Linux."
        )
    })
}

/// [`find_wasmer`], and one line on stderr for each patch of a Wasmer that came from the
/// tool store with patches. Patching is never silent.
pub fn announced(store: &Store) -> Result<PathBuf, String> {
    let wasmer = find_wasmer(store)?;
    if wasmer == binary(store) {
        if let Some(line) = target(std::env::consts::OS, std::env::consts::ARCH).and_then(|target| old_engine_line(MANIFEST, target)) {
            eprintln!("{line}");
        }
        if let Ok(patches) = fs::read_to_string(patches_file(store)) {
            eprintln!("{}", patches.trim_end());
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
pub(crate) static MANIFEST: &str = include_str!("../../azci-tools/tools.json");

/// The row of the Wasmer engine in `manifest`.
fn wasmer_in(manifest: &str) -> Option<serde_json::Value> {
    let manifest: serde_json::Value = serde_json::from_str(manifest).ok()?;
    let wasmer = manifest.get("tools")?.as_array()?.iter().find(|tool| {
        tool.get("name").and_then(|v| v.as_str()) == Some("wasmer")
            && tool.get("version").and_then(|v| v.as_str()) == Some(WASMER_VERSION)
    })?;
    Some(wasmer.clone())
}

/// What `manifest` says of the Wasmer engine of `target`.
fn engine_in(manifest: &str, target: &str) -> Option<serde_json::Value> {
    wasmer_in(manifest)?.get("engines")?.get(target).cloned()
}

/// The digest (`sha384:<hex>`) that `manifest` pins for the Wasmer engine of `target`.
fn pinned_in(manifest: &str, target: &str) -> Option<String> {
    let engine = engine_in(manifest, target)?;
    let hex = engine.get("sha384")?.as_str()?;
    let whole = hex.len() == 96 && hex.chars().all(|c| c.is_ascii_hexdigit());
    whole.then(|| format!("sha384:{hex}"))
}

/// The digests of the engines that are pinned for every system, as one text.
pub(crate) fn pins() -> String {
    let systems = [("linux", "x86_64"), ("linux", "aarch64"), ("macos", "aarch64")];
    systems.iter().filter_map(|(os, cpu)| target(os, cpu)).map(|system| pinned_in(MANIFEST, system).unwrap_or_else(|| "none".to_string())).collect::<Vec<_>>().join(" ")
}

/// The version under which the store has that engine. A build with other patches has one of its own (`7.6.0-p28`): an azci from before asks
/// for the version it knows and still finds the file that it pins.
fn store_version_in(manifest: &str, target: &str) -> String {
    engine_in(manifest, target)
        .and_then(|engine| engine.get("store_version")?.as_str().map(str::to_string))
        .unwrap_or_else(|| WASMER_VERSION.to_string())
}

/// The number of patches of the engine that `manifest` pins for `target` (`7.6.0-p64`): the tools of the store say from which one on they
/// run. 0 for an engine from before the versions had one, and for a system without an engine.
fn patches_in(manifest: &str, target: &str) -> u32 {
    store_version_in(manifest, target).rsplit_once("-p").and_then(|(_, patches)| patches.parse().ok()).unwrap_or(0)
}

/// Whether the engine that azci pins for this machine is built with that patch (`net-via.patch`).
pub(crate) fn pins_patch(file: &str) -> bool {
    target(std::env::consts::OS, std::env::consts::ARCH).is_some_and(|target| has_patch(MANIFEST, target, file))
}

/// The version of the engine counts its patches (`7.6.0-p64`): one further down the list is not in the pinned build yet.
fn has_patch(manifest: &str, target: &str, file: &str) -> bool {
    // a list that cannot be read pins no engine either
    let (Some(_), Some(wasmer)) = (pinned_in(manifest, target), wasmer_in(manifest)) else { return false };
    let built = usize::try_from(patches_in(manifest, target)).unwrap_or(0);
    let mut patches = wasmer["patches"].as_array().into_iter().flatten().take(built);
    patches.any(|patch| patch["file"].as_str().and_then(|path| path.rsplit('/').next()) == Some(file))
}

/// The number of patches of the engine of this machine. A Wasmer of the user's own (`AZCI_WASMER`) counts as the pinned one.
pub(crate) fn engine_patches() -> u32 {
    target(std::env::consts::OS, std::env::consts::ARCH).map_or(0, |target| patches_in(MANIFEST, target))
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
    let short = |digest: &str| crate::textfmt::head(digest, 19).to_string();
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
    let version = store_version_in(manifest, target);
    let wanted = ("wasmer", version.as_str(), target);
    let brought = replicate::bring_build(setup, &Bundled, wanted, &tools, &mut |line| {
        eprintln!("tools: {line}")
    })?
    .ok_or_else(|| format!("the tool store has no Wasmer {version} for {target}"))?;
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
fn install(store: &Store, file: &Path, digest: &str, patches: &[String]) -> Result<(), String> {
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
    if let Err(why) = runs(&part) {
        let _ = fs::remove_file(&part);
        return Err(format!("the Wasmer of the tool store does not run on this machine: {why}{}", what_to_check()));
    }
    fs::create_dir_all(folder(store).join("bin")).map_err(failed)?;
    let (set, lines): (Vec<&String>, Vec<&String>) = patches.iter().partition(|line| line.starts_with(PATCH_SET_LINE));
    let lines: String = lines.iter().map(|line| format!("{line}\n")).collect();
    crate::private::write(&patches_file(store), lines).map_err(failed)?;
    // the set of the Wasmer that was here before is not the set of this one
    match set.first().and_then(|line| line.strip_prefix(PATCH_SET_LINE)) {
        Some(set) => crate::private::write(&patch_set_file(store), format!("{set}\n")).map_err(failed)?,
        None => {
            let _ = fs::remove_file(patch_set_file(store));
        }
    }
    // the digest goes last: a stop in between leaves a Wasmer that is replaced at the next start
    let _ = fs::remove_file(digest_file(store));
    let _ = fs::remove_file(seen_file(store));
    fs::rename(&part, &own).map_err(failed)?;
    crate::private::write(&digest_file(store), format!("{digest}\n")).map_err(failed)
}

/// Puts a Wasmer under the data folder, from the tool store: the one the manifest pins for this system. The store is the only
/// source. A tool store of the user's own is the only place asked when `AZCI_TOOLS` is set; `AZCI_WASMER` names a Wasmer of the
/// user's own and is not fetched.
fn fetch(store: &Store) -> Result<(), String> {
    let (os, cpu) = (std::env::consts::OS, std::env::consts::ARCH);
    let target = target(os, cpu).ok_or_else(|| no_engine_for(os, cpu))?;
    let setup = Setup::from_env()?;
    eprintln!("tools: no Wasmer here yet, getting {WASMER_VERSION} for {target}");
    of_store(store, &setup, target)
        .and_then(|build| install(store, &build.file, &build.digest, &build.patches))
        .map_err(|why| {
            if setup.own.is_some() {
                format!("{why}\nonly your tool store is asked; AZCI_WASMER names a Wasmer of your own")
            } else {
                format!("{why}\nAZCI_WASMER names a Wasmer of your own")
            }
        })
}

/// The SHA-256 of a file as 64 lower-case hex digits, made here with the hash of `azlin-crypto`: for the formats that fix SHA-256
/// (the digests of a package index, the key of a compiled module). No program is asked.
pub fn sha256(file: &Path) -> Result<String, String> {
    use azul_crypto::hash::{HashAlg, Hasher};
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    let mut input = fs::File::open(file).map_err(failed)?;
    let mut hasher = Hasher::new(HashAlg::Sha256);
    let mut chunk = vec![0u8; 1 << 20];
    loop {
        let n = input.read(&mut chunk).map_err(failed)?;
        if n == 0 {
            break;
        }
        hasher.update(&chunk[..n]);
    }
    Ok(azul_crypto::vectors::encode_hex(&hasher.finalize().bytes))
}

/// Which Wasmer this machine would use, without fetching anything: what the program says about itself when it is there, and
/// the digest the manifest pins for this system. The path of a Wasmer named in `AZCI_WASMER` is not part of it.
pub fn build_id(store: &Store) -> String {
    let (program, pinned) = match std::env::var_os("AZCI_WASMER").filter(|v| !v.is_empty()) {
        Some(named) => (PathBuf::from(named), None),
        None => (binary(store), target(std::env::consts::OS, std::env::consts::ARCH).and_then(|target| pinned_in(MANIFEST, target))),
    };
    let said = WasmerChild::new(&program).version();
    let short = |digest: &str| crate::textfmt::head(digest, 23).to_string();
    match (said, pinned) {
        (Ok(said), Some(digest)) => format!("{said} (pinned {})", short(&digest)),
        (Ok(said), None) => format!("{said} (named in AZCI_WASMER)"),
        (Err(_), Some(digest)) => format!("wasmer {WASMER_VERSION} not installed here (pinned {})", short(&digest)),
        (Err(_), None) => "no Wasmer".to_string(),
    }
}

/// `__has-wasmer`, on a node.
pub fn has(store: &Store) -> bool {
    is_pinned_build(store) && runs(&binary(store)).is_ok()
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
        Ok(found) if found == digest => install(store, &sent, digest, patches),
        Ok(found) => Err(format!("what arrived of Wasmer does not have its digest: it has {found} and the pinned digest is {digest}")),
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
    let target = target(os, cpu).ok_or_else(|| no_engine_for(os, cpu))?;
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
