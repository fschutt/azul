//! The cache of compile results (flow 5.5 of ci-mesh-flow.md): entries and blobs by digest,
//! a store on this machine, a store on another machine behind a transport, and the two chained.
//!
//! An entry says what a compiler wrote (names and digests of its files, its messages) for one key.
//! A blob is one file, named by its digest. Nothing in an entry or a blob depends on a user: the
//! paths in it are placeholders, see `rustc_cache.rs`.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use azul_crypto::{
    hash::{HashRole, Hasher},
    vectors::encode_hex,
};
use serde_json::{json, Value};

use crate::{cache_trust::Trust, node::Node, private};

#[path = "cache_door.rs"]
mod door;

pub use door::{Admitted, Answer, Place, Rule};
use door::Question;

/// The format of entries and of the folder layout. Another number is another folder. Format 2 entries name their key,
/// their crate version, their target and their toolchain, and may carry a signature (see `cache_trust.rs`).
pub const FORMAT: u32 = 2;
/// The start of the error a lookup gives for an entry that the caller asked to leave alone (see `ChainStore::find_unless`).
pub const LEFT_OUT: &str = "entry left out";
/// The namespace of the pool every machine may read: the scope of its entries.
pub const POOL_SCOPE: &str = "pool";
/// The ecosystem of the entries that rustc made: the one an entry belongs to when its document names none.
pub const RUST: &str = "rust";
/// Longest name of an ecosystem.
const MOST_ECOSYSTEM_BYTES: usize = 16;
/// Longest crate version, target and toolchain digest an entry holds.
const MOST_FIELD_BYTES: usize = 200;
/// Longest signature of an entry, in hex digits (a suite 3 signature set is 9,530).
pub const MOST_SIGNATURE_HEX: usize = 32 << 10;
/// A file this big is not cached. Cap with a diagnostic, never a crash.
pub const MOST_BLOB_BYTES: u64 = 1 << 30;
/// An entry (a record of names and digests) this big is refused.
pub const MOST_ENTRY_BYTES: usize = 1 << 20;
/// Files of one entry.
pub const MOST_OUTPUTS: usize = 16;
/// The longest reason of another machine that is shown, in letters.
const MOST_REASON: usize = 400;
/// Keys in one `list` answer.
const MOST_LISTED: usize = 200_000;
/// What a store keeps when `df` cannot say how big the disk is.
const FALLBACK_LIMIT_BYTES: u64 = 2 << 30;
/// A blob nobody names yet is kept this long: its entry is written right after it.
const WAITING_FOR_ITS_ENTRY_S: u64 = 600;
/// The share of the disk the cache may use.
pub const DISK_PERCENT: u64 = 10;
/// A store adds what it wrote to the count of the folder when it is this part of the limit (a 200th), and when it is dropped.
const SETTLE_SHARE: u64 = 200;
/// The folders of the entries and of their files.
const ENTRIES: &str = "checked-entries";
const BLOBS: &str = "checked-blobs";
/// The folders of azci 0.2.0 and before. `azci cache sync` wrote the entries of other machines into them without a check, so what lies there is
/// removed, and compiled or fetched again.
const UNCHECKED: [&str; 2] = ["entries", "blobs"];
/// `azci cache sync` stops after this many refused entries.
const MOST_REFUSED: usize = 20;
/// The longest an id is: an algorithm number, a dash and 128 hex digits.
const MOST_ID_BYTES: usize = 140;

/// The id of data for a role: `<algorithm number>-<hex>`. The algorithm is part of the id, so a
/// stronger hash can replace this one without a clash.
pub fn id_of(role: HashRole, parts: &[&[u8]]) -> String {
    let mut hasher = Hasher::for_role(role);
    for part in parts {
        hasher.update(part);
    }
    let digest = hasher.finalize();
    format!("{}-{}", digest.alg, encode_hex(&digest.bytes))
}

/// The id of a file, read in pieces.
pub fn file_id(role: HashRole, path: &Path) -> io::Result<String> {
    id_of_reader(role, fs::File::open(path)?)
}

/// The id of what a reader gives, as [`file_id`] has it.
pub fn id_of_reader(role: HashRole, mut file: impl Read) -> io::Result<String> {
    let mut hasher = Hasher::for_role(role);
    let mut chunk = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        hasher.update(&chunk[..n]);
    }
    let digest = hasher.finalize();
    Ok(format!("{}-{}", digest.alg, encode_hex(&digest.bytes)))
}

/// The id of a blob.
pub fn blob_id(data: &[u8]) -> String {
    id_of(HashRole::Content, &[data])
}

/// Whether `text` is an id: digits, a dash, lowercase hex. Nothing that could leave a folder.
pub fn valid_id(text: &str) -> bool {
    let Some((alg, hex)) = text.split_once('-') else { return false };
    !alg.is_empty()
        && alg.len() <= 5
        && alg.bytes().all(|b| b.is_ascii_digit())
        && hex.len() >= 8
        && text.len() <= MOST_ID_BYTES
        && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `data` has the id: the blob a peer sends is checked before it is believed.
pub fn blob_matches(id: &str, data: &[u8]) -> bool {
    valid_id(id) && blob_id(data) == id
}

fn shard(id: &str) -> &str {
    let hex = id.split_once('-').map_or(id, |(_, h)| h);
    &hex[..hex.len().min(2)]
}

/// A file name of an output: no folder, no leading dot, no odd character.
fn valid_output_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

/// Who made an entry. Nothing here is a user's name, home folder or host name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Producer {
    pub azci: String,
    /// The first line of `rustc -V`.
    pub rustc: String,
    pub os: String,
    pub arch: String,
    /// Not filled by this program: a node name can be a host name, and an entry may leave the machine.
    pub node: String,
    pub at_s: u64,
}

/// One file of an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub name: String,
    pub blob: String,
    pub size: u64,
}

/// Who signed an entry: the suite of azlin-crypto, the id of the key (the id of its bundle of public keys) and the
/// signature set in hex.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    pub suite: u16,
    pub key_id: String,
    pub sig: String,
}

/// What was measured and read where the entry was made. No host name, user name or path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    /// The flags of the compile that change its result and its time, as the arguments give them:
    /// `opt-level=3,debug-assertions=off,lto=off,panic=unwind`.
    pub profile: String,
    /// `-C target-cpu` when the arguments name one.
    pub target_cpu: String,
    pub edition: String,
    /// The files the compiler read, and their bytes.
    pub in_files: u32,
    pub in_bytes: u64,
    /// Logical cores of the machine, and its memory in a bucket (`8-16 GiB`), not the exact size.
    pub cores: u32,
    pub memory: String,
    /// The CPU class of the machine: the baseline it runs (`x86-64-v3`, `armv8-neon`).
    pub cpu: String,
    /// The source is a crate of crates.io (with a checksum in Cargo.lock). Only such an entry may leave the machine.
    pub registry: bool,
}

