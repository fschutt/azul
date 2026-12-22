//! The test binary of a primary package: `rustc --test` of the package a step builds with `cargo test`.
//!
//! A miss compiles as always and writes the entry to `<cache>/pending/<run id>/`; the step that started cargo names its run in
//! `AZCI_PENDING_RUN`. When that step ends green, [`settle`] runs [`promote`]: the binary of each pending entry lists its tests
//! (`--list`), the list is compared with the one of the miss, and the entry is published to the local store. A red step or a
//! `--no-run` drops the pending entries. A hit replaces the compile and the link; the tests run every time.
//!
//! The key has its own first line, the linker, the platform and the digest of every native library file in the folders of `-L`.
//! A compile that reads `CARGO_BIN_EXE_<name>` is compiled, because the file behind the variable is a product of the same run.
//! Entries of a binary have the scope `exe-<scope>` and live in the local store only: they never go to a peer or to the shared cache.

use std::{
    fs::File,
    time::{Duration, SystemTime},
};

use super::*;
use crate::system::Ended;

/// The first line of the key of a test binary: it never equals the first line of the key of a library.
pub(super) const HEADER: &str = "azci-rustc-cache 3 test-binary";
/// The variable in which a step names its run for the pending entries.
pub const PENDING_VARIABLE: &str = "AZCI_PENDING_RUN";
const BIN_EXE: &str = "CARGO_BIN_EXE_";
/// The reason in the row of a compile that reads such a variable.
const BIN_EXE_REASON: &str = "the compile reads ";
/// The words before the count and the digest of the list in `Entry.action`.
const ACTION_WORDS: &str = "test-binary list ";
/// The most seconds a binary takes to list its tests.
const LIST_SECONDS: u64 = 120;
/// The most bytes of a list that are read.
const MOST_LIST_BYTES: u64 = 16 << 20;
/// Pending entries older than this are removed by the next compile that writes one.
const PENDING_DAYS_S: u64 = 24 * 3600;
/// The longest run id.
const MOST_RUN_ID: usize = 64;

/// Whether the arguments after the compiler make a test program. `cargo check` compiles the tests too and makes none.
pub(super) fn is_test_compile(rest: &[String]) -> bool {
    let links = |item: &Item| item.flag == "--emit" && item.value.as_deref().unwrap_or("").split(',').any(|emit| emit == "link" || emit.starts_with("link="));
    items_of(rest).is_ok_and(|items| items.iter().any(|i| i.flag == "--test") && (items.iter().any(links) || !items.iter().any(|i| i.flag == "--emit")))
}

/// The scope of the entries of a test binary: another word than the scope of the run, so that the sync of the pool moves none.
pub(super) fn scope_of(config: &Config) -> String {
    format!("exe-{}", config.scope)
}

/// A compile that reads `CARGO_BIN_EXE_<name>` is left out.
pub(super) fn refuse_bin_exe(info: &DepInfo) -> Result<(), String> {
    match info.env.iter().find(|(name, _)| name.starts_with(BIN_EXE)) {
        Some((name, _)) => Err(format!("{BIN_EXE_REASON}{name}")),
        None => Ok(()),
    }
}

