//! Does a node run the same AzCI as this machine? The build string and what a node reports of it, the lines `azci run`
//! prints when a node differs, the list of nodes that are left alone, and `azci node update`, which replaces the program
//! on a node. The warning never blocks a job: it is read from what was asked of the nodes before.

use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::{
    clock::now_ms,
    job::{Store},
    node::{self, Node},
    textfmt::id12,
};

/// The number of the protocol of the `__` commands (`__receive`, `__wait`, `__outputs`, `__state`, `__has-tool`, ...). It
/// goes up when one of them stops working with the program of an older node (2: a job is named by its code, not by a number; 3: `__receive`
/// takes `--var-bytes`).
pub const PROTO: u32 = 3;
/// The oldest protocol this program speaks with. 0: every node is spoken with, also one that reports nothing.
pub const PROTO_MIN: u32 = 0;

/// Most nodes in a cache file, and most bytes of one.
const MOST_NODES: usize = 1_000;
const MOST_BYTES: u64 = 256 * 1024;
/// Most nodes one warning tells about.
const MOST_SHOWN: usize = 5;
/// The program that `node update` sends is a file of at most this many bytes.
pub(crate) const MOST_PROGRAM_BYTES: u64 = 256 * 1024 * 1024;
const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 24 * HOUR_MS;
/// `until_ms` of an ignore that never ends.
const FOREVER: u64 = u64::MAX;

static COMMIT: Option<&str> = option_env!("AZCI_COMMIT");

// ---------------------------------------------------------------------------------------------------------------
// what this program is

/// `0.1.0+g8f21c0a77b3e`: the version of the crate, and 12 characters of the commit the build job names in `AZCI_COMMIT`.
/// A build without it says `+gunknown`.
pub fn build() -> String {
    build_of(COMMIT)
}

/// Whether version `candidate` is newer than `than`: the numbers before the first `-` or `+` compare one by one (missing ones are 0),
/// and a version with a `-` suffix (a prerelease) is older than the same numbers without it. What follows a `+` (the build) is ignored,
/// a `-` inside it included.
pub fn newer(candidate: &str, than: &str) -> bool {
    let numbers = |v: &str| -> Vec<u64> { v.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect() };
    let prerelease = |v: &str| v.split('+').next().unwrap_or("").contains('-');
    let (a, b) = (numbers(candidate), numbers(than));
    for at in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(at).copied().unwrap_or(0), b.get(at).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    !prerelease(candidate) && prerelease(than)
}

fn build_of(commit: Option<&str>) -> String {
    let short: String = commit.map_or("", str::trim).chars().take(12).collect();
    let known = !short.is_empty() && short.chars().all(|c| c.is_ascii_hexdigit());
    let short = if known { short.to_ascii_lowercase() } else { "unknown".to_string() };
    format!("{}+g{short}", env!("CARGO_PKG_VERSION"))
}

/// The triple this program was built for.
pub fn target() -> String {
    let arch = std::env::consts::ARCH;
    match std::env::consts::OS {
        "linux" => format!("{arch}-unknown-linux-{}", if cfg!(target_env = "musl") { "musl" } else { "gnu" }),
        "macos" => format!("{arch}-apple-darwin"),
        "windows" => format!("{arch}-pc-windows-msvc"),
        other => format!("{arch}-unknown-{other}"),
    }
}

/// The CPU baseline of this machine, the best one an artifact of the store can be for (`artifact::BASELINES`).
pub fn cpu() -> String {
    let best = crate::artifact::Machine::here().and_then(|m| m.baselines.first().map(|b| (*b).to_string()));
    let fallback = if std::env::consts::ARCH == "x86_64" { "x86-64" } else { "unknown" };
    best.unwrap_or_else(|| fallback.to_string())
}

/// The five lines `azci __facts` adds to the report of a node.
pub fn facts_lines() -> String {
    format!("azci={}\ncpu={}\ntarget={}\nproto={PROTO}\nsha384={}\n", build(), cpu(), target(), program_sha384())
}

/// The sha384 of the program that runs, as 96 hex digits; empty when the file cannot be read. `node ls` compares it with the
/// sha384 of the signed record that `node update` sent.
pub fn program_sha384() -> String {
    let own = if cfg!(target_os = "linux") { PathBuf::from("/proc/self/exe") } else { std::env::current_exe().unwrap_or_default() };
    crate::replicate::sha384_of(&own).map(|digest| digest_word(&digest)).unwrap_or_default()
}

/// The 96 hex digits of `sha384:<hex>` or `<hex>`, in lower case; empty when the text is another word.
pub(crate) fn digest_word(text: &str) -> String {
    let hex = text.trim().trim_start_matches("sha384:");
    if hex.len() == 96 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        hex.to_ascii_lowercase()
    } else {
        String::new()
    }
}

/// How many jobs run on this machine (the answer of `azci __running`).
pub fn running_here(store: &Store) -> usize {
    store.jobs().iter().filter(|job| !job.state().status.is_final()).count()
}

/// How many jobs the table of `azci status` shows as preparing or running: what a node of an older azci can say.
pub(crate) fn running_in(table: &str) -> usize {
    table
        .lines()
        .filter(|line| matches!(line.split_whitespace().nth(1), Some("preparing" | "running")))
        .count()
}

// ---------------------------------------------------------------------------------------------------------------
// what a node reports

/// The five keys of a node's report. A node of an older azci prints none: `azci` is empty and `proto` is 0. `sha384` is empty
/// for a node that prints no such key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reported {
    pub azci: String,
    pub cpu: String,
    pub target: String,
    pub proto: u32,
    pub sha384: String,
}