impl Meta {
    pub fn to_value(&self) -> Value {
        json!({
            "profile": self.profile, "target_cpu": self.target_cpu, "edition": self.edition,
            "in_files": self.in_files, "in_bytes": self.in_bytes, "cores": self.cores,
            "memory": self.memory, "cpu": self.cpu, "registry": self.registry,
        })
    }

    pub fn from_value(value: &Value) -> Result<Meta, String> {
        let text = |name: &str| -> Result<String, String> {
            let t = value[name].as_str().unwrap_or_default();
            if t.len() > MOST_FIELD_BYTES {
                return Err(format!("the {name} of an entry is {} bytes (at most {MOST_FIELD_BYTES})", t.len()));
            }
            Ok(t.to_string())
        };
        let number = |name: &str| value[name].as_u64().unwrap_or(0);
        Ok(Meta {
            profile: text("profile")?,
            target_cpu: text("target_cpu")?,
            edition: text("edition")?,
            in_files: u32::try_from(number("in_files")).unwrap_or(u32::MAX),
            in_bytes: number("in_bytes"),
            cores: u32::try_from(number("cores")).unwrap_or(u32::MAX),
            memory: text("memory")?,
            cpu: text("cpu")?,
            registry: value["registry"].as_bool().unwrap_or(false),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The key it is kept under; part of what a signature covers, so an entry cannot be moved to another key.
    pub key: String,
    pub crate_name: String,
    pub version: String,
    /// The target triple the crate was built for.
    pub target: String,
    /// The digest of the compiler and its libraries; empty where the build did not make one.
    pub toolchain: String,
    pub meta: Meta,
    pub signer: Option<Signer>,
    /// Who may read it: the scope of the run that made it (`team`, or one that is the run's own).
    pub scope: String,
    pub producer: Producer,
    pub outputs: Vec<Output>,
    /// What the compiler said, with the placeholders of `rustc_cache.rs` for paths.
    pub stderr: String,
    /// What the compile took where the entry was made.
    pub compile_ms: u64,
    /// How many hits were run again and gave the same files.
    pub verified: u32,
    /// A run again gave other files: the key is not deterministic and is never used again.
    pub bad: bool,
    /// The tool that made the files: `rust` (the entries of before this word), `go`, and so on. The column `crate` holds the name of the unit.
    pub ecosystem: String,
    /// What the tool did to make them, `compile` where the document names none.
    pub action: String,
    /// The lane that made the files: `wasm` (the compiler ran in the WASM lane), `native` (a program ran natively, so proc macros and
    /// build scripts could have touched the output), `pin` (downloaded and checked against the hash of a lock, no program built the bytes),
    /// or empty where the document names none (an entry of before this word).
    pub lane: String,
}

/// The lanes an entry may name.
pub const LANES: [&str; 3] = ["wasm", "native", "pin"];
/// The lanes a node may name for the entries it compiles (`pin` is the lane of seeded entries only).
pub const NODE_LANES: [&str; 2] = ["wasm", "native"];
/// The longest name of a lane in a document; a longer one is refused before it is compared.
pub const MOST_LANE_BYTES: usize = 16;

impl Entry {
    pub fn to_json(&self) -> String {
        let outputs: Vec<Value> = self
            .outputs
            .iter()
            .map(|o| json!({ "name": o.name, "blob": o.blob, "size": o.size }))
            .collect();
        let signer = self
            .signer
            .as_ref()
            .map_or(Value::Null, |s| json!({ "suite": s.suite, "key_id": s.key_id, "sig": s.sig }));
        let mut value = json!({
            "format": FORMAT,
            "key": self.key,
            "crate": self.crate_name,
            "version": self.version,
            "target": self.target,
            "toolchain": self.toolchain,
            "meta": self.meta.to_value(),
            "signer": signer,
            "scope": self.scope,
            "producer": {
                "azci": self.producer.azci,
                "rustc": self.producer.rustc,
                "os": self.producer.os,
                "arch": self.producer.arch,
                "node": self.producer.node,
                "at_s": self.producer.at_s,
            },
            "outputs": outputs,
            "stderr": self.stderr,
            "compile_ms": self.compile_ms,
            "verified": self.verified,
            "bad": self.bad,
        });
        // the document of an entry of rustc stays as it was: the two words are written for the other ecosystems only
        if self.ecosystem != RUST {
            value["ecosystem"] = json!(self.ecosystem);
        }
        if !self.action.is_empty() {
            value["action"] = json!(self.action);
        }
        if !self.lane.is_empty() {
            value["lane"] = json!(self.lane);
        }
        value.to_string()
    }

    /// An entry from a peer is data: every field is checked.
    pub fn parse(text: &str) -> Result<Entry, String> {
        if text.len() > MOST_ENTRY_BYTES {
            return Err(format!("an entry of {} bytes is refused (at most {MOST_ENTRY_BYTES})", text.len()));
        }
        let value: Value = serde_json::from_str(text).map_err(|e| format!("an entry that is not JSON: {e}"))?;
        if value["format"].as_u64() != Some(u64::from(FORMAT)) {
            return Err("an entry of another format".to_string());
        }
        let text_of = |v: &Value| v.as_str().map(str::to_string);
        let producer = &value["producer"];
        let mut outputs = Vec::new();
        for o in value["outputs"].as_array().ok_or("an entry without outputs")? {
            let name = text_of(&o["name"]).ok_or("an output without a name")?;
            let blob = text_of(&o["blob"]).ok_or("an output without a blob")?;
            let size = o["size"].as_u64().ok_or("an output without a size")?;
            if !valid_output_name(&name) || !valid_id(&blob) || size > MOST_BLOB_BYTES {
                return Err(format!("the output {name:?} is not valid"));
            }
            outputs.push(Output { name, blob, size });
        }
        if outputs.is_empty() || outputs.len() > MOST_OUTPUTS {
            return Err(format!("an entry with {} outputs is refused", outputs.len()));
        }
        let short = |name: &str| -> Result<String, String> {
            let text = text_of(&value[name]).unwrap_or_default();
            if text.len() > MOST_FIELD_BYTES {
                return Err(format!("the {name} of an entry is {} bytes (at most {MOST_FIELD_BYTES})", text.len()));
            }
            Ok(text)
        };
        let key = text_of(&value["key"]).ok_or("an entry without a key")?;
        if !valid_id(&key) {
            return Err("an entry whose key is not a key".to_string());
        }
        let ecosystem = match text_of(&value["ecosystem"]) {
            None => RUST.to_string(),
            Some(name) if valid_ecosystem(&name) => name,
            Some(name) => return Err(format!("the ecosystem {name:?} of an entry is no name")),
        };
        let lane = match text_of(&value["lane"]) {
            None => String::new(),
            Some(name) if name.len() > MOST_LANE_BYTES => {
                return Err(format!("the lane of an entry is {} bytes (at most {MOST_LANE_BYTES}); it names wasm, native or pin", name.len()));
            }
            Some(name) if LANES.contains(&name.as_str()) => name,
            Some(name) => return Err(format!("the lane {name:?} of an entry is wasm, native or pin")),
        };
        let signer = match &value["signer"] {
            Value::Null => None,
            s => {
                let key_id = text_of(&s["key_id"]).ok_or("a signer without a key id")?;
                let sig = text_of(&s["sig"]).ok_or("a signer without a signature")?;
                let suite = s["suite"].as_u64().and_then(|n| u16::try_from(n).ok()).ok_or("a signer without a suite")?;
                let hex = |t: &str| t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
                if key_id.len() != 32 || !hex(&key_id) || sig.len() > MOST_SIGNATURE_HEX || sig.len() % 2 != 0 || !hex(&sig) {
                    return Err("a signer that is not a key id and a signature in hex".to_string());
                }
                Some(Signer { suite, key_id, sig })
            }
        };
        Ok(Entry {
            key,
            version: short("version")?,
            target: short("target")?,
            toolchain: short("toolchain")?,
            meta: Meta::from_value(&value["meta"])?,
            signer,
            crate_name: text_of(&value["crate"]).ok_or("an entry without a crate")?,
            scope: text_of(&value["scope"]).ok_or("an entry without a scope")?,
            producer: Producer {
                azci: text_of(&producer["azci"]).unwrap_or_default(),
                rustc: text_of(&producer["rustc"]).unwrap_or_default(),
                os: text_of(&producer["os"]).unwrap_or_default(),
                arch: text_of(&producer["arch"]).unwrap_or_default(),
                node: text_of(&producer["node"]).unwrap_or_default(),
                at_s: producer["at_s"].as_u64().unwrap_or(0),
            },
            outputs,
            stderr: text_of(&value["stderr"]).ok_or("an entry without messages")?,
            compile_ms: value["compile_ms"].as_u64().unwrap_or(0),
            verified: value["verified"].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            bad: value["bad"].as_bool().unwrap_or(false),
            ecosystem,
            action: short("action")?,
            lane,
        })
    }
}

/// Whether a text names an ecosystem: a lower case letter and at most 15 lower case letters and digits.
pub fn valid_ecosystem(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase()) && text.len() <= MOST_ECOSYSTEM_BYTES && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// What a store said to an entry that was offered to it.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offered {
    Taken,
    /// The other machine checked it and did not take it, for the reason in the line.
    Refused(String),
    /// The store takes entries another way: the shared cache on the internet gets them from `azci cache store`.
    ReadOnly,
}

/// What a second compile of a crate gave, compared with the entry that is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The same files: the entry counts one run more.
    Same,
    /// Other files: the entry is out of use from here on.
    Differs,
}

/// A place that answers for entries and blobs.
pub trait CacheStore {
    fn label(&self) -> String;
    /// Where the store is. It decides by which rule its entries are checked ([`Trust::rule_for`]).
    fn place(&self) -> Place;
    fn entry(&self, key: &str) -> Result<Option<Entry>, String>;
    /// Every entry kept for the key: one per signer in the pool, a single one elsewhere.
    fn entries(&self, key: &str) -> Result<Vec<Entry>, String> {
        Ok(self.entry(key)?.into_iter().collect())
    }
    fn blob(&self, id: &str) -> Result<Option<Vec<u8>>, String>;
    /// Offers an entry of this machine to the store, the files first. The other side checks it by its own rules.
    fn offer(&self, _entry: &Admitted<'_>) -> Result<Offered, String> {
        Ok(Offered::ReadOnly)
    }
    /// Says that the entry of `key` is out of use ([`Mark::Differs`]).
    fn mark_bad(&self, _key: &str) -> Result<(), String> {
        Ok(())
    }
    /// Asks the host for the entries of several keys at the same time, so that the lookups that follow one after the other find their answers
    /// ready. A store on this machine and a node over ssh keep this default (they start zero requests); the shared cache on the internet starts one
    /// request for each key, which turns three round trips in a row into one.
    fn look_ahead(&self, _keys: &[&str]) {}
    /// What this store left out of its answers on purpose since the last call, one line each (an entry that is slower to fetch than
    /// to compile). The caller of the lookup logs them; none for a store that answers all it has.
    fn take_notes(&self) -> Vec<String> {
        Vec::new()
    }
    /// The time this store spent in the parts of its answers since the last call, as (name, milliseconds); empty for a store that keeps none.
    fn take_times(&self) -> Vec<(&'static str, f64)> {
        Vec::new()
    }
}

/// The time spent in the parts of a lookup, kept by name for the line of the hit (microseconds, so that short parts add up).
#[derive(Default)]
pub struct Laps(Mutex<BTreeMap<&'static str, u128>>);

impl Laps {
    /// Adds the time since `since` to the lap `name`.
    pub fn add(&self, name: &'static str, since: Instant) {
        self.add_us(name, since.elapsed().as_micros());
    }

    pub fn add_us(&self, name: &'static str, us: u128) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()).entry(name).or_insert(0) += us;
    }

    /// The laps since the last call, in milliseconds.
    pub fn take(&self) -> Vec<(&'static str, f64)> {
        let taken = std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()));
        taken.into_iter().map(|(name, us)| (name, us as f64 / 1000.0)).collect()
    }
}

