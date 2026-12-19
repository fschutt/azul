//! The audit of the SSH keys of this computer: `~/.ssh`, its `config` and the running agent.
//!
//! It only reads. Each key file is read once, capped, and only the parts that say what the key is
//! are kept: the type, the size, whether it has a passphrase, and the fingerprint of its public half
//! (the OpenSSH format keeps the public half unencrypted in front of the private part; for the other
//! formats the `.pub` file next to it is read). The bytes that were read are zeroed. Nothing of a
//! private key is in the report, a log line or a problem.
//!
//! The report lists the keys with the hosts of `~/.ssh/config` that use each, and [`Finding`]s: what
//! is weak or risky, how bad it is, and the fix ([`AuditFix`]): a button where the app can do it, a
//! sentence where it cannot. The files are read through [`AuditFs`], so the tests run on folders they
//! make; the app passes [`RealFs`] when the person presses the button. Every input is capped
//! ([`AuditLimits`]): a larger folder or file is cut and the report says so.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_keyfind::{name_hint, scan, Kind, Limits as ScanLimits};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    checks::Level,
    ssh_keys::{blob_of_line, fingerprint},
    words::Words,
};

/// The caps of one audit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditLimits {
    /// Files of `~/.ssh` looked at.
    pub files: usize,
    /// Bytes read of one key file.
    pub file_bytes: usize,
    /// Config files read (the main one and its `Include`s).
    pub config_files: usize,
    /// How deep `Include` goes.
    pub config_depth: usize,
    /// Bytes read of one config file.
    pub config_bytes: usize,
    /// Keys of the agent.
    pub agent_keys: usize,
}

impl Default for AuditLimits {
    fn default() -> AuditLimits {
        AuditLimits { files: 256, file_bytes: 64 * 1024, config_files: 64, config_depth: 8, config_bytes: 256 * 1024, agent_keys: 64 }
    }
}

/// What the audit needs to know of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileMeta {
    pub is_dir: bool,
    /// The permission bits (`0o600`); `None` where the system has none (Windows).
    pub mode: Option<u32>,
    /// Seconds since 1970 of the last change.
    pub modified: u64,
}

/// The files the audit reads.
pub trait AuditFs {
    /// The entries of a folder, sorted; empty when it cannot be read.
    fn list(&self, dir: &Path) -> Vec<PathBuf>;
    /// What a file is; `None` when it is not there.
    fn meta(&self, path: &Path) -> Option<FileMeta>;
    /// The first `cap + 1` bytes of a file (the caller sees that it was longer); zeroed on drop.
    fn read(&self, path: &Path, cap: usize) -> Option<Zeroizing<Vec<u8>>>;
}

/// The files of this computer.
pub struct RealFs;

impl AuditFs for RealFs {
    fn list(&self, dir: &Path) -> Vec<PathBuf> {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).map(|it| it.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default();
        entries.sort();
        entries
    }

    fn meta(&self, path: &Path) -> Option<FileMeta> {
        let meta = std::fs::metadata(path).ok()?;
        let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            Some(meta.permissions().mode() & 0o7777)
        };
        #[cfg(not(unix))]
        let mode = None;
        Some(FileMeta { is_dir: meta.is_dir(), mode, modified })
    }

    fn read(&self, path: &Path, cap: usize) -> Option<Zeroizing<Vec<u8>>> {
        let file = std::fs::File::open(path).ok()?;
        let mut bytes = Zeroizing::new(Vec::new());
        file.take(cap as u64 + 1).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }
}

/// What the audit is given: the folders and the public lines the running agent holds.
#[derive(Clone, Debug, Default)]
pub struct AuditInput {
    /// The home folder (`~` in the config).
    pub home: PathBuf,
    /// The SSH folder, `~/.ssh`.
    pub ssh_dir: PathBuf,
    /// The lines of `ssh-add -L` (public keys only); empty when no agent runs.
    pub agent_lines: Vec<String>,
    /// Seconds since 1970.
    pub now: u64,
}

/// The fix of a finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditFix {
    /// Keep the key in the key store and let the app's agent sign with it.
    MoveToKeyring,
    /// Make a new key, put it on the hosts that use the old one, take the old one away.
    Replace,
    /// Make the file (or the folder) readable by its owner only.
    FixMode,
    /// The config names a key file that is not there: take the line out or point it at a key.
    EditConfig,
    /// The same key is in several files: keep one.
    KeepOne,
    /// An option that weakens every host: name the hosts that need it.
    LimitOption,
    /// Nothing to do now; a sentence says what to do later.
    Note,
}