/// A word of a report: letters, digits and `. _ + -`, at most 64 of them. Anything else is not one (a node is another
/// machine: what it says is printed, so it must not hold a control character).
fn word(text: &str) -> String {
    let text = text.trim();
    let fits = text.len() <= 64 && text.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c));
    if fits {
        text.to_string()
    } else {
        String::new()
    }
}

pub fn parse_reported(text: &str) -> Reported {
    let value = |key: &str| crate::fsio::field(text, key).map(word).unwrap_or_default();
    let digest = crate::fsio::field(text, "sha384").map(digest_word).unwrap_or_default();
    Reported { azci: value("azci"), cpu: value("cpu"), target: value("target"), proto: value("proto").parse().unwrap_or(0), sha384: digest }
}

/// The processor of a node's report, as the names of an ELF header: `x86_64` or `aarch64`.
pub(crate) fn arch_in(facts: &str) -> Option<&'static str> {
    let arch = crate::fsio::field(facts, "arch")?.split_whitespace().next()?;
    arch_word(arch)
}

/// The system of a node's report: `linux` or `macos`.
pub(crate) fn os_in(facts: &str) -> Option<&'static str> {
    match crate::fsio::field(facts, "os")?.split_whitespace().next()? {
        "linux" => Some("linux"),
        "macos" | "darwin" => Some("macos"),
        _ => None,
    }
}

fn arch_word(name: &str) -> Option<&'static str> {
    match name {
        "x64" | "x86_64" | "amd64" => Some("x86_64"),
        "arm64" | "aarch64" => Some("aarch64"),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The node runs the build of this machine.
    Current,
    /// Another build. The crate version never changes, so there is no order: it is not said which is older.
    Differs,
    /// The node reports no build: an older azci.
    NoReport,
    /// The node's protocol is below the oldest this program speaks with.
    TooOld,
}

/// `judge` for a node that was read: a node whose program has the sha384 of the signed record that `node update` sent counts as
/// current, whatever its build says.
pub fn judge_seen(reference: &str, seen: &Seen, proto_min: u32) -> Verdict {
    match judge(reference, &seen.reported, proto_min) {
        Verdict::Differs if !seen.sent.is_empty() && seen.reported.sha384 == seen.sent => Verdict::Current,
        other => other,
    }
}

/// The build of this machine is the reference. A build without a commit (`+gunknown`) is never taken as the same.
pub fn judge(reference: &str, node: &Reported, proto_min: u32) -> Verdict {
    if node.proto < proto_min {
        return Verdict::TooOld;
    }
    if node.azci.is_empty() {
        return Verdict::NoReport;
    }
    if node.azci == reference && !reference.ends_with("+gunknown") {
        Verdict::Current
    } else {
        Verdict::Differs
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the files: what was read of the nodes, and which nodes are left alone

/// What was read of a node and when, and when `azci run` last told about it. `sent` is the sha384 of the program that `node update`
/// put there under a signed record; empty when none was.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub reported: Reported,
    pub read_ms: u64,
    pub told_ms: u64,
    pub sent: String,
}

pub type Cache = BTreeMap<String, Seen>;

/// A node that is left alone: until its build or the build of this machine changes (`until_ms` 0), until a time, or for good.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ignore {
    pub azci_seen: String,
    pub reference_seen: String,
    pub until_ms: u64,
}

fn folder(store: &Store) -> PathBuf {
    store.root.join("update")
}

fn read_lines(file: &Path) -> Result<Vec<String>, String> {
    let Ok(meta) = fs::metadata(file) else { return Ok(Vec::new()) };
    if meta.len() > MOST_BYTES {
        return Err(format!("{} is over {} KiB and is not read: delete it", file.display(), MOST_BYTES / 1024));
    }
    let text = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(text.lines().take(MOST_NODES).map(str::to_string).collect())
}

/// Written beside the file and renamed.
fn write_text(file: &Path, text: &str) -> Result<(), String> {
    if text.len() as u64 > MOST_BYTES {
        return Err(format!("{} would be over {} KiB", file.display(), MOST_BYTES / 1024));
    }
    let folder = file.parent().ok_or_else(|| format!("{} has no folder", file.display()))?;
    fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    crate::fsio::write_whole(file, text)
}

fn seen_line(name: &str, seen: &Seen) -> String {
    let r = &seen.reported;
    format!("{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", r.azci, r.cpu, r.target, r.proto, seen.read_ms, seen.told_ms, r.sha384, seen.sent)
}

fn parse_seen(line: &str) -> Option<(String, Seen)> {
    let mut fields = line.split('\t');
    let name = fields.next().filter(|n| node::valid_name(n))?.to_string();
    let reported = Reported {
        azci: word(fields.next()?),
        cpu: word(fields.next()?),
        target: word(fields.next()?),
        proto: fields.next()?.parse().ok()?,
        sha384: String::new(),
    };
    let mut seen = Seen { reported, read_ms: fields.next()?.parse().ok()?, told_ms: fields.next()?.parse().ok()?, sent: String::new() };
    // a file of an earlier azci ends after `told_ms`
    if let Some(digest) = fields.next() {
        seen.reported.sha384 = digest_word(digest);
        seen.sent = digest_word(fields.next()?);
    }
    fields.next().is_none().then_some((name, seen))
}

pub fn load_seen(store: &Store) -> Result<Cache, String> {
    let lines = read_lines(&folder(store).join("seen.tsv"))?;
    Ok(lines.iter().filter_map(|l| parse_seen(l)).collect())
}

pub fn save_seen(store: &Store, cache: &Cache) -> Result<(), String> {
    let text: String = cache.iter().take(MOST_NODES).map(|(name, seen)| seen_line(name, seen)).collect();
    write_text(&folder(store).join("seen.tsv"), &text)
}