/// The names the laps of one look at a store go under.
struct Timing<'a> {
    laps: &'a Laps,
    entries: &'static str,
    judge: &'static str,
    blobs: &'static str,
    digest: &'static str,
}

/// The store on this machine: `<dir>/v<FORMAT>/checked-entries/<shard>/<key>.json` and
/// `<dir>/v<FORMAT>/checked-blobs/<shard>/<id>`.
/// Only files made here are ever deleted, oldest entries first, when the folder is over its limit.
pub struct LocalStore {
    root: PathBuf,
    limit_bytes: u64,
    /// The bytes written by this store that the count of the folder (the file `written`) lacks.
    pending: AtomicU64,
}

fn io_error(path: &Path, e: &io::Error) -> String {
    format!("{}: {e}", path.display())
}

/// Writes a file whole, in a folder that is made when it is missing.
fn write_whole(path: &Path, data: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or_else(|| format!("{}: no folder", path.display()))?;
    private::make_folder(parent).map_err(|e| io_error(parent, &e))?;
    crate::fsio::write_whole(path, data)
}

/// How big the cache may be: `AZCI_CACHE_MAX_MB`, else `[disk] max_mb` of ci.toml, else a tenth of the disk `dir` is on.
pub fn default_limit(dir: &Path) -> u64 {
    if let Some(mb) = std::env::var("AZCI_CACHE_MAX_MB").ok().and_then(|v| v.parse::<u64>().ok()) {
        return mb.saturating_mul(1 << 20);
    }
    // `[disk] max_mb` of ci.toml, brought into its range (src/mesh/settings.rs)
    if let Some(mb) = crate::mesh::settings::disk_max_mb_setting() {
        return mb.saturating_mul(1 << 20);
    }
    let mut at = dir;
    while !at.exists() {
        match at.parent() {
            Some(parent) => at = parent,
            None => break,
        }
    }
    let kilobytes = crate::system::disk_kb(at).map(|(total, _)| total);
    kilobytes.map_or(FALLBACK_LIMIT_BYTES, |kb| kb.saturating_mul(1024) / 100 * DISK_PERCENT)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub entries: usize,
    pub blobs: usize,
    pub bytes: u64,
    pub bad: usize,
    pub oldest_s: u64,
    pub newest_s: u64,
}