/// One thing the audit found, with its fix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The file it is about (a key or a config file); empty for the agent.
    pub path: String,
    pub level: Level,
    pub words: Words,
    pub fix: AuditFix,
}

/// A key the audit saw: in a file, in the agent, or both.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditedKey {
    /// The private key file; empty for a key only the agent holds.
    pub path: String,
    /// The OpenSSH type name (`ssh-ed25519`), or the PEM label when no public half was found.
    pub algorithm: String,
    /// The size in bits for RSA and DSA.
    pub bits: Option<u32>,
    /// `SHA256:...` of the public half, when it is known.
    pub fingerprint: Option<String>,
    /// `Some(true)`: protected by a passphrase.
    pub encrypted: Option<bool>,
    pub mode: Option<u32>,
    pub modified: u64,
    /// The `Host` patterns of the config whose `IdentityFile` names it; `*` for the default names.
    pub hosts: Vec<String>,
    pub in_agent: bool,
}

/// What the audit found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditReport {
    pub keys: Vec<AuditedKey>,
    pub findings: Vec<Finding>,
    /// The config files that were read.
    pub configs: Vec<String>,
    /// A cap was reached: not everything was read.
    pub truncated: bool,
}

/// One `Host` block of the config with what the audit uses of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostBlock {
    pub patterns: Vec<String>,
    pub identity_files: Vec<String>,
    /// `(option, value)` of the options the audit judges, lower-case names.
    pub options: Vec<(String, String)>,
    /// The file that holds the block.
    pub file: String,
}

/// The config as the audit reads it: the blocks and the files that were read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub blocks: Vec<HostBlock>,
    pub files: Vec<String>,
    pub truncated: bool,
}

/// The options whose value the audit judges.
const JUDGED: [&str; 3] = ["stricthostkeychecking", "forwardagent", "identityagent"];

/// A path of the config with `~` and `%d` read as the home folder; a relative one is in `~/.ssh`.
fn expand(path: &str, input: &AuditInput) -> PathBuf {
    let path = path.trim_matches('"');
    let home = input.home.to_string_lossy();
    let expanded = if let Some(rest) = path.strip_prefix("~/") {
        format!("{home}/{rest}")
    } else {
        path.replace("%d", &home)
    };
    let as_path = PathBuf::from(&expanded);
    if as_path.is_absolute() {
        as_path
    } else {
        input.ssh_dir.join(as_path)
    }
}

/// Whether a file name matches a pattern with `*` and `?`.
fn wildcard(pattern: &str, name: &str) -> bool {
    fn go(p: &[u8], n: &[u8]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some(b'*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some(b'?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    go(pattern.as_bytes(), name.as_bytes())
}

/// The files an `Include` names: a path, or a pattern in its last part.
fn included(fs: &dyn AuditFs, path: &Path) -> Vec<PathBuf> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !name.contains(['*', '?']) {
        return vec![path.to_path_buf()];
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    fs.list(dir).into_iter().filter(|p| p.file_name().is_some_and(|n| wildcard(&name, &n.to_string_lossy()))).collect()
}

/// Reads `~/.ssh/config` and the files it includes, capped. `Match` blocks are kept as blocks whose
/// pattern is `Match ...`: the audit lists them and does not evaluate them.
#[must_use]
pub fn read_config(fs: &dyn AuditFs, input: &AuditInput, limits: &AuditLimits) -> Config {
    let mut config = Config::default();
    let mut current = HostBlock { patterns: vec!["*".to_string()], file: String::new(), ..HostBlock::default() };
    read_config_file(fs, &input.ssh_dir.join("config"), input, limits, 0, &mut config, &mut current);
    if !current.identity_files.is_empty() || !current.options.is_empty() {
        config.blocks.push(current);
    }
    config
}

fn read_config_file(fs: &dyn AuditFs, path: &Path, input: &AuditInput, limits: &AuditLimits, depth: usize, config: &mut Config, current: &mut HostBlock) {
    if depth > limits.config_depth || config.files.len() >= limits.config_files {
        config.truncated = true;
        return;
    }
    let shown = path.to_string_lossy().into_owned();
    if config.files.contains(&shown) {
        // an Include that comes back to a file already read
        config.truncated = true;
        return;
    }
    let Some(bytes) = fs.read(path, limits.config_bytes) else { return };
    config.files.push(shown.clone());
    if bytes.len() > limits.config_bytes {
        config.truncated = true;
    }
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(limits.config_bytes)]).into_owned();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((key, value)) => (key.to_ascii_lowercase(), value.trim_start_matches(|c: char| c.is_whitespace() || c == '=').trim().to_string()),
            None => (line.to_ascii_lowercase(), String::new()),
        };
        match key.as_str() {
            "host" | "match" => {
                let finished = std::mem::take(current);
                if !finished.identity_files.is_empty() || !finished.options.is_empty() {
                    config.blocks.push(finished);
                }
                current.file = shown.clone();
                current.patterns = if key == "host" { value.split_whitespace().map(str::to_string).collect() } else { vec![format!("Match {value}")] };
            }
            "include" => {
                for part in value.split_whitespace() {
                    for file in included(fs, &expand(part, input)) {
                        read_config_file(fs, &file, input, limits, depth + 1, config, current);
                    }
                }
            }
            "identityfile" => {
                if current.file.is_empty() {
                    current.file = shown.clone();
                }
                current.identity_files.push(value);
            }
            k if JUDGED.contains(&k) => {
                if current.file.is_empty() {
                    current.file = shown.clone();
                }
                current.options.push((k.to_string(), value.to_ascii_lowercase()));
            }
            _ => {}
        }
    }
}