fn parse_ignore(line: &str) -> Option<(String, Ignore)> {
    let mut fields = line.split('\t');
    let name = fields.next().filter(|n| node::valid_name(n))?.to_string();
    let ignore = Ignore {
        azci_seen: word(fields.next()?),
        reference_seen: word(fields.next()?),
        until_ms: fields.next()?.parse().ok()?,
    };
    fields.next().is_none().then_some((name, ignore))
}

pub fn load_ignores(store: &Store) -> Result<BTreeMap<String, Ignore>, String> {
    let lines = read_lines(&folder(store).join("ignored.tsv"))?;
    Ok(lines.iter().filter_map(|l| parse_ignore(l)).collect())
}

pub fn save_ignores(store: &Store, ignores: &BTreeMap<String, Ignore>) -> Result<(), String> {
    let text: String = ignores
        .iter()
        .take(MOST_NODES)
        .map(|(name, i)| format!("{name}\t{}\t{}\t{}\n", i.azci_seen, i.reference_seen, i.until_ms))
        .collect();
    write_text(&folder(store).join("ignored.tsv"), &text)
}

/// Remembers what nodes answered to `__facts`, as read at `now`. A node that runs another build than before is told again.
pub fn record(store: &Store, reads: &[(String, String)], now: u64) {
    if reads.is_empty() {
        return;
    }
    let Ok(mut cache) = load_seen(store) else { return };
    for (name, text) in reads {
        if !node::valid_name(name) {
            continue;
        }
        let reported = parse_reported(text);
        let before = cache.get(name);
        let told_ms = before.filter(|s| s.reported.azci == reported.azci).map_or(0, |s| s.told_ms);
        let sent = before.map(|s| s.sent.clone()).unwrap_or_default();
        cache.insert(name.clone(), Seen { reported, read_ms: now, told_ms, sent });
    }
    while cache.len() > MOST_NODES {
        let Some(oldest) = cache.iter().min_by_key(|(_, s)| s.read_ms).map(|(n, _)| n.clone()) else { break };
        cache.remove(&oldest);
    }
    let _ = save_seen(store, &cache);
}

// ---------------------------------------------------------------------------------------------------------------
// settings

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub on: bool,
    /// A node is told about at most once in this many hours.
    pub hours: u64,
}

/// `AZCI_UPDATE_HINT=off` (or `0`, `false`) turns the warning off, `on` turns it on; else `[update]` in `ci.toml` of the
/// AzCI folder: `hint = false`, `hint_hours = 1 to 720` (24 if absent).
pub fn settings(store: &Store, variable: Option<&str>) -> Settings {
    let mut set = Settings { on: true, hours: 24 };
    let table = fs::read_to_string(store.root.join("ci.toml")).ok().and_then(|t| t.parse::<toml::Table>().ok());
    if let Some(update) = table.as_ref().and_then(|t| t.get("update")).and_then(toml::Value::as_table) {
        if update.get("hint").and_then(toml::Value::as_bool) == Some(false) {
            set.on = false;
        }
        if let Some(hours) = update.get("hint_hours").and_then(toml::Value::as_integer) {
            set.hours = hours.clamp(1, 720) as u64;
        }
    }
    match variable {
        Some("off" | "0" | "false") => set.on = false,
        Some("on" | "1" | "true") => set.on = true,
        _ => {}
    }
    set
}

// ---------------------------------------------------------------------------------------------------------------
// the warning

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IgnoreMode {
    /// Until the build of the node or of this machine changes.
    Build,
    Days(u64),
    Forever,
    Clear,
}

/// The entry of `node ignore-version`, `None` for `--clear`.
pub fn ignore_entry(mode: IgnoreMode, node_azci: &str, reference: &str, now: u64) -> Option<Ignore> {
    let until_ms = match mode {
        IgnoreMode::Build => 0,
        IgnoreMode::Days(days) => now.saturating_add(days.saturating_mul(DAY_MS)),
        IgnoreMode::Forever => FOREVER,
        IgnoreMode::Clear => return None,
    };
    Some(Ignore { azci_seen: node_azci.to_string(), reference_seen: reference.to_string(), until_ms })
}

pub fn is_ignored(entry: Option<&Ignore>, node_azci: &str, reference: &str, now: u64) -> bool {
    match entry {
        None => false,
        Some(i) if i.until_ms == FOREVER => true,
        Some(i) if i.until_ms == 0 => i.azci_seen == node_azci && i.reference_seen == reference,
        Some(i) => now < i.until_ms,
    }
}

fn shown(reported: &Reported) -> &str {
    if reported.azci.is_empty() {
        "an older azci"
    } else {
        reported.azci.as_str()
    }
}

fn block(name: &str, seen: &Seen, verdict: Verdict, reference: &str, now: u64, proto_min: u32) -> String {
    let read = crate::clock::ago(now.saturating_sub(seen.read_ms) / 1000);
    let first = match verdict {
        Verdict::NoReport => format!(
            "AzCI: node {name} does not report its version (an older azci), this machine runs {reference} (read {read})."
        ),
        Verdict::TooOld => format!(
            "AzCI: node {name} speaks protocol {}, this machine needs {proto_min} or newer: a job for it will probably fail (read {read}).",
            seen.reported.proto
        ),
        _ => format!(
            "AzCI: node {name} runs azci {}, this machine runs {reference} (read {read}). The builds differ.",
            shown(&seen.reported)
        ),
    };
    format!("{first}\n      Update it: azci node update {name}    Silence it: azci node ignore-version {name}")
}