impl LocalStore {
    pub fn open(dir: &Path, limit_bytes: u64) -> Result<LocalStore, String> {
        let root = dir.join(format!("v{FORMAT}"));
        for old in UNCHECKED.map(|name| root.join(name)) {
            if old.is_dir() {
                // drop: azci reads these folders no more, and what stays goes with the next start
                let _ = fs::remove_dir_all(&old);
            }
        }
        for sub in [ENTRIES, BLOBS] {
            private::make_folder(&root.join(sub)).map_err(|e| io_error(&root.join(sub), &e))?;
        }
        Ok(LocalStore { root, limit_bytes, pending: AtomicU64::new(0) })
    }

    pub fn limit_bytes(&self) -> u64 {
        self.limit_bytes
    }

    fn entry_path(&self, key: &str) -> PathBuf {
        self.root.join(ENTRIES).join(shard(key)).join(format!("{key}.json"))
    }

    fn blob_path(&self, id: &str) -> PathBuf {
        self.root.join(BLOBS).join(shard(id)).join(id)
    }

    /// The bytes of a file as they lie in the folder, with no check and no removal: a caller that judges the file itself (`cache store
    /// --signer pool` refuses a file that does not match its hash) reads it this way.
    pub fn raw_blob(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        if !valid_id(id) {
            return Err(format!("{id:?} is not a blob id"));
        }
        let path = self.blob_path(id);
        match fs::read(&path) {
            Ok(data) => Ok(Some(data)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_error(&path, &e)),
        }
    }

    fn written_path(&self) -> PathBuf {
        self.root.join("written")
    }