/// Reads the public blob of a line, and from it the type and the size.
struct Public {
    algorithm: String,
    bits: Option<u32>,
    fingerprint: String,
}

fn read_string(buf: &mut &[u8]) -> Option<Vec<u8>> {
    let (head, rest) = buf.split_first_chunk::<4>()?;
    let length = u32::from_be_bytes(*head) as usize;
    let part = rest.get(..length)?.to_vec();
    *buf = &rest[length..];
    Some(part)
}

/// The size in bits of a big number of the SSH format (`mpint`).
fn mpint_bits(number: &[u8]) -> u32 {
    let trimmed: &[u8] = &number[number.iter().take_while(|b| **b == 0).count()..];
    match trimmed.first() {
        Some(first) => (trimmed.len() as u32) * 8 - first.leading_zeros(),
        None => 0,
    }
}

fn public_of_blob(blob: &[u8]) -> Option<Public> {
    let mut rest = blob;
    let algorithm = String::from_utf8(read_string(&mut rest)?).ok()?;
    let bits = match algorithm.as_str() {
        "ssh-rsa" => {
            let _e = read_string(&mut rest)?;
            Some(mpint_bits(&read_string(&mut rest)?))
        }
        "ssh-dss" => Some(mpint_bits(&read_string(&mut rest)?)),
        _ => None,
    };
    Some(Public { algorithm, bits, fingerprint: fingerprint(blob) })
}

fn public_of_line(line: &str) -> Option<Public> {
    public_of_blob(&blob_of_line(line).ok()?)
}

/// The public half and the cipher of an OpenSSH private key text, read from the part in front of
/// the private part (which is never decoded).
fn openssh_public(text: &str) -> Option<Public> {
    let body: Zeroizing<String> = Zeroizing::new(text.lines().map(str::trim).skip_while(|l| !l.contains("BEGIN OPENSSH PRIVATE KEY")).skip(1).take_while(|l| !l.starts_with("-----")).collect());
    let bytes = Zeroizing::new(STANDARD.decode(body.as_bytes()).ok()?);
    let mut rest = bytes.strip_prefix(b"openssh-key-v1\0".as_slice())?;
    for _ in 0..3 {
        read_string(&mut rest)?;
    }
    let (count, after) = rest.split_first_chunk::<4>()?;
    if u32::from_be_bytes(*count) != 1 {
        return None;
    }
    let mut after = after;
    public_of_blob(&read_string(&mut after)?)
}

/// The names in `~/.ssh` that are never keys.
fn not_a_key(name: &str) -> bool {
    name == "config" || name.starts_with("known_hosts") || name.starts_with("authorized_keys") || name.ends_with(".pub") || name == "environment" || name.ends_with(".sock")
}