/// The warning for the nodes in `known` (their names, in order): at most 5 nodes, each one told once in `hours` hours, none
/// that is current or ignored. The nodes it tells about get `told_ms = now` in `cache`.
pub fn hint_text(
    cache: &mut Cache,
    ignores: &BTreeMap<String, Ignore>,
    known: &[String],
    reference: &str,
    now: u64,
    hours: u64,
    proto_min: u32,
) -> Option<String> {
    let mut blocks: Vec<String> = Vec::new();
    let mut more = 0usize;
    for name in known {
        let Some(seen) = cache.get_mut(name) else { continue };
        let verdict = judge_seen(reference, seen, proto_min);
        if verdict == Verdict::Current || is_ignored(ignores.get(name), &seen.reported.azci, reference, now) {
            continue;
        }
        if seen.told_ms != 0 && now.saturating_sub(seen.told_ms) < hours.saturating_mul(HOUR_MS) {
            continue;
        }
        if blocks.len() >= MOST_SHOWN {
            more += 1;
            continue;
        }
        blocks.push(block(name, seen, verdict, reference, now, proto_min));
        seen.told_ms = now;
    }
    if blocks.is_empty() {
        return None;
    }
    if more > 0 {
        blocks.push(format!("and {more} more: azci node ls"));
    }
    Some(blocks.join("\n"))
}

/// What `azci run` prints after the job code: from what was read of the nodes earlier, and no message is sent. `None`: there is
/// no hint to give, or the warning is off.
pub fn hint(store: &Store, variable: Option<&str>) -> Option<String> {
    let set = settings(store, variable);
    if !set.on {
        return None;
    }
    let known = node::names(store);
    if known.is_empty() {
        return None;
    }
    let mut cache = match load_seen(store) {
        Ok(cache) => cache,
        Err(why) => return Some(format!("AzCI: {why}")),
    };
    let ignores = load_ignores(store).unwrap_or_default();
    let text = hint_text(&mut cache, &ignores, &known, &build(), now_ms(), set.hours, PROTO_MIN)?;
    let _ = save_seen(store, &cache);
    Some(text)
}

/// Before a job is sent to a node: when the build of the node was not read for the number of hours of the warning, read it
/// (one `__facts`). A node that does not answer is not an error here: the job's own send says so.
pub fn refresh(store: &Store, node: &Node, variable: Option<&str>) {
    let set = settings(store, variable);
    if !set.on {
        return;
    }
    let now = now_ms();
    let fresh = load_seen(store)
        .ok()
        .and_then(|cache| cache.get(&node.name).map(|s| now.saturating_sub(s.read_ms) < set.hours.saturating_mul(HOUR_MS)))
        .unwrap_or(false);
    if fresh {
        return;
    }
    if let Some(text) = node::facts(node) {
        record(store, &[(node.name.clone(), text)], now);
    }
}

/// The error of a send to a node, with the line that says the node runs another build, when it does.
pub fn after_failure(store: &Store, name: &str, why: String) -> String {
    let Ok(cache) = load_seen(store) else { return why };
    let Some(seen) = cache.get(name) else { return why };
    let reference = build();
    if judge_seen(&reference, seen, PROTO_MIN) == Verdict::Current {
        return why;
    }
    format!("{why}\nnode {name} runs {}, this machine runs {reference}: azci node update {name}", shown(&seen.reported))
}

/// What `azci node ls` says about the build of a node.
pub fn status_word(cache: &Cache, ignores: &BTreeMap<String, Ignore>, name: &str, reference: &str, now: u64) -> String {
    let Some(seen) = cache.get(name) else { return "version not read".to_string() };
    let ignored = is_ignored(ignores.get(name), &seen.reported.azci, reference, now);
    let word = match judge_seen(reference, seen, PROTO_MIN) {
        Verdict::Current => format!("azci {}", seen.reported.azci),
        Verdict::NoReport => "azci version not reported (an older azci)".to_string(),
        Verdict::Differs => format!("azci {} (differs)", seen.reported.azci),
        Verdict::TooOld => format!("azci {} (protocol {})", shown(&seen.reported), seen.reported.proto),
    };
    if ignored {
        format!("{word}, ignored")
    } else {
        word
    }
}

/// `azci node ignore-version <name> [--for DAYS | --forever | --clear]`
pub fn ignore_command(store: &Store, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: azci node ignore-version <name> [--for DAYS | --forever | --clear]";
    let (mut name, mut mode) = (None::<String>, IgnoreMode::Build);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--forever" => mode = IgnoreMode::Forever,
            "--clear" => mode = IgnoreMode::Clear,
            "--for" => {
                let days = args.next().and_then(|d| d.parse::<u64>().ok()).filter(|d| (1..=3650).contains(d));
                mode = IgnoreMode::Days(days.ok_or("--for needs a number of days, 1 to 3650")?);
            }
            _ if name.is_none() && !arg.starts_with('-') => name = Some(arg.clone()),
            _ => return Err(USAGE.to_string()),
        }
    }
    let name = name.ok_or(USAGE)?;
    let node = Node::load(store, &name)?;
    let (now, reference) = (now_ms(), build());
    let mut ignores = load_ignores(store)?;
    let azci = if mode == IgnoreMode::Build {
        let known = load_seen(store).ok().and_then(|cache| cache.get(&name).map(|s| s.reported.azci.clone()));
        match known {
            Some(azci) => azci,
            None => {
                let text = node::facts(&node).ok_or_else(|| {
                    format!("node {name} does not answer: its build is not known, so there is nothing to ignore yet")
                })?;
                record(store, &[(name.clone(), text.clone())], now);
                parse_reported(&text).azci
            }
        }
    } else {
        String::new()
    };
    let said = match ignore_entry(mode, &azci, &reference, now) {
        Some(entry) => {
            ignores.insert(name.clone(), entry);
            match mode {
                IgnoreMode::Days(days) => format!("node {name}: no warning for {days} days"),
                IgnoreMode::Forever => {
                    format!("node {name}: no warning for good (azci node ignore-version {name} --clear ends it)")
                }
                _ => format!("node {name}: no warning until the build of the node or of this machine changes"),
            }
        }
        None => {
            ignores.remove(&name);
            format!("node {name}: the warning is on again")
        }
    };
    save_ignores(store, &ignores)?;
    crate::say(&said);
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// the program that goes to a node