    /// Entries are used again in the order of their last use: a read touches the file.
    fn touch(path: &Path) {
        if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
            let _ = file.set_modified(SystemTime::now());
        }
    }

    fn files_of(folder: &Path) -> Vec<(PathBuf, u64, u64)> {
        let mut found = Vec::new();
        let Ok(shards) = fs::read_dir(folder) else { return found };
        for shard in shards.flatten() {
            let Ok(files) = fs::read_dir(shard.path()) else { continue };
            for file in files.flatten() {
                let Ok(meta) = file.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                found.push((file.path(), meta.len(), modified));
            }
        }
        found
    }

    /// Every entry kept here, read without touching it (a look at the cache is no use of it).
    pub fn read_entries(&self) -> Vec<Entry> {
        Self::files_of(&self.root.join(ENTRIES))
            .into_iter()
            .take(MOST_LISTED)
            .filter_map(|(path, _, _)| fs::read_to_string(path).ok())
            .filter_map(|text| Entry::parse(&text).ok())
            .collect()
    }

    pub fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = Self::files_of(&self.root.join(ENTRIES))
            .into_iter()
            .filter_map(|(path, _, _)| path.file_stem().and_then(|s| s.to_str()).map(str::to_string))
            .filter(|k| valid_id(k))
            .collect();
        keys.sort();
        keys.truncate(MOST_LISTED);
        keys
    }

    pub fn usage(&self) -> Usage {
        let entries = Self::files_of(&self.root.join(ENTRIES));
        let blobs = Self::files_of(&self.root.join(BLOBS));
        let mut usage = Usage {
            entries: entries.len(),
            blobs: blobs.len(),
            bytes: entries.iter().chain(&blobs).map(|f| f.1).sum(),
            oldest_s: entries.iter().map(|f| f.2).min().unwrap_or(0),
            newest_s: entries.iter().map(|f| f.2).max().unwrap_or(0),
            ..Usage::default()
        };
        usage.bad = entries
            .iter()
            .filter(|(path, _, _)| {
                fs::read_to_string(path).ok().and_then(|t| Entry::parse(&t).ok()).is_some_and(|e| e.bad)
            })
            .count();
        usage
    }

    /// Deletes the oldest entries (and the blobs only they used) until the folder is at 90 percent
    /// of its limit. Returns how many entries went.
    pub fn enforce(&self) -> usize {
        let entries = Self::files_of(&self.root.join(ENTRIES));
        let blobs = Self::files_of(&self.root.join(BLOBS));
        let total: u64 = entries.iter().chain(&blobs).map(|f| f.1).sum();
        if total <= self.limit_bytes {
            return 0;
        }
        let target = self.limit_bytes / 10 * 9;
        let mut sizes: BTreeMap<String, (PathBuf, u64, u64)> = BTreeMap::new();
        for (path, size, modified) in &blobs {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                sizes.insert(name.to_string(), (path.clone(), *size, *modified));
            }
        }
        let mut users: BTreeMap<String, usize> = BTreeMap::new();
        let mut listed: Vec<(u64, PathBuf, u64, Vec<String>)> = Vec::new();
        for (path, size, modified) in entries {
            let blobs_of = fs::read_to_string(&path)
                .ok()
                .and_then(|t| Entry::parse(&t).ok())
                .map(|e| e.outputs.into_iter().map(|o| o.blob).collect::<Vec<_>>())
                .unwrap_or_default();
            for blob in &blobs_of {
                *users.entry(blob.clone()).or_insert(0) += 1;
            }
            listed.push((modified, path, size, blobs_of));
        }
        listed.sort();
        let mut used = total;
        let mut gone = 0;
        for (_, path, size, blobs_of) in listed {
            if used <= target {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                used = used.saturating_sub(size);
                gone += 1;
            }
            for blob in blobs_of {
                let count = users.entry(blob.clone()).or_insert(1);
                *count = count.saturating_sub(1);
                if *count == 0 {
                    if let Some((blob_path, blob_size, _)) = sizes.remove(&blob) {
                        if fs::remove_file(&blob_path).is_ok() {
                            used = used.saturating_sub(blob_size);
                        }
                    }
                }
            }
        }
        // blobs no entry names (a store that was cut short). A blob written a moment ago is waiting
        // for its entry (another process is between the two writes), so it stays.
        let now = crate::clock::now_s();
        for (name, (path, size, modified)) in sizes {
            let waiting = now.saturating_sub(modified) < WAITING_FOR_ITS_ENTRY_S;
            if users.get(&name).copied().unwrap_or(0) == 0 && !waiting && fs::remove_file(&path).is_ok() {
                used = used.saturating_sub(size);
            }
        }
        gone
    }

    /// A rough count of what was written since the last full look; the folder is looked at again when it could be over its limit.
    /// The bytes are added up here and reach the file of the count in one write when they are a 200th of the limit, and when the
    /// store is dropped: a file that is written after each put costs a flush of the disk each time.
    fn note_written(&self, bytes: u64) {
        let pending = self.pending.fetch_add(bytes, Ordering::Relaxed).saturating_add(bytes);
        if pending >= self.limit_bytes / SETTLE_SHARE {
            self.settle_written();
        }
    }

    /// Adds the bytes that this store has written to the count of the folder, and looks at the folder again when the count is over a
    /// 20th of the limit. A process that is killed ahead of this call leaves a count that is too low, and the next look at the folder
    /// corrects it.
    fn settle_written(&self) {
        let bytes = self.pending.swap(0, Ordering::Relaxed);
        if bytes == 0 {
            return;
        }
        let path = self.written_path();
        let before = fs::read_to_string(&path).ok().and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0);
        let now = before.saturating_add(bytes);
        if now > self.limit_bytes / 20 {
            self.enforce();
            let _ = fs::write(&path, "0");
        } else {
            let _ = fs::write(&path, now.to_string());
        }
    }

    /// Keeps an entry: its files first, then its document, under the key that it names itself.
    fn keep(&self, admitted: &Admitted<'_>) -> Result<(), String> {
        for (output, data) in admitted.entry().outputs.iter().zip(admitted.blobs()) {
            self.write_blob(&output.blob, data)?;
        }
        self.write_entry(&admitted.entry().key, admitted.entry())
    }

    /// Keeps what this machine made itself, for example a test binary after a green run of its tests.
    pub fn keep_made(&self, entry: Entry, blobs: &[Vec<u8>]) -> Result<(), String> {
        self.keep(&door::made_here(entry, blobs)?)
    }

    /// Takes a file that another machine sends ahead of its entry. The file has to be the one that `id` names.
    fn take_blob(&self, id: &str, data: &[u8]) -> Result<(), String> {
        if !blob_matches(id, data) {
            return Err(format!("the data is not the blob {id}"));
        }
        self.write_blob(id, data)
    }

    fn write_blob(&self, id: &str, data: &[u8]) -> Result<(), String> {
        if data.len() as u64 > MOST_BLOB_BYTES {
            return Err(format!("a file of {} bytes is not cached (at most {MOST_BLOB_BYTES})", data.len()));
        }
        let path = self.blob_path(id);
        // the file that is there is read: a damaged one goes, and this one takes its place
        if path.exists() && self.blob(id)?.is_some() {
            return Ok(());
        }
        write_whole(&path, data)?;
        self.note_written(data.len() as u64);
        Ok(())
    }

    fn write_entry(&self, key: &str, entry: &Entry) -> Result<(), String> {
        if !valid_id(key) {
            return Err(format!("{key:?} is not a key"));
        }
        let text = entry.to_json();
        write_whole(&self.entry_path(key), text.as_bytes())?;
        self.note_written(text.len() as u64);
        Ok(())
    }

    /// The entry of `key` in `scope` with its files, from this machine alone.
    pub fn find(&self, key: &str, scope: &str) -> Result<Option<Found>, String> {
        self.look(key, scope, None)
    }

    fn look(&self, key: &str, scope: &str, timing: Option<&Timing<'_>>) -> Result<Option<Found>, String> {
        match door::ask(self, &Trust::default(), &Question { key, scope, leave: None, timing })? {
            Answer::Admitted(admitted) => Ok(Some(admitted.into_found())),
            Answer::Missing => Ok(None),
            Answer::Refused(why) | Answer::LeftOut(why) => Err(why),
        }
    }

    /// Notes what a second compile gave beside the entry that is kept here. A key without an entry needs no note.
    pub fn mark(&self, key: &str, mark: Mark) -> Result<(), String> {
        let Some(mut entry) = self.entry(key)? else { return Ok(()) };
        match mark {
            Mark::Same => entry.verified = entry.verified.saturating_add(1),
            Mark::Differs => entry.bad = true,
        }
        self.write_entry(key, &entry)
    }

    /// Whether an entry of this key is kept here.
    pub fn holds(&self, key: &str) -> bool {
        valid_id(key) && self.entry_path(key).is_file()
    }

    /// Removes the entries `gone` names, and the files that no entry that stays uses. Returns how many entries went.
    pub fn remove_where(&self, gone: &dyn Fn(&Entry) -> bool) -> usize {
        let mut users: BTreeMap<String, usize> = BTreeMap::new();
        let mut doomed: Vec<(PathBuf, Vec<String>)> = Vec::new();
        for (path, _, _) in Self::files_of(&self.root.join(ENTRIES)).into_iter().take(MOST_LISTED) {
            let Some(entry) = fs::read_to_string(&path).ok().and_then(|t| Entry::parse(&t).ok()) else { continue };
            let names: Vec<String> = entry.outputs.iter().map(|o| o.blob.clone()).collect();
            if gone(&entry) {
                doomed.push((path, names));
            } else {
                for name in names {
                    *users.entry(name).or_insert(0) += 1;
                }
            }
        }
        let mut removed = 0;
        for (path, names) in doomed {
            if fs::remove_file(&path).is_ok() {
                removed += 1;
            }
            for name in names.into_iter().filter(|n| valid_id(n) && users.get(n).copied().unwrap_or(0) == 0) {
                let _ = fs::remove_file(self.blob_path(&name));
            }
        }
        removed
    }

    /// Removes everything in the store; the folder stays.
    pub fn purge(&self) -> usize {
        let mut count = 0;
        for sub in [ENTRIES, BLOBS] {
            for (path, _, _) in Self::files_of(&self.root.join(sub)) {
                if fs::remove_file(&path).is_ok() {
                    count += 1;
                }
            }
        }
        let _ = fs::write(self.written_path(), "0");
        count
    }
}