/// The finding of the type and the size.
fn strength(key: &AuditedKey) -> Option<(Level, &'static str, AuditFix)> {
    let algorithm = key.algorithm.as_str();
    let bits = key.bits.unwrap_or(0);
    Some(match algorithm {
        "ssh-dss" | "dsa" => (Level::Fail, "azworkspace-audit-dsa", AuditFix::Replace),
        "ssh-rsa" | "rsa" if key.bits.is_some() && bits < 2048 => (Level::Fail, "azworkspace-audit-rsa-weak", AuditFix::Replace),
        "ssh-rsa" | "rsa" if key.bits.is_some() && bits < 3072 => (Level::Warn, "azworkspace-audit-rsa-short", AuditFix::Replace),
        a if a.starts_with("ecdsa-") || a == "ec" => (Level::Ok, "azworkspace-audit-ecdsa", AuditFix::Replace),
        "ssh-mldsa44-ed25519" => (Level::Ok, "azworkspace-audit-hybrid", AuditFix::Note),
        "ssh-ed25519" | "ssh-rsa" | "rsa" | "sk-ssh-ed25519@openssh.com" => (Level::Ok, "azworkspace-audit-pq-possible", AuditFix::Note),
        _ => return None,
    })
}

/// Two years, the age from which a key is worth renewing.
const OLD_SECONDS: u64 = 2 * 365 * 24 * 3600;