/// A program of AzCI, ready to be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub file: PathBuf,
    pub sha384: String,
    pub bytes: u64,
    /// `x86_64` or `aarch64`
    pub arch: &'static str,
    /// `linux` or `macos`
    pub os: &'static str,
}

/// The processor an ELF file is for, from its first 20 bytes: 64 bits, little endian, x86-64 or AArch64.
pub fn elf_arch(head: &[u8]) -> Result<&'static str, String> {
    if head.len() < 20 || !head.starts_with(b"\x7fELF") {
        return Err("not a program of Linux (no ELF header)".to_string());
    }
    if head[4] != 2 || head[5] != 1 {
        return Err("not a 64 bit little endian program".to_string());
    }
    match u16::from_le_bytes([head[18], head[19]]) {
        0x3e => Ok("x86_64"),
        0xb7 => Ok("aarch64"),
        other => Err(format!("a program for the processor {other:#x}: only x86-64 and aarch64 are nodes")),
    }
}

/// The processor of a Mach-O file of a Mac, from its first 8 bytes: 64 bits, little endian, x86-64 or arm64.
pub fn macho_arch(head: &[u8]) -> Result<&'static str, String> {
    if head.len() < 8 || head[..4] != [0xcf, 0xfa, 0xed, 0xfe] {
        return Err("not a program of a Mac (no Mach-O header)".to_string());
    }
    match u32::from_le_bytes([head[4], head[5], head[6], head[7]]) {
        0x0100_0007 => Ok("x86_64"),
        0x0100_000c => Ok("aarch64"),
        other => Err(format!("a program for the processor {other:#x}: only x86-64 and arm64 are nodes")),
    }
}

/// The system and the processor a program is for, from its first 20 bytes: an ELF file is Linux, a Mach-O file is a Mac.
pub fn system_of(head: &[u8]) -> Result<(&'static str, &'static str), String> {
    if head.starts_with(b"\x7fELF") {
        return elf_arch(head).map(|arch| ("linux", arch));
    }
    if head.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]) {
        return macho_arch(head).map(|arch| ("macos", arch));
    }
    Err("not a program of Linux or of a Mac (no ELF header, no Mach-O header)".to_string())
}

impl Program {
    pub fn read(file: &Path, digest: &dyn Fn(&Path) -> Result<String, String>) -> Result<Program, String> {
        let failed = |e: std::io::Error| format!("{}: {e}", file.display());
        let bytes = fs::metadata(file).map_err(failed)?.len();
        if bytes > MOST_PROGRAM_BYTES {
            return Err(format!("{} is over {} MiB: that is no AzCI", file.display(), MOST_PROGRAM_BYTES >> 20));
        }
        let mut head = [0u8; 20];
        fs::File::open(file).and_then(|mut f| f.read_exact(&mut head)).map_err(failed)?;
        let (os, arch) = system_of(&head).map_err(|why| format!("{}: {why}", file.display()))?;
        // the digest of the stores is `sha384:<hex>`; sha384sum on the node says the hex only
        let made = digest(file)?;
        let sha384 = made.strip_prefix("sha384:").unwrap_or(&made).to_ascii_lowercase();
        Ok(Program { file: file.to_path_buf(), sha384, bytes, arch, os })
    }
}

/// The 96 hex digits of a sha384 in the answer of `sha384sum`, `shasum -a 384` or `openssl dgst -sha384`.
pub(crate) fn hex_of(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || c == '=')
        .find(|w| w.len() == 96 && w.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
}

// ---------------------------------------------------------------------------------------------------------------
// `azci node update`

/// A node that was asked and said nothing.
pub(crate) const SILENT: &str = "the node does not answer";

/// What `node update` does to the machines, in the order it asks for it. The real one speaks ssh; the tests have a made-up one.
pub trait Fleet {
    /// What `azci __facts` says there, or why it cannot be asked: a key that this command cannot read is not a node that does not answer.
    fn facts(&self, name: &str) -> Result<String, String>;
    /// How many jobs are preparing or running there.
    fn running(&self, name: &str) -> Option<usize>;
    /// The sha384 of the program there.
    fn digest(&self, name: &str) -> Option<String>;
    /// Writes the file to `azci.new` next to the program there and answers the sha384 the node made of it.
    fn send(&self, name: &str, file: &Path) -> Result<String, String>;
    /// Keeps the old program as `azci.prev` and puts `azci.new` in its place, in one rename.
    fn swap(&self, name: &str) -> Result<(), String>;
    /// Puts `azci.prev` back.
    fn restore(&self, name: &str) -> Result<(), String>;
    /// Deletes `azci.new`.
    fn discard(&self, name: &str);
    /// Keeps the sha384 of the program that the signed record names for the node: `node ls` takes a node that runs it as current.
    fn sent(&self, name: &str, sha384: &str);
    /// The job of `node add` that prints a line, with the program there.
    fn smoke(&self, name: &str) -> Result<(), String>;
    /// Whether the program there never passed its smoke job ([`UNPROVEN`]): the answer to its install was lost, or the old one could not go back.
    fn unproven(&self, _name: &str) -> bool {
        false
    }
    /// The program there passed its smoke job.
    fn proven(&self, _name: &str) {}
    /// The check of the folders that the new program makes at its start (`azci.new __store-check`), before the rename: the lines of its
    /// refusals, each with its chmod command, as the error.
    fn store_check(&self, name: &str) -> Result<(), String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// One line: from, to.
    Updated(String),
    /// The program there is the file given.
    Current(String),
    /// A job runs there.
    Refused(String),
    Failed(String),
    /// `--dry-run`: what would happen.
    Planned(Vec<String>),
}