/// Tests write into the folder past the door: this is how a machine that was taken over fills its own.
#[cfg(test)]
impl LocalStore {
    pub fn put_blob(&self, id: &str, data: &[u8]) -> Result<(), String> {
        self.take_blob(id, data)
    }

    pub fn put_entry(&self, key: &str, entry: &Entry) -> Result<(), String> {
        self.write_entry(key, entry)
    }
}

impl Drop for LocalStore {
    fn drop(&mut self) {
        self.settle_written();
    }
}

impl CacheStore for LocalStore {
    fn label(&self) -> String {
        "local".to_string()
    }

    fn place(&self) -> Place {
        Place::Here
    }

    fn entry(&self, key: &str) -> Result<Option<Entry>, String> {
        if !valid_id(key) {
            return Err(format!("{key:?} is not a key"));
        }
        let path = self.entry_path(key);
        match fs::read_to_string(&path) {
            Ok(text) => {
                Self::touch(&path);
                Entry::parse(&text).map(Some)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_error(&path, &e)),
        }
    }

    fn blob(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        if !valid_id(id) {
            return Err(format!("{id:?} is not a blob id"));
        }
        let path = self.blob_path(id);
        match fs::read(&path) {
            Ok(data) => {
                if !blob_matches(id, &data) {
                    // a damaged file is no answer
                    let _ = fs::remove_file(&path);
                    return Ok(None);
                }
                Self::touch(&path);
                Ok(Some(data))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_error(&path, &e)),
        }
    }
}

/// What a request of the other end needs, and what it answers. The same function serves `__cache`
/// on a node and the made-up peer of the tests. The first byte of an answer is `Y` (found, then
/// the data), `N`, or `R` (refused, then the reason). `trust` holds the rules of this machine for entries of others.
pub fn serve(store: &LocalStore, trust: &Trust, op: &str, args: &[String], input: &[u8]) -> Result<Vec<u8>, String> {
    let one = || args.first().map(String::as_str).ok_or_else(|| format!("{op}: which key?"));
    let found = |data: Option<Vec<u8>>| match data {
        Some(mut data) => {
            data.insert(0, b'Y');
            data
        }
        None => vec![b'N'],
    };
    match op {
        "get-entry" => Ok(found(store.entry(one()?)?.map(|e| e.to_json().into_bytes()))),
        "get-blob" => Ok(found(store.blob(one()?)?)),
        "put-blob" => {
            store.take_blob(one()?, input)?;
            Ok(vec![b'Y'])
        }
        "put-entry" => {
            let text = std::str::from_utf8(input).map_err(|_| "an entry that is not text".to_string())?;
            let entry = Entry::parse(text)?;
            let (key, scope) = (one()?, entry.scope.clone());
            // the same check as for an entry that this machine asks for
            match door::ask(&door::Sent { entry, files: store }, trust, &Question { key, scope: &scope, leave: None, timing: None })? {
                Answer::Admitted(admitted) => {
                    store.keep(&admitted)?;
                    Ok(vec![b'Y'])
                }
                Answer::Missing => Err(format!("{key}: a file of the entry is not here, send the blobs first")),
                Answer::Refused(why) | Answer::LeftOut(why) => Ok([&b"R"[..], why.as_bytes()].concat()),
            }
        }
        // the entry goes out of use here: the worst that a wrong note does is one compile more
        "mark-bad" => {
            store.mark(one()?, Mark::Differs)?;
            Ok(vec![b'Y'])
        }
        "list" => Ok(found(Some(store.keys().join("\n").into_bytes()))),
        other => Err(format!("{other:?} is not a request of the cache")),
    }
}

/// How requests get to another machine.
pub trait Transport {
    fn name(&self) -> String;
    fn call(&self, op: &str, args: &[String], input: &[u8]) -> Result<Vec<u8>, String>;
}

/// A store on the other side of a transport.
pub struct RemoteStore {
    transport: Box<dyn Transport>,
}

impl RemoteStore {
    pub fn new(transport: Box<dyn Transport>) -> RemoteStore {
        RemoteStore { transport }
    }

    /// The keys the peer holds.
    pub fn keys(&self) -> Result<Vec<String>, String> {
        let answer = self.transport.call("list", &[], &[])?;
        match answer.split_first() {
            Some((b'Y', rest)) => Ok(String::from_utf8_lossy(rest)
                .lines()
                .filter(|l| valid_id(l))
                .map(str::to_string)
                .take(MOST_LISTED)
                .collect()),
            _ => Err("the peer did not list its keys".to_string()),
        }
    }

    fn get(&self, op: &str, id: &str) -> Result<Option<Vec<u8>>, String> {
        let answer = self.transport.call(op, &[id.to_string()], &[])?;
        match answer.split_first() {
            Some((b'Y', rest)) => Ok(Some(rest.to_vec())),
            Some((b'N', [])) => Ok(None),
            _ => Err(format!("{}: an answer that is none of yes or no", self.transport.name())),
        }
    }

    fn put(&self, op: &str, id: &str, data: &[u8]) -> Result<Offered, String> {
        let answer = self.transport.call(op, &[id.to_string()], data)?;
        match answer.split_first() {
            Some((b'Y', [])) => Ok(Offered::Taken),
            Some((b'R', why)) => Ok(Offered::Refused(String::from_utf8_lossy(why).chars().filter(|c| !c.is_control()).take(MOST_REASON).collect())),
            _ => Err(format!("{}: the peer did not take it", self.transport.name())),
        }
    }
}

impl CacheStore for RemoteStore {
    fn label(&self) -> String {
        self.transport.name()
    }

    fn place(&self) -> Place {
        Place::Machine
    }

    fn entry(&self, key: &str) -> Result<Option<Entry>, String> {
        match self.get("get-entry", key)? {
            Some(data) => {
                let text = String::from_utf8(data).map_err(|_| "an entry that is not text".to_string())?;
                Entry::parse(&text).map(Some)
            }
            None => Ok(None),
        }
    }