/// Audits the keys of `input`. Reads only; see the module.
#[must_use]
pub fn audit(fs: &dyn AuditFs, input: &AuditInput, limits: &AuditLimits) -> AuditReport {
    let mut report = AuditReport::default();
    let config = read_config(fs, input, limits);
    report.configs.clone_from(&config.files);
    report.truncated |= config.truncated;
    let find = |path: &str, level: Level, words: Words, fix: AuditFix, findings: &mut Vec<Finding>| findings.push(Finding { path: path.to_string(), level, words, fix });
    let mut findings = Vec::new();

    // the folder itself
    if let Some(mode) = fs.meta(&input.ssh_dir).and_then(|m| m.mode) {
        if mode & 0o077 != 0 {
            find(&input.ssh_dir.to_string_lossy(), Level::Fail, Words::new("azworkspace-audit-dir-mode").arg("mode", format!("{mode:o}")), AuditFix::FixMode, &mut findings);
        }
    }

    // which hosts name which file
    let mut hosts_of: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for block in &config.blocks {
        for file in &block.identity_files {
            let path = expand(file, input);
            let entry = hosts_of.entry(path.clone()).or_default();
            entry.extend(block.patterns.iter().cloned());
            if fs.meta(&path).is_none() && fs.meta(&PathBuf::from(format!("{}.pub", path.display()))).is_none() {
                find(&block.file, Level::Warn, Words::new("azworkspace-audit-identity-missing").arg("file", file).arg("host", block.patterns.join(" ")), AuditFix::EditConfig, &mut findings);
            }
        }
        for (option, value) in &block.options {
            let wide = block.patterns.iter().any(|p| p == "*");
            let risky = (option == "stricthostkeychecking" && (value == "no" || value == "off")) || (option == "forwardagent" && value == "yes" && wide);
            if risky {
                find(&block.file, Level::Warn, Words::new("azworkspace-audit-option").arg("option", option).arg("value", value).arg("host", block.patterns.join(" ")), AuditFix::LimitOption, &mut findings);
            }
        }
    }

    // the key files
    let mut entries = fs.list(&input.ssh_dir);
    if entries.len() > limits.files {
        entries.truncate(limits.files);
        report.truncated = true;
    }
    let scan_limits = ScanLimits { max_bytes: limits.file_bytes, max_hits: 4 };
    for path in entries {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(meta) = fs.meta(&path) else { continue };
        if meta.is_dir || not_a_key(&name) {
            continue;
        }
        let Some(bytes) = fs.read(&path, limits.file_bytes) else { continue };
        let scanned = scan(&bytes, &scan_limits);
        let Some(hit) = scanned.hits.first() else { continue };
        let text = Zeroizing::new(String::from_utf8_lossy(&bytes[..bytes.len().min(limits.file_bytes)]).into_owned());
        drop(bytes);
        let public = match hit.kind {
            Kind::OpenSsh => openssh_public(&text),
            _ => None,
        }
        .or_else(|| fs.read(&PathBuf::from(format!("{}.pub", path.display())), 16 * 1024).and_then(|pubtext| public_of_line(String::from_utf8_lossy(&pubtext).trim())));
        drop(text);
        let label = match &hit.kind {
            Kind::Pem(label) => label.to_ascii_lowercase(),
            Kind::Pkcs8 => "pkcs8".to_string(),
            Kind::Putty => "putty".to_string(),
            Kind::Pgp => "pgp".to_string(),
            Kind::OpenSsh => "openssh".to_string(),
        };
        let mut hosts = hosts_of.get(&path).cloned().unwrap_or_default();
        if name.starts_with("id_") && name_hint(&name).is_some() && hosts.is_empty() {
            // ssh tries the default names for every host
            hosts.push("*".to_string());
        }
        let key = AuditedKey {
            path: path.to_string_lossy().into_owned(),
            algorithm: public.as_ref().map_or(label, |p| p.algorithm.clone()),
            bits: public.as_ref().and_then(|p| p.bits),
            fingerprint: public.map(|p| p.fingerprint),
            encrypted: hit.encrypted,
            mode: meta.mode,
            modified: meta.modified,
            hosts,
            in_agent: false,
        };
        report.keys.push(key);
    }

    // the agent
    let mut agent: Vec<Public> = input.agent_lines.iter().take(limits.agent_keys).filter_map(|l| public_of_line(l.trim())).collect();
    report.truncated |= input.agent_lines.len() > limits.agent_keys;
    for key in &mut report.keys {
        key.in_agent = agent.iter().any(|a| Some(&a.fingerprint) == key.fingerprint.as_ref());
    }
    agent.retain(|a| !report.keys.iter().any(|k| k.fingerprint.as_ref() == Some(&a.fingerprint)));
    for only in agent {
        report.keys.push(AuditedKey { algorithm: only.algorithm, bits: only.bits, fingerprint: Some(only.fingerprint), in_agent: true, ..AuditedKey::default() });
    }

    // the findings of each key
    let mut seen: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for key in &report.keys {
        if let Some(fp) = &key.fingerprint {
            if !key.path.is_empty() {
                seen.entry(fp.clone()).or_default().push(key.path.clone());
            }
        }
        let shown = if key.path.is_empty() { key.fingerprint.clone().unwrap_or_default() } else { key.path.clone() };
        if let Some((level, words, fix)) = strength(key) {
            find(&key.path, level, Words::new(words).arg("key", &shown).arg("type", &key.algorithm).arg("bits", key.bits.unwrap_or(0)), fix, &mut findings);
        }
        if key.path.is_empty() {
            find("", Level::Ok, Words::new("azworkspace-audit-agent-only").arg("key", &shown), AuditFix::Note, &mut findings);
            continue;
        }
        if key.encrypted == Some(false) {
            let fix = if matches!(key.algorithm.as_str(), "ssh-ed25519" | "ssh-mldsa44-ed25519") || key.algorithm.starts_with("ecdsa-") { AuditFix::MoveToKeyring } else { AuditFix::Replace };
            find(&key.path, Level::Warn, Words::new("azworkspace-audit-unencrypted").arg("key", &shown), fix, &mut findings);
        }
        if let Some(mode) = key.mode {
            if mode & 0o077 != 0 {
                find(&key.path, Level::Fail, Words::new("azworkspace-audit-file-mode").arg("key", &shown).arg("mode", format!("{mode:o}")), AuditFix::FixMode, &mut findings);
            }
        }
        if key.hosts.is_empty() && !key.in_agent {
            find(&key.path, Level::Ok, Words::new("azworkspace-audit-unused").arg("key", &shown), AuditFix::Note, &mut findings);
        }
        if key.modified > 0 && input.now.saturating_sub(key.modified) > OLD_SECONDS {
            let years = input.now.saturating_sub(key.modified) / (365 * 24 * 3600);
            find(&key.path, Level::Ok, Words::new("azworkspace-audit-old").arg("key", &shown).arg("years", years), AuditFix::Replace, &mut findings);
        }
    }
    for paths in seen.values().filter(|paths| paths.len() > 1) {
        let unique: BTreeSet<&String> = paths.iter().collect();
        let list: Vec<&str> = unique.iter().map(|s| s.as_str()).collect();
        find(paths[0].as_str(), Level::Ok, Words::new("azworkspace-audit-duplicate").arg("files", list.join(", ")), AuditFix::KeepOne, &mut findings);
    }
    // the worst first, the order of the files within a level
    findings.sort_by(|a, b| b.level.cmp(&a.level).then_with(|| a.path.cmp(&b.path)));
    report.findings = findings;
    report
}

/// The public lines of the running agent (`ssh-add -L`), at most `max`; empty when none runs.
#[must_use]
pub fn agent_lines(max: usize) -> Vec<String> {
    match crate::ssh::run_program_env("ssh-add", &["-L".to_string()], &[], &[], Duration::from_secs(5), 256 * 1024) {
        Ok(Some(raw)) if raw.code == 0 => String::from_utf8_lossy(&raw.stdout).lines().filter(|l| !l.trim().is_empty()).take(max + 1).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
#[path = "ssh_audit_test.rs"]
mod ssh_audit_test;