impl Outcome {
    /// Does the exit code stay 0?
    pub fn is_ok(&self) -> bool {
        matches!(self, Outcome::Updated(_) | Outcome::Current(_) | Outcome::Planned(_))
    }

    pub fn text(&self, name: &str) -> String {
        match self {
            Outcome::Updated(line) | Outcome::Current(line) => format!("{name}: {line}"),
            Outcome::Refused(why) => format!("{name}: refused, {why}"),
            Outcome::Failed(why) => format!("{name}: failed, {why}"),
            Outcome::Planned(lines) => {
                let mut text = format!("{name}: dry run, nothing was changed");
                for line in lines {
                    text.push_str("\n    ");
                    text.push_str(line);
                }
                text
            }
        }
    }
}

fn refused(busy: usize, name: &str) -> Outcome {
    let jobs = if busy == 1 { "1 job runs".to_string() } else { format!("{busy} jobs run") };
    Outcome::Refused(format!("{jobs} there; wait for it, or cancel it with `azci cancel <job> --node {name}`"))
}

/// Replaces the program on one node. `programs` gives the program for a system (`linux` or `macos`) and a processor (`x86_64` or `aarch64`).
///
/// Order: the node's facts, the jobs that run there (none), the program there against the file (same: done), the copy as
/// `azci.new` with its sha384 made on the node, the jobs again right before the rename, the rename, the sha384 of what
/// stands there now, the smoke job, the facts again. Whatever fails after the rename puts the old program back.
pub fn update_node(
    fleet: &dyn Fleet,
    name: &str,
    programs: &dyn Fn(&str, &str) -> Result<Program, String>,
    dry_run: bool,
) -> Outcome {
    let facts = match fleet.facts(name) {
        Ok(facts) => facts,
        Err(why) => return Outcome::Failed(why),
    };
    let before = parse_reported(&facts);
    let (Some(os), Some(arch)) = (os_in(&facts), arch_in(&facts)) else {
        return Outcome::Failed("its report names no system or processor: is it a node of this AzCI?".to_string());
    };
    let program = match programs(os, arch) {
        Ok(program) => program,
        Err(why) => return Outcome::Failed(why),
    };
    if let Some(why) = crate::program_source::stays(&before.azci, &program.file) {
        return Outcome::Refused(format!("{why}; azci node update {name} --binary FILE puts a file of yours there"));
    }
    match fleet.running(name) {
        Some(0) => {}
        Some(busy) => return refused(busy, name),
        None => return Outcome::Failed("cannot tell whether a job runs there".to_string()),
    }
    let put_back = |why: String| match fleet.restore(name) {
        Ok(()) => format!("{why}; the old program is back"),
        Err(e) => format!("{why}; and the old program could not be put back: {e}"),
    };
    // the node's own text already begins with it: say it once
    let smoke_failed = |why: String| if why.starts_with("the smoke job failed") { why } else { format!("the smoke job failed: {why}") };
    if fleet.digest(name).as_deref() == Some(program.sha384.as_str()) {
        if fleet.unproven(name) {
            if dry_run {
                return Outcome::Planned(vec!["the program there is this one, and no smoke job passed with it yet: run one; the old program goes back if it fails".to_string()]);
            }
            if let Err(why) = fleet.smoke(name) {
                return Outcome::Failed(put_back(smoke_failed(why)));
            }
            fleet.proven(name);
        }
        fleet.sent(name, &program.sha384);
        return Outcome::Current(format!(
            "the program there is {} already (sha384 {})",
            program.file.display(),
            id12(&program.sha384)
        ));
    }
    if dry_run {
        return Outcome::Planned(vec![
            format!("the node runs {}, a {os} {arch} machine", shown(&before)),
            format!("send {} ({} bytes, sha384 {})", program.file.display(), program.bytes, id12(&program.sha384)),
            "check the sha384 on the node, ask again for running jobs, let the new program check the folders of the node, keep the old program as ~/.local/bin/azci.prev".to_string(),
            "replace ~/.local/bin/azci in one rename, run a smoke job; the old program goes back if it fails".to_string(),
        ]);
    }
    let sent = match fleet.send(name, &program.file) {
        Ok(digest) => digest,
        Err(why) => {
            fleet.discard(name);
            return Outcome::Failed(why);
        }
    };
    if sent != program.sha384 {
        fleet.discard(name);
        return Outcome::Failed(format!(
            "the copy on the node has the sha384 {}, the file here {}: nothing was replaced",
            id12(&sent),
            id12(&program.sha384)
        ));
    }
    match fleet.running(name) {
        Some(0) => {}
        Some(busy) => {
            fleet.discard(name);
            return refused(busy, name);
        }
        None => {
            fleet.discard(name);
            return Outcome::Failed("cannot tell whether a job runs there".to_string());
        }
    }
    // the new program checks the folders of the node the way its start does: a refusal keeps the old program in place
    if let Err(lines) = fleet.store_check(name) {
        fleet.discard(name);
        return Outcome::Failed(format!("the folders of the node are refused by the new program, and the old program stays in place:\n{lines}"));
    }
    if let Err(why) = fleet.swap(name) {
        fleet.discard(name);
        return Outcome::Failed(why);
    }
    if fleet.digest(name).as_deref() != Some(program.sha384.as_str()) {
        return Outcome::Failed(put_back("the program there is not the one that was sent".to_string()));
    }
    if let Err(why) = fleet.smoke(name) {
        return Outcome::Failed(put_back(smoke_failed(why)));
    }
    fleet.proven(name);
    fleet.sent(name, &program.sha384);
    let after = fleet.facts(name).map(|text| parse_reported(&text)).unwrap_or_default();
    let now_runs = if after.azci.is_empty() { format!("sha384 {}", id12(&program.sha384)) } else { after.azci.clone() };
    Outcome::Updated(format!(
        "{} -> {now_runs} ({}, {}, sha384 checked before and after the rename, old program kept as ~/.local/bin/azci.prev)",
        shown(&before),
        if after.target.is_empty() { arch } else { after.target.as_str() },
        if after.cpu.is_empty() { "cpu not reported" } else { &after.cpu },
    ))
}