pub(super) fn make_executable(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// The first line of `<linker> --version`, or `unknown`.
fn linker_line(linker: &str) -> String {
    let out = Command::new(linker).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output();
    match out {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or("").trim().to_string(),
        _ => "unknown".to_string(),
    }
}

/// The folders `-L` names for native libraries: `native=`, `all=` or a bare path.
fn native_folders(items: &[Item], root: &str) -> Vec<PathBuf> {
    items
        .iter()
        .filter(|i| i.flag == "-L")
        .filter_map(|i| i.value.as_deref())
        .filter_map(|v| match v.split_once('=') {
            Some(("native" | "all", path)) => Some(path),
            Some(_) => None,
            None => Some(v),
        })
        .map(|path| absolute(root, path))
        .collect()
}

/// One `-l` flag as the kind (`dylib` where none is named) and the name of the library.
fn library_of(value: &str) -> (String, String) {
    let (kind, name) = match value.split_once('=') {
        Some((kind, name)) => (kind.split(':').next().unwrap_or("").to_string(), name),
        None => ("dylib".to_string(), value),
    };
    (kind, name.split(':').next().unwrap_or("").to_string())
}

/// The lines of the key that describe the link: the linker, the platform, and every native library with the digest of its files.
/// A static library that is in no folder of `-L` is `Err`: the link would read a file the key does not cover.
pub(super) fn link_text(items: &[Item], root: &str, mapper: &Mapper) -> Result<String, String> {
    let linker = items
        .iter()
        .filter(|i| matches!(i.flag.as_str(), "-C" | "--codegen"))
        .filter_map(|i| i.value.as_deref()?.strip_prefix("linker="))
        .next_back()
        .unwrap_or("cc");
    let mut text = format!("linker {}\nplatform {}-{}\n", linker_line(linker), std::env::consts::OS, std::env::consts::ARCH);
    let folders = native_folders(items, root);
    for item in items.iter().filter(|i| i.flag == "-l") {
        let (kind, name) = library_of(item.value.as_deref().unwrap_or(""));
        if kind == "framework" {
            text.push_str(&format!("lib framework {name}\n"));
            continue;
        }
        let mut found = Vec::new();
        for folder in &folders {
            for file in [format!("lib{name}.a"), format!("lib{name}.so"), format!("lib{name}.dylib"), format!("{name}.lib"), name.clone()] {
                let path = folder.join(&file);
                if path.is_file() {
                    found.push(path);
                }
            }
        }
        if found.is_empty() && kind == "static" {
            return Err(format!("the static library {name} is in no folder of -L"));
        }
        if found.is_empty() {
            text.push_str(&format!("lib {kind} {name} system\n"));
            continue;
        }
        for path in found {
            let id = file_digest(&path).map_err(|e| format!("library {name}: {e}"))?;
            text.push_str(&format!("lib {kind} {name} {} {id}\n", mapper.store(&path.display().to_string())));
        }
    }
    Ok(text)
}

// ---------------------------------------------------------------------------------------------------------------
// the list of the tests

/// The count and the digest of a list that `--list` printed (`name: test` lines, then `N tests, M benchmarks`), or `None` for a text that is no such list.
pub(super) fn parse_list(data: &[u8]) -> Option<(usize, String)> {
    let text = std::str::from_utf8(data).ok()?;
    let summary = text.lines().rev().find(|l| !l.trim().is_empty())?;
    let (tests, benches) = summary.split_once(", ")?;
    let number = |part: &str, one: &str, many: &str| -> Option<usize> {
        part.strip_suffix(many).or_else(|| part.strip_suffix(one))?.trim().parse().ok()
    };
    let wanted = number(tests, " test", " tests")? + number(benches, " benchmark", " benchmarks")?;
    let names = text.lines().filter(|l| l.ends_with(": test") || l.ends_with(": benchmark")).count();
    (names == wanted).then(|| (names, cache::blob_id(data)))
}

/// The tests a binary lists: the count and the digest of its answer to `--list`.
fn list_of(exe: &Path, scratch: &Path) -> Result<(usize, String), String> {
    crate::private::make_folder(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let out = scratch.join(format!("list-{}-{}", std::process::id(), crate::clock::now_s()));
    let file = File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut command = Command::new(exe);
    command.arg("--list").stdin(Stdio::null()).stdout(file).stderr(Stdio::null());
    let ended = crate::system::run_limited_how(&mut command, Duration::from_secs(LIST_SECONDS), Duration::from_secs(5));
    let size = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    let data = if size <= MOST_LIST_BYTES { fs::read(&out).unwrap_or_default() } else { Vec::new() };
    let _ = fs::remove_file(&out);
    match ended.map_err(|e| format!("{}: {e}", exe.display()))? {
        Ended::Code(0) => parse_list(&data).ok_or_else(|| "it printed no list of tests".to_string()),
        other => Err(format!("it ended with {other:?}")),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the store of this machine

/// The entry of `key` in the store of this machine, with its files; none when a file is missing or is not the file the entry names.
fn find_local(local: &LocalStore, key: &str, scope: &str) -> Result<Option<cache::Found>, String> {
    let Some(entry) = local.entry(key)? else { return Ok(None) };
    if entry.scope != scope {
        return Ok(None);
    }
    if entry.bad {
        return Ok(Some(cache::Found { entry, blobs: Vec::new(), from: "local".to_string(), class: "local" }));
    }
    let mut blobs = Vec::new();
    for output in &entry.outputs {
        let Some(data) = local.blob(&output.blob)? else { return Ok(None) };
        if !cache::blob_matches(&output.blob, &data) {
            return Ok(None);
        }
        blobs.push(data);
    }
    Ok(Some(cache::Found { entry, blobs, from: "local".to_string(), class: "local" }))
}

// ---------------------------------------------------------------------------------------------------------------
// pending entries

fn valid_run_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MOST_RUN_ID && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A name for the run of one step.
pub fn new_run_id() -> String {
    let nanos = crate::clock::now_ns();
    format!("{}-{nanos}", std::process::id())
}

fn run_id_of(config: &Config) -> Option<String> {
    config.env.iter().find(|(k, _)| k == PENDING_VARIABLE).map(|(_, v)| v.clone()).filter(|v| valid_run_id(v))
}

pub(super) fn pending_dir(config: &Config, run: &str) -> PathBuf {
    config.dir.join("pending").join(run)
}

/// Whether the script of a step runs tests.
pub fn runs_tests(script: &str) -> bool {
    script.contains("cargo test") || script.contains("cargo nextest run")
}

/// Whether the pending entries of a step are published: it ended green and its script runs the tests.
pub(super) fn tests_ran(passed: bool, script: &str) -> bool {
    passed && runs_tests(script) && !script.contains("--no-run")
}

/// The step that started cargo has ended: its pending entries are published after a green run of the tests and dropped otherwise.
pub fn settle(run: &str, passed: bool, script: &str) {
    let Ok(config) = Config::from_env() else { return };
    if !valid_run_id(run) {
        return;
    }
    if tests_ran(passed, script) {
        promote(&config, run);
    } else {
        drop_pending(&config, run, if passed { "no tests ran" } else { "tests red" });
    }
}

/// Removes the pending folders that are older than a day.
fn sweep_pending(config: &Config) {
    let Ok(read) = fs::read_dir(config.dir.join("pending")) else { return };
    let now = SystemTime::now();
    for item in read.flatten() {
        let old = item.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).is_some_and(|age| age.as_secs() > PENDING_DAYS_S);
        if old {
            let _ = fs::remove_dir_all(item.path());
        }
    }
}

/// Writes the entry and its files to the pending folder of the run: the files first, the entry last, so that an entry in the
/// folder always has its files.
fn write_pending(config: &Config, run: &str, entry: &Entry, blobs: &[Vec<u8>]) -> Result<(), String> {
    sweep_pending(config);
    let dir = pending_dir(config, run);
    crate::private::make_folder(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stem: String = entry.key.chars().filter(char::is_ascii_alphanumeric).take(48).collect();
    for (i, data) in blobs.iter().enumerate() {
        crate::fsio::write_whole(&dir.join(format!("{stem}.{i}")), data)?;
    }
    crate::fsio::write_whole(&dir.join(format!("{stem}.entry")), entry.to_json())
}

/// Removes the pending folder of a run, and says so in the log.
pub(super) fn drop_pending(config: &Config, run: &str, why: &str) {
    let dir = pending_dir(config, run);
    if !dir.is_dir() {
        return;
    }
    let count = fs::read_dir(&dir).map_or(0, |r| r.flatten().filter(|i| i.path().extension().is_some_and(|e| e == "entry")).count());
    let _ = fs::remove_dir_all(&dir);
    if count > 0 {
        log_event(config, "dropped", "", 0, &format!("{count} pending entries of the run {run}: {why}"));
    }
}

/// Publishes the pending entries of a run to the local store, each after its binary lists the tests of the miss again.
pub(super) fn promote(config: &Config, run: &str) {
    let dir = pending_dir(config, run);
    if !dir.is_dir() {
        return;
    }
    let Ok(local) = LocalStore::open(&config.dir, config.limit_bytes) else { return };
    let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
        .map(|r| r.flatten().map(|i| i.path()).filter(|p| p.extension().is_some_and(|e| e == "entry")).collect())
        .unwrap_or_default();
    entries.sort();
    for path in entries {
        let started = Instant::now();
        match promote_one(&local, &dir, &path) {
            Ok(name) => log_event(config, "promote", &name, started.elapsed().as_millis(), "kept after a green run of the tests"),
            Err(why) => log_event(config, "refused", "", started.elapsed().as_millis(), &why),
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

fn promote_one(local: &LocalStore, dir: &Path, path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let entry = Entry::parse(&text).map_err(|e| format!("a pending entry: {e}"))?;
    let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("a pending entry without a name")?;
    let mut blobs = Vec::new();
    for (i, output) in entry.outputs.iter().enumerate() {
        let data = fs::read(dir.join(format!("{stem}.{i}"))).map_err(|e| format!("{}: {e}", output.name))?;
        if !cache::blob_matches(&output.blob, &data) {
            return Err(format!("{} is not the file its entry names", output.name));
        }
        blobs.push(data);
    }
    let (count, digest) = entry
        .action
        .strip_prefix(ACTION_WORDS)
        .and_then(|rest| rest.split_once(' '))
        .and_then(|(count, digest)| Some((count.parse::<usize>().ok()?, digest.to_string())))
        .ok_or("a pending entry without the list of its tests")?;
    let at = entry.outputs.iter().position(|o| !o.name.ends_with(".d") && o.name != MESSAGES).ok_or("a pending entry without a binary")?;
    let copy = dir.join(format!("{stem}.run"));
    crate::fsio::write_whole(&copy, &blobs[at])?;
    make_executable(&copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    let (now_count, now_digest) = list_of(&copy, dir).map_err(|why| format!("refused: no --list: {why}"))?;
    if now_count != count || now_digest != digest {
        return Err(format!("refused: list differs ({count} tests at the miss, {now_count} now)"));
    }
    for (output, data) in entry.outputs.iter().zip(&blobs) {
        local.put_blob(&output.blob, data)?;
    }
    local.put_entry(&entry.key, &entry)?;
    Ok(entry.crate_name)
}

/// The one line of a run that names a compile that reads `CARGO_BIN_EXE_<name>`; true for the compile that printed it.
fn say_once(config: &Config, run: &str, name: &str, why: &str) -> bool {
    let dir = pending_dir(config, run);
    let _ = crate::private::make_folder(&dir);
    let first = crate::private::create_new(&dir.join("bin-exe-noted")).is_ok();
    if first {
        let variable = why.strip_prefix(BIN_EXE_REASON).unwrap_or(why);
        eprintln!("AzCI: test binary cache: {name} is compiled, it reads {variable}");
    }
    first
}

// ---------------------------------------------------------------------------------------------------------------
// the compile

/// The compile of a test binary of a primary package: a hit writes the executable, a miss compiles and leaves a pending entry.
pub(super) fn run_test_binary(config: &Config, chain: &ChainStore, args: &[String]) -> u8 {
    let started = Instant::now();
    let name = args.iter().position(|a| a == "--crate-name").and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
    let run = run_id_of(config);
    let prepared = match prepare_kind(config, args, Kind::Test) {
        Ok(p) => p,
        Err(why) => {
            log_event(config, "skip", &name, started.elapsed().as_millis(), &why);
            if let (true, Some(run)) = (why.starts_with(BIN_EXE_REASON), &run) {
                let _ = say_once(config, run, &name, &why);
            }
            return passthrough(args);
        }
    };
    let crate_name = prepared.call.crate_name.clone();
    let scope = scope_of(config);
    let prepare_ms = started.elapsed().as_millis();
    let looked = Instant::now();
    let mut asked = 0;
    let mut found_key = prepared.key.clone();
    let mut found = None;
    for key in [&prepared.key, &prepared.cargo_key, &prepared.all_key] {
        asked += 1;
        match find_local(&chain.local, key, &scope) {
            Ok(Some(f)) => {
                found_key = key.clone();
                found = Some(f);
                break;
            }
            Ok(None) => {}
            Err(why) => {
                eprintln!("AzCI: compile cache: {why}");
                log_event(config, "error", &crate_name, started.elapsed().as_millis(), &why);
                if config.strict {
                    return 2;
                }
            }
        }
    }
    let lookup_ms = looked.elapsed().as_millis();
    if found.as_ref().is_some_and(|f| f.entry.bad) {
        log_event(config, "bad", &crate_name, started.elapsed().as_millis(), "not deterministic: compiled");
        return passthrough(args);
    }
    let verify = found.is_some() && sampled(config, &prepared.key);
    if let Some(found) = found.as_ref().filter(|_| !verify) {
        let replayed = Instant::now();
        match replay(&prepared, found) {
            Ok(()) => {
                let replay_ms = replayed.elapsed().as_millis();
                let took = started.elapsed().as_millis();
                let saved = i128::from(found.entry.compile_ms) - took as i128;
                let note = format!("from local lookups={asked} prepare_ms={prepare_ms} lookup_ms={lookup_ms} replay_ms={replay_ms} saved_ms={saved}");
                log_event(config, "hit", &crate_name, took, &note);
                write_row(config, &prepared, cache_meta::Event::Hit, &found_key, &found.entry, took, "local", true);
                return 0;
            }
            Err(why) => log_event(config, "error", &crate_name, started.elapsed().as_millis(), &why),
        }
    }
    // a miss, or a hit that is compiled again to be compared
    let compile_start = Instant::now();
    let (code, stderr) = match run_real(args, &remap_flags(&prepared), true, Some(prepared.in_bytes)) {
        Ok(done) => done,
        Err(why) => {
            eprintln!("AzCI: {why}");
            return 1;
        }
    };
    if code != 0 {
        return code;
    }
    let compile_ms = compile_start.elapsed().as_millis();
    let (mut entry, blobs) = match collect(&prepared, config, &stderr, u64::try_from(compile_ms).unwrap_or(u64::MAX)) {
        Ok(done) => done,
        Err(why) => {
            log_event(config, "skip", &crate_name, compile_ms, &why);
            return 0;
        }
    };
    entry.scope = scope.clone();
    if let Some(old) = found.filter(|_| verify).map(|f| f.entry) {
        let differ = differing(&entry, &old);
        let mut kept = old.clone();
        if differ.is_empty() {
            kept.verified = kept.verified.saturating_add(1);
            log_event(config, "verify-ok", &crate_name, compile_ms, &format!("run {} of this entry", kept.verified));
        } else {
            kept.bad = true;
            log_event(config, "verify-bad", &crate_name, compile_ms, &format!("differs: {}", differ.join(" ")));
        }
        if let Err(why) = chain.local.put_entry(&found_key, &kept) {
            eprintln!("AzCI: compile cache: {why}");
        }
        return 0;
    }
    if compile_ms < u128::from(config.min_compile_ms) {
        let note = format!("the compile took {compile_ms} ms, under the {} ms a hit costs: not kept", config.min_compile_ms);
        log_event(config, "skip", &crate_name, compile_ms, &note);
        write_row(config, &prepared, cache_meta::Event::Compile, &prepared.key, &entry, compile_ms, "local", false);
        return 0;
    }
    entry.compile_ms = u64::try_from(compile_ms).unwrap_or(u64::MAX);
    let Some(run) = run else {
        let note = format!("{PENDING_VARIABLE} is unset, no step runs the tests of this binary: not kept");
        log_event(config, "skip", &crate_name, compile_ms, &note);
        write_row(config, &prepared, cache_meta::Event::Compile, &prepared.key, &entry, compile_ms, "local", false);
        return 0;
    };
    let exe = absolute(&prepared.root, &prepared.call.out_dir).join(prepared.call.executable());
    let scratch = pending_dir(config, &run);
    let (count, digest) = match list_of(&exe, &scratch) {
        Ok(list) => list,
        Err(why) => {
            log_event(config, "skip", &crate_name, compile_ms, &format!("no --list: {why}"));
            write_row(config, &prepared, cache_meta::Event::Compile, &prepared.key, &entry, compile_ms, "local", false);
            return 0;
        }
    };
    entry.action = format!("{ACTION_WORDS}{count} {digest}");
    // a binary that holds a path of this machine is kept under the key that has the raw value of that place
    let held = held_places(&prepared, &blobs);
    let save_key = match held.as_slice() {
        [] => &prepared.key,
        ["cargo"] => &prepared.cargo_key,
        _ => &prepared.all_key,
    };
    entry.key = save_key.clone();
    match write_pending(config, &run, &entry, &blobs) {
        Ok(()) => {
            let bytes: usize = blobs.iter().map(Vec::len).sum();
            log_event(config, "miss", &crate_name, compile_ms, &format!("pending {bytes} bytes, {count} tests listed, kept after a green run"));
            write_row(config, &prepared, cache_meta::Event::Compile, save_key, &entry, compile_ms, "local", false);
        }
        Err(why) => {
            eprintln!("AzCI: compile cache: {why}");
            log_event(config, "error", &crate_name, compile_ms, &why);
            if config.strict {
                return 2;
            }
        }
    }
    0
}

#[cfg(test)]
#[path = "rustc_test_bin_test.rs"]
mod tests;