    fn blob(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        match self.get("get-blob", id)? {
            // what a peer sends is checked, not believed
            Some(data) if !blob_matches(id, &data) => {
                Err(format!("{}: the blob {id} is not what its id says", self.transport.name()))
            }
            other => Ok(other),
        }
    }

    fn offer(&self, admitted: &Admitted<'_>) -> Result<Offered, String> {
        let entry = admitted.entry();
        for (output, data) in entry.outputs.iter().zip(admitted.blobs()) {
            match self.put("put-blob", &output.blob, data)? {
                Offered::Taken => {}
                other @ (Offered::Refused(_) | Offered::ReadOnly) => return Ok(other),
            }
        }
        self.put("put-entry", &entry.key, entry.to_json().as_bytes())
    }

    fn mark_bad(&self, key: &str) -> Result<(), String> {
        match self.put("mark-bad", key, &[])? {
            Offered::Taken | Offered::ReadOnly => Ok(()),
            Offered::Refused(why) => Err(why),
        }
    }
}

/// The other machine over ssh. One connection is kept open for a while (ControlMaster), so a request
/// costs milliseconds and not a handshake.
pub struct SshTransport {
    pub node: Node,
    pub control: PathBuf,
}

/// The longest a peer may take for a request.
const MOST_ANSWER_BYTES: usize = (MOST_BLOB_BYTES as usize) + 16;

/// The longest path of a Unix socket that every system takes (macOS: 104 bytes with the end 0).
pub(crate) const LONGEST_SOCKET_PATH: usize = 103;
/// Letters ssh adds to the path of its control socket while it binds it: a dot and 16.
pub(crate) const SSH_SOCKET_SUFFIX: usize = 17;

impl SshTransport {
    /// The control socket of the node: a short name in the folder (`ssh` binds a socket to the path, and `%C` is 40 letters
    /// long, which a cache folder of a CI runner does not leave room for). `None` when even the short name does not fit: the
    /// requests then each make their own connection, slower and the same.
    fn control_path(&self) -> Option<PathBuf> {
        self.node.control_path(&self.control)
    }
}

impl Transport for SshTransport {
    fn name(&self) -> String {
        format!("node {}", self.node.name)
    }

    fn call(&self, op: &str, args: &[String], input: &[u8]) -> Result<Vec<u8>, String> {
        let mut words = vec!["__cache".to_string(), op.to_string()];
        words.extend(args.iter().cloned());
        let options: Vec<String> = match self.control_path() {
            Some(path) => vec!["ControlMaster=auto".to_string(), format!("ControlPath={}", path.display()), "ControlPersist=120".to_string()],
            None => Vec::new(),
        };
        let mut child = self
            .node
            .azci_with(&options, &words)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("ssh: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("ssh has no input")?;
        // in its own thread: the peer may answer before it has read everything
        let data = input.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&data));
        let answer = answer_of(child, &self.node.name, MOST_ANSWER_BYTES);
        let _ = writer.join();
        answer
    }
}

/// The answer of `child` (an ssh to the node `node`): at most `most` bytes are read into memory, and a child that sends more is
/// ended, so that the memory of this machine stays out of reach of an answer from a node.
fn answer_of(mut child: std::process::Child, node: &str, most: usize) -> Result<Vec<u8>, String> {
    let mut stdout = child.stdout.take().ok_or("the output of ssh is missing")?;
    let mut stderr = child.stderr.take().ok_or("the error output of ssh is missing")?;
    // the words of a failure: the first 64 KiB are kept, the rest is read and dropped so that the child always finds its pipe read
    let said = std::thread::spawn(move || {
        let mut kept = Vec::new();
        let _ = (&mut stderr).take(64 << 10).read_to_end(&mut kept);
        let _ = io::copy(&mut stderr, &mut io::sink());
        kept
    });
    let mut answer = Vec::new();
    let read = (&mut stdout).take(most as u64 + 1).read_to_end(&mut answer);
    let over = answer.len() > most;
    if over {
        let _ = child.kill();
    }
    drop(stdout);
    let status = child.wait().map_err(|e| format!("ssh: {e}"))?;
    let why = said.join().unwrap_or_default();
    if over {
        return Err(format!("node {node}: an answer of more than {most} bytes is refused"));
    }
    if let Err(e) = read {
        return Err(format!("node {node}: {e}"));
    }
    if !status.success() {
        let why = String::from_utf8_lossy(&why);
        let line = why.lines().last().unwrap_or("the message is empty");
        return Err(format!("node {node}: {line}"));
    }
    Ok(answer)
}

/// What a lookup found: the entry and the bytes of its files, each checked against its digest.
#[derive(Debug)]
pub struct Found {
    pub entry: Entry,
    pub blobs: Vec<Vec<u8>>,
    /// `local`, or the name of the peer it came from.
    pub from: String,
    /// `local`, `peer` (a node of the owner) or `pool` (a store that is not trusted).
    pub class: &'static str,
}

/// The store on this machine, then peers. A peer that fails is told on stderr once and left out of
/// that lookup; `strict` makes it an error, so a configured peer that is down is never a silent miss.
/// What a peer answers goes through the door (`cache_door.rs`) before a file is written here.
pub struct ChainStore {
    pub local: LocalStore,
    pub peers: Vec<Box<dyn CacheStore>>,
    pub strict: bool,
    pub trust: Trust,
    told: RefCell<BTreeSet<String>>,
    laps: Laps,
}

impl ChainStore {
    /// What the peers left out on purpose since the last call (see [`CacheStore::take_notes`]).
    pub fn take_notes(&self) -> Vec<String> {
        self.peers.iter().flat_map(|peer| peer.take_notes()).collect()
    }

    /// Before the keys of one crate are looked up one after the other: the peers that answer over a network ask for all of them at once. When this
    /// machine holds one of the keys, the lookup ends here and the peers are left alone.
    pub fn look_ahead(&self, keys: &[&str]) {
        if keys.iter().any(|key| matches!(self.local.entry(key), Ok(Some(_)))) {
            return;
        }
        for peer in &self.peers {
            peer.look_ahead(keys);
        }
    }

    /// The time the lookups since the last call spent in each part (this chain and its peers), in milliseconds.
    pub fn take_times(&self) -> Vec<(&'static str, f64)> {
        let mut all = self.laps.take();
        for (name, ms) in self.peers.iter().flat_map(|peer| peer.take_times()) {
            match all.iter_mut().find(|(have, _)| *have == name) {
                Some(have) => have.1 += ms,
                None => all.push((name, ms)),
            }
        }
        all
    }