/// A node over ssh: the real `Fleet`. What it reads of `__facts` goes to the cache of the warning.
pub struct SshFleet<'a> {
    pub store: &'a Store,
}

pub(crate) fn digest_script(file: &str) -> String {
    format!(
        "f={file}; if command -v sha384sum >/dev/null 2>&1; then sha384sum \"$f\"; \
         elif command -v shasum >/dev/null 2>&1; then shasum -a 384 \"$f\"; \
         elif command -v openssl >/dev/null 2>&1; then openssl dgst -sha384 \"$f\"; \
         else echo 'no sha384sum, shasum or openssl on the node' >&2; exit 3; fi"
    )
}

const THERE_DIR: &str = "\"$HOME\"/.local/bin";

/// A shell fragment that gives `new` the mode of `old` (0755 when `old` is missing), with the execute bit set wherever the read bit is:
/// the accounts that run the program there run the new one, whatever the umask of the shell is. `old` and `new` are shell words.
pub fn mode_like_script(old: &str, new: &str) -> String {
    format!(
        "m=$(stat -c %a {old} 2>/dev/null || stat -f %Lp {old} 2>/dev/null || echo 755); m=$(printf %s \"$m\" | tail -c 3); \
         n=$((0$m)); n=$((n | ((n & 0444) >> 2) | 0100)); chmod \"$(printf %o \"$n\")\" {new}"
    )
}

/// The mark beside the program on a node from the moment it is replaced until its smoke job passed. An install whose answer was lost leaves it, and
/// the next one knows that `azci.prev` is the program that worked.
const UNPROVEN: &str = "azci.unproven";

/// The script that puts `azci.new` in the place of the program, in the folder of both. The program that worked last is kept as `azci.prev`: one that
/// never passed its smoke job does not take that place.
pub(crate) fn swap_script() -> String {
    format!(
        "set -e; cd {THERE_DIR}; if [ -f azci ] && ! {{ [ -f {UNPROVEN} ] && [ -f azci.prev ]; }}; then ln -f azci azci.prev; fi; : > {UNPROVEN}; mv -f azci.new azci"
    )
}

/// The script that puts the kept program back.
pub(crate) fn restore_script() -> String {
    format!("set -e; cd {THERE_DIR}; mv -f azci.prev azci; rm -f {UNPROVEN}")
}

/// The script that says that the program there passed its smoke job.
pub(crate) fn proven_script() -> String {
    format!("rm -f {THERE_DIR}/{UNPROVEN}")
}

/// The script that ends with 0 when the program there never passed its smoke job and an older one is kept.
pub(crate) fn unproven_script() -> String {
    format!("cd {THERE_DIR} && [ -f {UNPROVEN} ] && [ -f azci.prev ]")
}

/// Copies the program to the node as `azci.new` and answers the sha384 that the node made of it.
pub(crate) fn receive(node: &Node, file: &Path) -> Result<String, String> {
    let input = fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let out = node
        .ssh(&receive_script())
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("ssh: {e}"))?;
    if !out.status.success() {
        let said: String = String::from_utf8_lossy(&out.stderr).trim().chars().take(200).collect();
        return Err(format!("copying the program failed ({}): {said}", out.status));
    }
    hex_of(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| "the node answered no sha384".to_string())
}

/// `azci node add` and `azci install --ssh`: the program goes to the node, which checks its digest, and the new program checks the folders there.
/// Then it takes the place of the old one. Answers whether an old one is kept.
pub(crate) fn place(node: &Node, program: &Program) -> Result<bool, String> {
    let discard = |why: String| {
        let _ = must(&mut node.ssh(&format!("rm -f {THERE_DIR}/azci.new")), "deleting azci.new");
        why
    };
    let sent = receive(node, &program.file).map_err(discard)?;
    if sent != program.sha384 {
        return Err(discard(format!(
            "the copy on the node has the sha384 {}, the file here {}: nothing was replaced",
            id12(&sent),
            id12(&program.sha384)
        )));
    }
    let there = node.ssh(&format!("[ ! -f {THERE_DIR}/azci ] || {THERE_DIR}/azci.new __store-check")).stdin(Stdio::null()).output().map_err(|e| format!("ssh: {e}"))?;
    if !there.status.success() {
        let said = [&there.stdout, &there.stderr].map(|text| String::from_utf8_lossy(text).trim().to_string()).join("\n");
        return Err(discard(format!("the folders of the node are refused by the new program, and nothing was replaced:\n{}", said.trim())));
    }
    must(&mut node.ssh(&swap_script()), "replacing the program")
        .map_err(|why| format!("{why}. The node may run the new program already: run the same command again, it takes the old one back when the new one does not work"))?;
    Ok(node.ssh(&unproven_script()).stdin(Stdio::null()).output().is_ok_and(|out| out.status.success()))
}

/// Puts the kept program back after a failure, and says in the reason whether that worked.
pub(crate) fn put_back(node: &Node, why: String) -> String {
    match must(&mut node.ssh(&restore_script()), "putting the old program back") {
        Ok(()) => format!("{why}; the old program is back"),
        Err(e) => format!("{why}; and the old program could not be put back: {e}"),
    }
}

/// The smoke job passed.
pub(crate) fn prove(node: &Node) {
    let _ = must(&mut node.ssh(&proven_script()), "ending the install");
}

