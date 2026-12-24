//! The audit of the SSH keys of this computer: `~/.ssh`, its `config` and the running agent.
//!
//! It only reads. Each key file is read once, capped, and only the parts that say what the key is
//! are kept: the type, the size, whether it has a passphrase, and the fingerprint of its public half
//! (the OpenSSH format keeps the public half unencrypted in front of the private part; for the other
//! formats the `.pub` file next to it is read). The bytes that were read are zeroed. Nothing of a
//! private key is in the report, a log line or a problem.
//!
//! The report lists the keys with the hosts of `~/.ssh/config` that use each, and only what a person
//! can do something about: at a key its [`KeyIssue`]s, and for the folder and the config the
//! [`ConfigIssue`]s. What is fine is not in it. The files are read through [`AuditFs`], so the tests
//! run on folders they make; the app passes [`RealFs`] when the person opens the page of the keys.
//! Every input is capped ([`AuditLimits`]): a larger folder or file is cut and the report says so.

use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_keyfind::{name_hint, scan, Kind, Limits as ScanLimits};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use zeroize::Zeroizing;

use crate::ssh_keys::{blob_of_line, fingerprint};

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
}

/// What is wrong with a key, the worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeyIssue {
    /// A type whose signatures no longer hold (DSA).
    Broken,
    /// An RSA key below 2,048 bits.
    TooShort { bits: u32 },
    /// The file has permissions for others than its owner; ssh refuses such a key.
    Readable { mode: u32 },
    /// The private key is on the disk without a password.
    NoPassword,
    /// An RSA key below 3,072 bits.
    Short { bits: u32 },
}

/// What is wrong in the folder of the keys or in the config of ssh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigIssue {
    /// The folder has permissions for others than its owner.
    FolderReadable { folder: String, mode: u32 },
    /// The config names a key file that is not there.
    KeyMissing { file: String, hosts: Vec<String> },
    /// `StrictHostKeyChecking no`: a stranger's computer is taken for these hosts without a question.
    HostsNotChecked { hosts: Vec<String> },
    /// `ForwardAgent yes` for every host: whoever runs one of them can sign in with the keys.
    ForwardedToAll,
}

/// A key the audit saw: in a file, in the agent, or both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditedKey {
    /// The private key file; empty for a key only the agent holds.
    pub path: String,
    /// The OpenSSH type name (`ssh-ed25519`), or the PEM label when no public half was found.
    pub algorithm: String,
    /// The size in bits for RSA and DSA.
    pub bits: Option<u32>,
    /// `SHA256:...` of the public half, when it is known.
    pub fingerprint: Option<String>,
    /// The public line, when the public half is known.
    pub public_line: Option<String>,
    /// The comment of the public line (`anna@laptop`); empty when it has none.
    pub comment: String,
    /// Seconds since 1970 of the last change of the file; 0 when it is not known.
    pub modified: u64,
    /// The `Host` patterns of the config whose `IdentityFile` names it; `*` for the default names.
    pub hosts: Vec<String>,
    pub in_agent: bool,
    /// What is wrong with it, the worst first; empty when nothing is.
    pub issues: Vec<KeyIssue>,
}

/// What the audit found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditReport {
    pub keys: Vec<AuditedKey>,
    pub config: Vec<ConfigIssue>,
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
const JUDGED: [&str; 2] = ["stricthostkeychecking", "forwardagent"];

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
    line: String,
    comment: String,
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
    let line = format!("{algorithm} {}", STANDARD.encode(blob));
    Some(Public { algorithm, bits, fingerprint: fingerprint(blob), line, comment: String::new() })
}

/// The characters kept of a comment.
const COMMENT_CHARS: usize = 120;