    pub fn new(local: LocalStore, peers: Vec<Box<dyn CacheStore>>, strict: bool) -> ChainStore {
        ChainStore { local, peers, strict, trust: Trust::default(), told: RefCell::new(BTreeSet::new()), laps: Laps::default() }
    }

    /// The same stores with the rules of `trust`: who signs what is saved, which signers are believed.
    pub fn with_trust(mut self, trust: Trust) -> ChainStore {
        self.trust = trust;
        self
    }

    fn failed(&self, label: &str, why: &str) -> Result<(), String> {
        let line = format!("cache peer {label}: {why}");
        if self.strict {
            return Err(line);
        }
        if self.told.borrow_mut().insert(label.to_string()) {
            eprintln!("AzCI: {line} (this build goes on without it)");
        }
        Ok(())
    }

    /// The entry of `key` in `scope`: here, else at a peer (and then kept here).
    pub fn find(&self, key: &str, scope: &str) -> Result<Option<Found>, String> {
        self.find_unless(key, scope, None)
    }

    /// Like `find`; `leave` names a reason to leave an entry of a peer alone once its document is read, before any file is asked for.
    /// The answer is then an error that starts with [`LEFT_OUT`].
    pub fn find_unless(&self, key: &str, scope: &str, leave: Option<&dyn Fn(&Entry) -> Option<String>>) -> Result<Option<Found>, String> {
        let here = Timing { laps: &self.laps, entries: "local_entries", judge: "local_judge", blobs: "local_blobs", digest: "local_digest" };
        if let Some(found) = self.local.look(key, scope, Some(&here))? {
            return Ok(Some(found));
        }
        let there = Timing { laps: &self.laps, entries: "peer_entries", judge: "peer_judge", blobs: "peer_blobs", digest: "peer_digest" };
        for peer in &self.peers {
            match door::ask(peer.as_ref(), &self.trust, &Question { key, scope, leave, timing: Some(&there) }) {
                Ok(Answer::Admitted(admitted)) => {
                    let wrote = Instant::now();
                    self.local.keep(&admitted)?;
                    self.laps.add("local_write", wrote);
                    return Ok(Some(admitted.into_found()));
                }
                Ok(Answer::Missing) => {}
                Ok(Answer::Refused(why) | Answer::LeftOut(why)) | Err(why) => self.failed(&peer.label(), &why)?,
            }
        }
        Ok(None)
    }

    /// The entry as it is kept: under its key, and signed when this machine has a key to sign with. A key file that cannot
    /// be read is said once and the entry is kept without a signature.
    fn prepared(&self, key: &str, entry: &Entry) -> Entry {
        let mut entry = entry.clone();
        entry.key = key.to_string();
        match self.trust.sign(key, &entry) {
            Ok(signed) => signed,
            Err(why) => {
                if self.told.borrow_mut().insert(format!("sign {why}")) {
                    eprintln!("AzCI: cache: {why} (the entry is kept without a signature)");
                }
                entry
            }
        }
    }

    /// Keeps an entry here and at the peers: blobs first, then the entry.
    pub fn save(&self, key: &str, entry: &Entry, blobs: &[Vec<u8>]) -> Result<(), String> {
        let made = door::made_here(self.prepared(key, entry), blobs)?;
        self.local.keep(&made)?;
        for peer in &self.peers {
            match peer.offer(&made) {
                Ok(Offered::Taken | Offered::ReadOnly) => {}
                Ok(Offered::Refused(why)) | Err(why) => self.failed(&peer.label(), &why)?,
            }
        }
        Ok(())
    }

    /// Notes here what a second compile gave. The peers hear of it when the files differ, so that they stop using the entry too.
    pub fn mark(&self, key: &str, mark: Mark) -> Result<(), String> {
        self.local.mark(key, mark)?;
        match mark {
            Mark::Same => Ok(()),
            Mark::Differs => self.peers.iter().try_for_each(|peer| peer.mark_bad(key).or_else(|why| self.failed(&peer.label(), &why))),
        }
    }
}

/// What `azci cache sync` did in one direction.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Copied {
    pub moved: usize,
    /// The key of each entry that did not pass the check, and the reason. The copy stops at [`MOST_REFUSED`] of them.
    pub refused: Vec<(String, String)>,
}

/// Fetches the entries of `keys` that this machine lacks from `from`: `azci cache sync NODE --pull`. Each one passes the check of a lookup.
pub fn pull_missing(from: &dyn CacheStore, keys: &[String], to: &LocalStore, trust: &Trust, scope: &str) -> Result<Copied, String> {
    let missing: Vec<&String> = keys.iter().filter(|key| !to.holds(key)).collect();
    if !missing.is_empty() && trust.rule_for(from.place()) == Rule::Pool {
        trust.pool().map_err(|why| format!("an entry of {} needs a signature by a key of the pool list: {why}", from.label()))?;
    }
    let mut copied = Copied::default();
    for key in missing {
        match door::ask(from, trust, &Question { key, scope, leave: None, timing: None })? {
            Answer::Admitted(admitted) => {
                to.keep(&admitted)?;
                copied.moved += 1;
            }
            Answer::Missing => {}
            Answer::Refused(why) | Answer::LeftOut(why) => copied.refused.push((key.clone(), why)),
        }
        if copied.refused.len() >= MOST_REFUSED {
            break;
        }
    }
    Ok(copied)
}

/// Offers the entries of this machine that `to` lacks: `azci cache sync NODE --push`. The other machine checks each one by its own rules.
pub fn push_missing(from: &LocalStore, keys: &[String], to: &dyn CacheStore, scope: &str) -> Result<Copied, String> {
    let mut copied = Copied::default();
    for key in keys {
        if to.entry(key)?.is_some() {
            continue;
        }
        let admitted = match door::ask(from, &Trust::default(), &Question { key, scope, leave: None, timing: None })? {
            Answer::Admitted(admitted) if !admitted.entry().bad => admitted,
            // an entry that is out of use stays here
            Answer::Admitted(_) | Answer::Missing => continue,
            Answer::Refused(why) | Answer::LeftOut(why) => {
                copied.refused.push((key.clone(), why));
                continue;
            }
        };
        match to.offer(&admitted)? {
            Offered::Taken => copied.moved += 1,
            Offered::Refused(why) => copied.refused.push((key.clone(), why)),
            Offered::ReadOnly => return Err(format!("{} takes no entries", to.label())),
        }
        if copied.refused.len() >= MOST_REFUSED {
            break;
        }
    }
    Ok(copied)
}

#[cfg(test)]
#[path = "cache_test.rs"]
mod tests;