/// The script that takes the new program from its input into `azci.new` on a node, gives it the mode of the program there, and prints
/// its digest.
fn receive_script() -> String {
    format!(
        "set -e; mkdir -p {THERE_DIR}; cat > {THERE_DIR}/azci.new; {}; {}",
        mode_like_script(&format!("{THERE_DIR}/azci"), &format!("{THERE_DIR}/azci.new")),
        digest_script(&format!("{THERE_DIR}/azci.new"))
    )
}

/// Runs a command and keeps the first words of what it said on stderr when it fails.
fn must(command: &mut Command, what: &str) -> Result<(), String> {
    let out = command.stdin(Stdio::null()).output().map_err(|e| format!("{what}: ssh: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let said: String = String::from_utf8_lossy(&out.stderr).trim().chars().take(200).collect();
    let said = if said.is_empty() { String::new() } else { format!(": {said}") };
    Err(format!("{what} failed ({}){said}", out.status))
}

impl Fleet for SshFleet<'_> {
    fn facts(&self, name: &str) -> Result<String, String> {
        let node = Node::load(self.store, name)?;
        node.check_cli_key()?;
        let text = node::facts(&node).ok_or(SILENT)?;
        record(self.store, &[(name.to_string(), text.clone())], now_ms());
        Ok(text)
    }

    fn running(&self, name: &str) -> Option<usize> {
        let node = Node::load(self.store, name).ok()?;
        node.check_cli_key().ok()?;
        let asked = node::ask(&mut node.azci(&["__running".to_string()])).and_then(|t| t.trim().parse::<usize>().ok());
        // an azci that has no `__running` can still print its table
        asked.or_else(|| node::ask(&mut node.azci(&["status".to_string()])).map(|table| running_in(&table)))
    }

    fn digest(&self, name: &str) -> Option<String> {
        let node = Node::load(self.store, name).ok()?;
        node.check_cli_key().ok()?;
        hex_of(&node::ask(&mut node.ssh(&digest_script(&format!("{THERE_DIR}/azci"))))?)
    }

    fn send(&self, name: &str, file: &Path) -> Result<String, String> {
        let node = Node::load(self.store, name)?;
        node.check_cli_key()?;
        receive(&node, file)
    }

    fn unproven(&self, name: &str) -> bool {
        Node::load(self.store, name).is_ok_and(|node| {
            node.check_cli_key().is_ok() && node.ssh(&unproven_script()).stdin(Stdio::null()).output().is_ok_and(|out| out.status.success())
        })
    }

    fn proven(&self, name: &str) {
        if let Ok(node) = Node::load(self.store, name) {
            if node.check_cli_key().is_ok() {
                prove(&node);
            }
        }
    }

    fn swap(&self, name: &str) -> Result<(), String> {
        let node = Node::load(self.store, name)?;
        node.check_cli_key()?;
        must(&mut node.ssh(&swap_script()), "replacing the program")
    }

    fn restore(&self, name: &str) -> Result<(), String> {
        let node = Node::load(self.store, name)?;
        node.check_cli_key()?;
        must(&mut node.ssh(&restore_script()), "putting the old program back")
    }

    fn discard(&self, name: &str) {
        if let Ok(node) = Node::load(self.store, name) {
            if node.check_cli_key().is_ok() {
                let _ = must(&mut node.ssh(&format!("rm -f {THERE_DIR}/azci.new")), "deleting azci.new");
            }
        }
    }

    fn sent(&self, name: &str, sha384: &str) {
        let Ok(mut cache) = load_seen(self.store) else { return };
        if let Some(seen) = cache.get_mut(name) {
            seen.sent = digest_word(sha384);
            let _ = save_seen(self.store, &cache);
        }
    }

    fn smoke(&self, name: &str) -> Result<(), String> {
        let node = Node::load(self.store, name)?;
        node.check_cli_key()?;
        node::smoke(self.store, &node)
    }

    fn store_check(&self, name: &str) -> Result<(), String> {
        let node = Node::load(self.store, name)?;
        node.check_cli_key()?;
        let out = node.ssh(&format!("{THERE_DIR}/azci.new __store-check")).stdin(Stdio::null()).output().map_err(|e| format!("ssh: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let said = if said.is_empty() { String::from_utf8_lossy(&out.stderr).trim().chars().take(400).collect() } else { said };
        Err(said)
    }
}

/// `azci node update <name> [--binary FILE] [--dry-run]`, `azci node update --all [--binary FILE] [--dry-run]`
pub fn update_command(store: &Store, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: azci node update NAME or --all (`azci node --help` lists the flags)";
    let (mut name, mut all, mut dry_run, mut binary) = (None::<String>, false, false, None::<PathBuf>);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--all" => all = true,
            "--dry-run" => dry_run = true,
            "--binary" => binary = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            _ if name.is_none() && !arg.starts_with('-') => name = Some(arg.clone()),
            _ => return Err(USAGE.to_string()),
        }
    }
    let names = match (name, all) {
        (Some(name), false) => {
            Node::load(store, &name)?.check_cli_key()?;
            vec![name]
        }
        (None, true) => node::names(store),
        _ => return Err(USAGE.to_string()),
    };
    if names.is_empty() {
        return Err("there are no nodes yet, see `azci node add`".to_string());
    }
    let fleet = SshFleet { store };
    let programs = |os: &str, arch: &str| -> Result<Program, String> {
        // a program goes to a node only when the release key signed for this very file
        node::program_for(store, binary.as_deref(), os, arch)
    };
    let mut not_done = 0;
    for name in &names {
        let outcome = update_node(&fleet, name, &programs, dry_run);
        crate::say(&outcome.text(name));
        if !outcome.is_ok() {
            not_done += 1;
        }
    }
    if not_done > 0 {
        return Err(format!("{not_done} of {} nodes were not updated", names.len()));
    }
    Ok(())
}

#[cfg(test)]
#[path = "update_test.rs"]
mod tests;