fn public_of_line(line: &str) -> Option<Public> {
    let public = public_of_blob(&blob_of_line(line).ok()?)?;
    // the comment is what stands behind the type and the key
    let words = line.split_whitespace().skip_while(|word| *word != public.algorithm).skip(2);
    let comment: String = words.collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(COMMENT_CHARS).collect();
    if comment.is_empty() {
        return Some(public);
    }
    Some(Public { line: format!("{} {comment}", public.line), comment, ..public })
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

/// What is wrong with the type or the size of a key.
fn weakness(algorithm: &str, bits: Option<u32>) -> Option<KeyIssue> {
    match (algorithm, bits) {
        ("ssh-dss" | "dsa", _) => Some(KeyIssue::Broken),
        ("ssh-rsa" | "rsa", Some(bits)) if bits < 2048 => Some(KeyIssue::TooShort { bits }),
        ("ssh-rsa" | "rsa", Some(bits)) if bits < 3072 => Some(KeyIssue::Short { bits }),
        (_, _) => None,
    }
}

/// Whether others than the owner have any right on a file of this mode.
const fn open_to_others(mode: u32) -> bool {
    mode & 0o077 != 0
}

/// The key in this file with what is wrong with it; `None` when the file holds no private key. Where it is used is not looked at.
#[must_use]
pub fn look_at(fs: &dyn AuditFs, path: &Path, limits: &AuditLimits) -> Option<AuditedKey> {
    let meta = fs.meta(path)?;
    if meta.is_dir {
        return None;
    }
    let bytes = fs.read(path, limits.file_bytes)?;
    let scanned = scan(&bytes, &ScanLimits { max_bytes: limits.file_bytes, max_hits: 4 });
    let hit = scanned.hits.first()?;
    let text = Zeroizing::new(String::from_utf8_lossy(&bytes[..bytes.len().min(limits.file_bytes)]).into_owned());
    drop(bytes);
    // the public half in the key file counts; the file beside it adds the comment, when it is of the same key
    let beside = fs.read(&PathBuf::from(format!("{}.pub", path.display())), 16 * 1024).and_then(|line| public_of_line(String::from_utf8_lossy(&line).trim()));
    let inside = match hit.kind {
        Kind::OpenSsh => openssh_public(&text),
        Kind::Pem(_) | Kind::Pkcs8 | Kind::Putty | Kind::Pgp => None,
    };
    let public = match (inside, beside) {
        (Some(inside), Some(beside)) if inside.fingerprint != beside.fingerprint => Some(inside),
        (inside, beside) => beside.or(inside),
    };
    drop(text);
    let label = match &hit.kind {
        Kind::Pem(label) => label.to_ascii_lowercase(),
        Kind::Pkcs8 => "pkcs8".to_string(),
        Kind::Putty => "putty".to_string(),
        Kind::Pgp => "pgp".to_string(),
        Kind::OpenSsh => "openssh".to_string(),
    };
    let algorithm = public.as_ref().map_or(label, |p| p.algorithm.clone());
    let bits = public.as_ref().and_then(|p| p.bits);
    let mut issues: Vec<KeyIssue> = weakness(&algorithm, bits)
        .into_iter()
        .chain(meta.mode.filter(|mode| open_to_others(*mode)).map(|mode| KeyIssue::Readable { mode }))
        // the file of a security key holds no private key, only the name of the one in the device
        .chain((hit.encrypted == Some(false) && !algorithm.starts_with("sk-")).then_some(KeyIssue::NoPassword))
        .collect();
    issues.sort_unstable();
    Some(AuditedKey {
        path: path.to_string_lossy().into_owned(),
        algorithm,
        bits,
        fingerprint: public.as_ref().map(|p| p.fingerprint.clone()),
        public_line: public.as_ref().map(|p| p.line.clone()),
        comment: public.map(|p| p.comment).unwrap_or_default(),
        modified: meta.modified,
        hosts: Vec::new(),
        in_agent: false,
        issues,
    })
}

/// Audits the keys of `input`. Reads only; see the module.
#[must_use]
pub fn audit(fs: &dyn AuditFs, input: &AuditInput, limits: &AuditLimits) -> AuditReport {
    let mut report = AuditReport::default();
    let config = read_config(fs, input, limits);
    report.configs.clone_from(&config.files);
    report.truncated |= config.truncated;

    // the folder itself
    if let Some(mode) = fs.meta(&input.ssh_dir).and_then(|m| m.mode).filter(|mode| open_to_others(*mode)) {
        report.config.push(ConfigIssue::FolderReadable { folder: input.ssh_dir.to_string_lossy().into_owned(), mode });
    }

    // which hosts name which file
    let mut hosts_of: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for block in &config.blocks {
        for file in &block.identity_files {
            let path = expand(file, input);
            let entry = hosts_of.entry(path.clone()).or_default();
            entry.extend(block.patterns.iter().cloned());
            if fs.meta(&path).is_none() && fs.meta(&PathBuf::from(format!("{}.pub", path.display()))).is_none() {
                report.config.push(ConfigIssue::KeyMissing { file: file.clone(), hosts: block.patterns.clone() });
            }
        }
        for (option, value) in &block.options {
            if option == "stricthostkeychecking" && (value == "no" || value == "off") {
                report.config.push(ConfigIssue::HostsNotChecked { hosts: block.patterns.clone() });
            }
            if option == "forwardagent" && value == "yes" && block.patterns.iter().any(|p| p == "*") {
                report.config.push(ConfigIssue::ForwardedToAll);
            }
        }
    }

    // the key files
    let mut entries = fs.list(&input.ssh_dir);
    if entries.len() > limits.files {
        entries.truncate(limits.files);
        report.truncated = true;
    }
    for path in entries {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if not_a_key(&name) {
            continue;
        }
        let Some(mut key) = look_at(fs, &path, limits) else { continue };
        key.hosts = hosts_of.get(&path).cloned().unwrap_or_default();
        if name.starts_with("id_") && name_hint(&name).is_some() && !key.hosts.iter().any(|host| host == "*") {
            // ssh tries the default names for every host, also when the config names one of them for a single host
            key.hosts.push("*".to_string());
        }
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
        let issues = weakness(&only.algorithm, only.bits).into_iter().collect();
        report.keys.push(AuditedKey { algorithm: only.algorithm, bits: only.bits, fingerprint: Some(only.fingerprint), public_line: Some(only.line), comment: only.comment, in_agent: true, issues, ..AuditedKey::default() });
    }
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
