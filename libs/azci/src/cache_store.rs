//! `azci cache store`: the one way into cache.azlin.io. It writes straight to the database with the read-write token; the Worker
//! has no write path, no machine but the owner's runs this, and the token is never put on a box.
//!
//!   azci cache store [--url URL | --url-file FILE] [--token-file FILE | AZCI_CACHE_TOKEN | --token TOKEN]
//!                    [--from DIR] [--dry] [--evict] [--schema] [--max-bytes N] [--quorum N]
//!                    [--pool-list FILE] [--lockfile FILE]... [--least-verified N] [--json]
//!
//! An entry is sent only when readers would believe it and the cache may hold it: signed by the key of this machine (the key
//! the pool list names), the signature good, the entry not bad, compiled again and equal at least once, a crate of the REGISTRY
//! (a path, git or workspace crate never leaves the machine and its name is in no row), inside the limits of the schema
//! (`CACHE_SCHEMA.md`), and not evicted at this capacity. `--dry` writes no row and says for each entry why it would go or stay.
//! Eviction (`--evict`): over 90 percent of `max_bytes` the entries of least value go until 80 percent are left; the value of an
//! entry is the time a hit saves (compile time minus the calculated time of a hit) for each byte, times the number of Cargo.lock
//! files given with `--lockfile` that name the crate version; a tie goes to the oldest. What is evicted is written to `evicted`
//! with the capacity epoch and is not sent again until `--max-bytes` raises the capacity (and with it the epoch).
//! A file is cut into parts of at most 1 MiB and each part is stored zstd (level 9) when that is shorter, else as it is, with its encoding
//! and its plain size in its row. The id of a file and the signature of an entry are over the plain bytes. Capacity counts stored bytes.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use azlin_secrets::Zeroizing;
use azul_crypto::sig::VerifyKeys;
use serde_json::{json, Value};

use crate::{
    cache::{self, blob_matches, CacheStore, Entry, LocalStore, MOST_ENTRY_BYTES, MOST_OUTPUTS, POOL_SCOPE},
    cache_db::{Arg, Cell, Db, Stmt, MOST_STATEMENTS},
    cache_encoding, cache_meta, cache_trust,
    cache_trust::Pool,
    rustc_cache::cache_dir_in,
    say,
};

/// The schema as the repository holds it; `--schema` runs this text.
const SCHEMA: &str = include_str!("../../azci-cache/schema.sql");
/// One part of a file in the database, in plain bytes (stored it is zstd or plain, see `cache_encoding`).
const PART_BYTES: usize = cache_encoding::PART_BYTES;
/// A file of an entry is at most this long in PLAIN bytes (the biggest rlib of the first fill is 553 MB): `--max-file-bytes` lowers it,
/// never raises it, because a reader refuses a file over `cache::MOST_BLOB_BYTES` anyway. All files of an entry together: twice that.
pub const MOST_FILE_BYTES: u64 = cache::MOST_BLOB_BYTES;
pub const MOST_ENTRY_FILES_BYTES: u64 = 2 * MOST_FILE_BYTES;
/// Over this percent of `max_bytes` an eviction starts, and it ends at the second one.
pub const EVICT_FROM_PERCENT: u64 = 90;
pub const EVICT_TO_PERCENT: u64 = 80;
/// From this percent the command says the database is nearly full.
pub const WARN_PERCENT: u64 = 80;
/// The time a hit takes is calculated from the size of the files at this many bytes for each millisecond (10 MB a second).
pub const HIT_BYTES_PER_MS: u64 = 10_000;
/// Rows of measurements sent in one run, the newest.
const MOST_META_ROWS: usize = 5000;
/// Cargo.lock files named with `--lockfile`.
const MOST_LOCKFILES: usize = 64;
/// Statements are sent together until their texts add up to this.
const FLUSH_BYTES: usize = 2 << 20;
/// Lines the plan shows without `--json`.
const MOST_PLAN_LINES: usize = 200;
/// The largest token file read.
const MOST_TOKEN_FILE_BYTES: u64 = 4096;

const USAGE: &str = "usage: azci cache store [--url URL | --url-file FILE] [--token-file FILE] [--from DIR] [--dry] [--evict] [--schema] \
[--max-bytes N] [--max-file-bytes N] [--quorum N] [--pool-list FILE] [--lockfile FILE]... [--least-verified N] [--json]";

#[derive(Default)]
struct Options {
    url: Option<String>,
    url_file: Option<PathBuf>,
    token_file: Option<PathBuf>,
    token: Option<Zeroizing<String>>,
    from: Option<PathBuf>,
    dry: bool,
    evict: bool,
    schema: bool,
    max_bytes: Option<u64>,
    max_file_bytes: Option<u64>,
    quorum: Option<usize>,
    pool_list: Option<PathBuf>,
    lockfiles: Vec<PathBuf>,
    least_verified: Option<u32>,
    json: bool,
}

impl std::fmt::Debug for Options {
    /// The options name no value: the token is in them.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Options(values hidden)")
    }
}

fn value_of<'a>(args: &'a [String], at: &mut usize, name: &str) -> Result<&'a str, String> {
    *at += 1;
    args.get(*at).map(String::as_str).ok_or_else(|| format!("{name} needs a value"))
}

fn number<T: std::str::FromStr>(text: &str, name: &str) -> Result<T, String> {
    text.parse().map_err(|_| format!("{name} {text:?} is no number"))
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut at = 0;
    while at < args.len() {
        let name = args[at].as_str();
        match name {
            "--url" => o.url = Some(value_of(args, &mut at, name)?.to_string()),
            "--url-file" => o.url_file = Some(PathBuf::from(value_of(args, &mut at, name)?)),
            "--token-file" => o.token_file = Some(PathBuf::from(value_of(args, &mut at, name)?)),
            "--token" => o.token = Some(Zeroizing::new(value_of(args, &mut at, name)?.to_string())),
            "--from" => o.from = Some(PathBuf::from(value_of(args, &mut at, name)?)),
            "--dry" => o.dry = true,
            "--evict" => o.evict = true,
            "--schema" => o.schema = true,
            "--json" => o.json = true,
            "--max-bytes" => o.max_bytes = Some(number(value_of(args, &mut at, name)?, name)?),
            "--max-file-bytes" => {
                let bytes: u64 = number(value_of(args, &mut at, name)?, name)?;
                if bytes == 0 || bytes > MOST_FILE_BYTES {
                    return Err(format!("--max-file-bytes {bytes}: from 1 to {MOST_FILE_BYTES} (a reader refuses a file over that)"));
                }
                o.max_file_bytes = Some(bytes);
            }
            "--quorum" => o.quorum = Some(number(value_of(args, &mut at, name)?, name)?),
            "--least-verified" => o.least_verified = Some(number(value_of(args, &mut at, name)?, name)?),
            "--pool-list" => o.pool_list = Some(PathBuf::from(value_of(args, &mut at, name)?)),
            "--lockfile" => {
                if o.lockfiles.len() >= MOST_LOCKFILES {
                    return Err(format!("more than {MOST_LOCKFILES} --lockfile"));
                }
                o.lockfiles.push(PathBuf::from(value_of(args, &mut at, name)?));
            }
            other => return Err(format!("{other}: not a flag of cache store\n{USAGE}")),
        }
        at += 1;
    }
    Ok(o)
}

fn first_line_of(path: &Path, what: &str) -> Result<Zeroizing<String>, String> {
    let file = fs::File::open(path).map_err(|e| format!("{what} file {}: {e}", path.display()))?;
    let mut text = Zeroizing::new(String::new());
    file.take(MOST_TOKEN_FILE_BYTES + 1).read_to_string(&mut text).map_err(|e| format!("{what} file {}: {e}", path.display()))?;
    if text.len() as u64 > MOST_TOKEN_FILE_BYTES {
        return Err(format!("{what} file {}: more than {MOST_TOKEN_FILE_BYTES} bytes, a {what} is shorter", path.display()));
    }
    Ok(Zeroizing::new(text.lines().next().unwrap_or("").trim().to_string()))
}

/// The token, from exactly one of `--token-file`, `AZCI_CACHE_TOKEN` and `--token`.
fn token_of(o: &Options, get: &dyn Fn(&str) -> Option<String>) -> Result<Option<Zeroizing<String>>, String> {
    let from_env = get("AZCI_CACHE_TOKEN").filter(|v| !v.trim().is_empty());
    let given = usize::from(o.token_file.is_some()) + usize::from(o.token.is_some()) + usize::from(from_env.is_some());
    if given > 1 {
        return Err("the token is given one way only: --token-file, AZCI_CACHE_TOKEN or --token".to_string());
    }
    if let Some(path) = &o.token_file {
        return first_line_of(path, "token").map(Some);
    }
    if let Some(token) = &o.token {
        eprintln!("AzCI: --token puts the token in the process list of this machine; --token-file keeps it out");
        return Ok(Some(Zeroizing::new(token.trim().to_string())));
    }
    Ok(from_env.map(|v| Zeroizing::new(v.trim().to_string())))
}

fn url_of(o: &Options, get: &dyn Fn(&str) -> Option<String>) -> Result<Option<String>, String> {
    if let Some(url) = &o.url {
        return Ok(Some(url.clone()));
    }
    if let Some(path) = &o.url_file {
        return first_line_of(path, "address").map(|u| Some(u.to_string()));
    }
    Ok(get("AZCI_CACHE_STORE_URL").filter(|v| !v.trim().is_empty()))
}

/// The statements of a schema text: comment lines out, split at the semicolons.
pub fn schema_statements(text: &str) -> Vec<String> {
    let plain: String = text.lines().filter(|l| !l.trim_start().starts_with("--")).collect::<Vec<_>>().join("\n");
    plain.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// What the calculated time of a hit is for files of this many bytes, in milliseconds (at least 1).
pub fn hit_ms_of(bytes: u64) -> u64 {
    (bytes / HIT_BYTES_PER_MS).max(1)
}

/// The value of an entry for eviction, in microseconds saved for each byte, times the lock files that name it. More is kept longer.
pub fn value_of_entry(compile_ms: u64, hit_ms: u64, bytes: u64, refs: u64) -> u64 {
    let saved_us = compile_ms.saturating_sub(hit_ms).saturating_mul(1000);
    (saved_us / bytes.max(1)).saturating_mul(refs)
}

/// The machine's own key and what it is judged against.
struct Me {
    key_id: String,
    keys: VerifyKeys,
}

/// What a lookup of the database says about the entries of this machine's key.
#[derive(Default)]
struct Known {
    /// Keys the database holds an entry of this signer for.
    there: HashSet<String>,
    /// Keys evicted at the capacity epoch in force.
    evicted: HashSet<String>,
}

struct Context<'a> {
    me: Option<&'a Me>,
    pool: Option<&'a Pool>,
    least_verified: u32,
    /// The longest file, in plain bytes, an entry may hold to be sent (`MOST_FILE_BYTES` or what `--max-file-bytes` lowered it to).
    max_file_bytes: u64,
    known: &'a Known,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    Send,
    There,
    Skip(String),
    Refuse(String),
}

fn within_limits(entry: &Entry, max_file_bytes: u64) -> Result<(), String> {
    if entry.to_json().len() > MOST_ENTRY_BYTES {
        return Err(format!("the entry is longer than {MOST_ENTRY_BYTES} bytes"));
    }
    if entry.outputs.len() > MOST_OUTPUTS {
        return Err(format!("{} files, at most {MOST_OUTPUTS} in an entry", entry.outputs.len()));
    }
    let mut total = 0u64;
    for output in &entry.outputs {
        if output.size > max_file_bytes {
            let named = if max_file_bytes < MOST_FILE_BYTES { " (lowered with --max-file-bytes)" } else { "" };
            return Err(format!(
                "the file {} of {} {} is {} plain bytes ({:.1} MB), at most {max_file_bytes} for one file{named}",
                output.name,
                entry.crate_name,
                entry.version,
                output.size,
                output.size as f64 / 1e6
            ));
        }
        total += output.size;
    }
    if total > MOST_ENTRY_FILES_BYTES {
        return Err(format!("the files are {total} bytes together, at most {MOST_ENTRY_FILES_BYTES}"));
    }
    Entry::parse(&entry.to_json()).map(|_| ()).map_err(|why| format!("a reader would not read the entry: {why}"))
}

fn decide(entry: &Entry, ctx: &Context) -> Outcome {
    if entry.scope != POOL_SCOPE {
        return Outcome::Skip(format!("the scope is {}, not {POOL_SCOPE}", entry.scope));
    }
    if !entry.meta.registry {
        return Outcome::Skip("not a crate of the registry (a path, git or workspace crate never leaves this machine)".to_string());
    }
    if entry.bad {
        return Outcome::Skip("marked bad: compiling it again gave other files".to_string());
    }
    let Some(signer) = &entry.signer else {
        return Outcome::Skip("no signature (this machine had no signing key when it was made)".to_string());
    };
    let Some(me) = ctx.me else {
        return Outcome::Skip("this machine has no signing key (azci cache pool-key --create makes one)".to_string());
    };
    if signer.key_id != me.key_id {
        return Outcome::Skip(format!("signed by the key {}, not by the key of this machine ({})", signer.key_id, me.key_id));
    }
    if let Err(why) = cache_trust::check_signature(entry, &entry.key, &me.keys) {
        return Outcome::Skip(format!("the signature is no good: {why}"));
    }
    if let Some(pool) = ctx.pool {
        if pool.key(&me.key_id).is_none() {
            return Outcome::Skip(format!("the key of this machine ({}) is not in the pool list, so readers would refuse it", me.key_id));
        }
    }
    if entry.verified < ctx.least_verified {
        return Outcome::Skip(format!(
            "compiled again and equal {} times, at least {} wanted (a build with AZCI_CACHE_VERIFY=1 checks every hit)",
            entry.verified, ctx.least_verified
        ));
    }
    if let Err(why) = within_limits(entry, ctx.max_file_bytes) {
        return Outcome::Skip(format!("over the limits of the schema: {why}"));
    }
    if ctx.known.there.contains(&entry.key) {
        return Outcome::There;
    }
    if ctx.known.evicted.contains(&entry.key) {
        return Outcome::Refuse("evicted at this capacity; it is sent again when --max-bytes raises the capacity".to_string());
    }
    Outcome::Send
}

/// One entry of the plan.
#[derive(Debug, Clone)]
struct Line {
    key: String,
    name: String,
    files: usize,
    /// The plain bytes of the files.
    bytes: u64,
    /// The bytes the database stores for them (zstd per part): known after the files are read, in a dry run and in a send.
    stored: Option<u64>,
    outcome: Outcome,
}

impl Line {
    fn word(&self) -> &'static str {
        match self.outcome {
            Outcome::Send => "send",
            Outcome::There => "there",
            Outcome::Skip(_) => "skip",
            Outcome::Refuse(_) => "refused",
        }
    }

    fn reason(&self) -> &str {
        match &self.outcome {
            Outcome::Skip(why) | Outcome::Refuse(why) => why,
            Outcome::There => "the database has it",
            Outcome::Send => "",
        }
    }
}

fn kb(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

/// Sends statements in groups, and counts what the database says it read and wrote.
struct Sender<'a> {
    db: Option<&'a Db>,
    queue: Vec<Stmt>,
    queued: usize,
    requests: u64,
    statements: u64,
    rows_read: u64,
    rows_written: u64,
}

fn stmt_bytes(stmt: &Stmt) -> usize {
    stmt.sql.len()
        + stmt
            .args
            .iter()
            .map(|a| match a {
                Arg::Text(t) => t.len(),
                Arg::Blob(b) => b.len() * 4 / 3,
                _ => 8,
            })
            .sum::<usize>()
}

impl<'a> Sender<'a> {
    fn new(db: Option<&'a Db>) -> Sender<'a> {
        Sender { db, queue: Vec::new(), queued: 0, requests: 0, statements: 0, rows_read: 0, rows_written: 0 }
    }

    fn push(&mut self, stmt: Stmt) -> Result<(), String> {
        self.queued += stmt_bytes(&stmt);
        self.queue.push(stmt);
        if self.queue.len() >= MOST_STATEMENTS || self.queued >= FLUSH_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        if self.queue.is_empty() {
            return Ok(());
        }
        let db = self.db.ok_or("no database to send to")?;
        let answers = db.run(&self.queue)?;
        self.requests += 1;
        self.statements += self.queue.len() as u64;
        for answer in &answers {
            self.rows_read += answer.rows_read;
            self.rows_written += answer.rows_written;
        }
        self.queue.clear();
        self.queued = 0;
        Ok(())
    }

    /// A query: what is queued goes first, so that the answer sees it.
    fn ask(&mut self, sql: &str, args: Vec<Arg>) -> Result<Vec<Vec<Cell>>, String> {
        self.flush()?;
        let db = self.db.ok_or("no database to ask")?;
        let answer = db.one(sql, args)?;
        self.requests += 1;
        self.statements += 1;
        self.rows_read += answer.rows_read;
        self.rows_written += answer.rows_written;
        Ok(answer.rows)
    }

    fn line(&self) -> String {
        format!(
            "database: {} requests, {} statements, {} rows read, {} rows written (as the database counts them)",
            self.requests, self.statements, self.rows_read, self.rows_written
        )
    }
}

fn settings(sender: &mut Sender) -> Result<BTreeMap<String, String>, String> {
    Ok(sender.ask("SELECT name, value FROM settings", vec![])?.iter().map(|row| (row[0].text(), row[1].text())).collect())
}

fn setting_number(map: &BTreeMap<String, String>, name: &str) -> u64 {
    map.get(name).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn set_setting(sender: &mut Sender, name: &str, value: &str) -> Result<(), String> {
    sender.push(Stmt::new("INSERT OR REPLACE INTO settings (name, value) VALUES (?1, ?2)", vec![Arg::text(name), Arg::text(value)]))
}

/// The bytes the database holds for the cache: files as they are stored (zstd per part), entries, rows, pool lists.
fn used_bytes(sender: &mut Sender) -> Result<u64, String> {
    let rows = sender.ask(
        "SELECT (SELECT COALESCE(SUM(stored), 0) FROM blob_files) + (SELECT COALESCE(SUM(LENGTH(doc)), 0) FROM entries) \
         + (SELECT COALESCE(SUM(LENGTH(line)), 0) FROM meta_rows) + (SELECT COALESCE(SUM(LENGTH(text) + LENGTH(sig)), 0) FROM pool_lists)",
        vec![],
    )?;
    Ok(rows.first().and_then(|r| r.first()).map_or(0, |c| c.int().max(0) as u64))
}

fn lock_counts(files: &[PathBuf]) -> Result<HashMap<(String, String), u64>, String> {
    let mut counts: HashMap<(String, String), u64> = HashMap::new();
    for file in files {
        let text = fs::read_to_string(file).map_err(|e| format!("lock file {}: {e}", file.display()))?;
        let packages: BTreeSet<(String, String)> = cache_meta::lock_packages(&text).map_err(|e| format!("{}: {e}", file.display()))?.into_iter().collect();
        for package in packages {
            *counts.entry(package).or_insert(0) += 1;
        }
    }
    Ok(counts)
}

/// The key of this machine, when the file is there.
fn me_of(get: &dyn Fn(&str) -> Option<String>) -> Result<Option<Me>, String> {
    let Some(path) = cache_trust::node_key_path(get) else { return Ok(None) };
    Ok(cache_trust::load_signing(&path)?.map(|s| Me { key_id: s.key_id().to_string(), keys: s.verify_keys() }))
}

/// One row of the entries table, as eviction reads it.
#[derive(Clone, Debug)]
struct Stored {
    key: String,
    signer: String,
    crate_name: String,
    version: String,
    compile_ms: u64,
    hit_ms: u64,
    bytes: u64,
    refs: u64,
    inserted_at: u64,
    doc_bytes: u64,
}

/// What an eviction takes out.
#[derive(Debug, Default, PartialEq, Eq)]
struct EvictionPlan {
    /// Indexes into the rows given, in the order they go.
    entries: Vec<usize>,
    /// Files that no entry names any more once those are gone.
    orphans: Vec<String>,
    freed: u64,
    /// The highest value of an entry evicted.
    cutoff: u64,
}

/// Chooses what to evict: from `used` bytes down to `target`, the entries of least value first, the oldest first on a tie.
fn plan_eviction(rows: &[Stored], blobs_of: &HashMap<(String, String), Vec<String>>, blob_size: &HashMap<String, u64>, used: u64, target: u64) -> EvictionPlan {
    let mut refs: HashMap<&str, u64> = HashMap::new();
    for list in blobs_of.values() {
        for blob in list {
            *refs.entry(blob.as_str()).or_insert(0) += 1;
        }
    }
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by_key(|&i| (value_of_entry(rows[i].compile_ms, rows[i].hit_ms, rows[i].bytes, rows[i].refs), rows[i].inserted_at, rows[i].key.clone()));
    let mut plan = EvictionPlan::default();
    let mut left = used;
    for i in order {
        if left <= target {
            break;
        }
        let row = &rows[i];
        let mut freed = row.doc_bytes;
        if let Some(list) = blobs_of.get(&(row.key.clone(), row.signer.clone())) {
            for blob in list {
                let Some(count) = refs.get_mut(blob.as_str()) else { continue };
                *count = count.saturating_sub(1);
                if *count == 0 {
                    freed += blob_size.get(blob).copied().unwrap_or(0);
                    plan.orphans.push(blob.clone());
                }
            }
        }
        left = left.saturating_sub(freed);
        plan.freed += freed;
        plan.cutoff = plan.cutoff.max(value_of_entry(row.compile_ms, row.hit_ms, row.bytes, row.refs));
        plan.entries.push(i);
    }
    plan
}

/// Where the last run left its report: what was refused, for `azci cache stats` and the line of a reader.
pub fn report_path(dir: &Path) -> PathBuf {
    dir.join("store-report.json")
}

fn read_report(dir: &Path) -> Value {
    fs::read_to_string(report_path(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// How many entries the last `cache store` on this machine refused.
pub fn refused_count(dir: &Path) -> usize {
    read_report(dir)["refused"].as_array().map_or(0, Vec::len)
}

/// The refused entries of the last run, one line each.
pub fn refused_lines(dir: &Path) -> Vec<String> {
    read_report(dir)["refused"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|r| format!("{} {}: {}", r["crate"].as_str().unwrap_or(""), r["version"].as_str().unwrap_or(""), r["reason"].as_str().unwrap_or("")))
                .collect()
        })
        .unwrap_or_default()
}

fn names_of(entry: &Entry) -> String {
    format!("{} {}", entry.crate_name, entry.version)
}

fn in_list(count: usize) -> String {
    (1..=count).map(|n| format!("?{n}")).collect::<Vec<_>>().join(",")
}

/// Where the lines of a run go: to the terminal, or to a list in a test.
type Out<'a> = &'a mut dyn FnMut(&str);

/// `azci cache store`.
pub fn command(args: &[String]) -> Result<u8, String> {
    let env: Vec<(String, String)> = std::env::vars().collect();
    let get = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let release = cache_trust::release_key().ok();
    run(args, &get, &mut |line| say(line), release.as_ref())
}

/// The pool list in `path` with its signature, when the release key of this build signed it.
fn pool_at(path: &Path, release: Option<&VerifyKeys>) -> Option<Pool> {
    let release = release?;
    let text = fs::read(path).ok()?;
    let signature = fs::read(cache_trust::signature_path(path)).ok()?;
    cache_trust::verify_pool_list(&text, &signature, release, 0).ok()
}

fn run(args: &[String], get: &dyn Fn(&str) -> Option<String>, out: Out, release: Option<&VerifyKeys>) -> Result<u8, String> {
    let o = parse(args)?;
    let dir = match &o.from {
        Some(dir) => dir.clone(),
        None => cache_dir_in(get)?,
    };
    let url = url_of(&o, get)?;
    let token = token_of(&o, get)?;
    let db = match (&url, &token) {
        (Some(url), Some(token)) => Some(Db::new(url, token)?),
        (Some(_), None) if o.dry => None,
        (Some(_), None) => return Err("no token: --token-file FILE (the read-write one), or AZCI_CACHE_TOKEN".to_string()),
        (None, _) if o.dry && !o.schema => None,
        (None, _) => return Err("no address of the database: --url URL or --url-file FILE".to_string()),
    };
    if o.dry && db.is_none() {
        out("dry run without the database: the entries are not compared with what it holds");
    }
    let mut sender = Sender::new(db.as_ref());
    let now = cache::now_s();

    if o.schema {
        let statements = schema_statements(SCHEMA);
        if o.dry {
            out(&format!("schema: {} statements would run", statements.len()));
        } else {
            let count = statements.len();
            for text in statements {
                sender.push(Stmt::new(&text, vec![]))?;
            }
            sender.flush()?;
            out(&format!("schema: {count} statements run"));
        }
    }
    let mut settings_map = if sender.db.is_some() && !(o.schema && o.dry) {
        settings(&mut sender).map_err(|why| if why.contains("no such table") { format!("{why} (azci cache store --schema makes the tables)") } else { why })?
    } else {
        BTreeMap::new()
    };
    if let Some(bytes) = o.max_bytes {
        let old = setting_number(&settings_map, "max_bytes");
        out(&format!("capacity: {old} -> {bytes} bytes"));
        if !o.dry {
            set_setting(&mut sender, "max_bytes", &bytes.to_string())?;
            if old > 0 && bytes > old {
                let epoch = setting_number(&settings_map, "capacity_epoch").max(1) + 1;
                set_setting(&mut sender, "capacity_epoch", &epoch.to_string())?;
                settings_map.insert("capacity_epoch".to_string(), epoch.to_string());
                out(&format!("capacity epoch {epoch}: entries evicted before are sent again"));
            }
            settings_map.insert("max_bytes".to_string(), bytes.to_string());
        }
    }
    if let Some(quorum) = o.quorum {
        if !(1..=cache_trust::MOST_QUORUM).contains(&quorum) {
            return Err(format!("--quorum is 1 to {}", cache_trust::MOST_QUORUM));
        }
        out(&format!("quorum: {quorum}"));
        if !o.dry {
            set_setting(&mut sender, "quorum", &quorum.to_string())?;
        }
    }
    if let Some(path) = &o.pool_list {
        send_pool_list(&mut sender, path, release, o.dry, now, out)?;
    }

    // what this machine holds and what the database says about it
    let local = LocalStore::open(&dir, u64::MAX / 2)?;
    let me = me_of(get)?;
    let pool_path = o.pool_list.clone().or_else(|| get("AZCI_CACHE_POOL_LIST").filter(|v| !v.is_empty()).map(PathBuf::from)).unwrap_or_else(|| cache_trust::default_pool_path(&dir));
    let pool = pool_at(&pool_path, release);
    if pool.is_none() {
        out("pool list: none was read here; entries are sent, and readers refuse them until the pool list names this machine's key");
    }
    let mut known = Known::default();
    if let (Some(me), true) = (&me, sender.db.is_some()) {
        for row in sender.ask("SELECT key FROM entries WHERE namespace = 'pool' AND signer = ?1", vec![Arg::text(&me.key_id)])? {
            known.there.insert(row[0].text());
        }
        let epoch = setting_number(&settings_map, "capacity_epoch").max(1);
        for row in sender.ask("SELECT key FROM evicted WHERE namespace = 'pool' AND signer = ?1 AND capacity_epoch = ?2", vec![Arg::text(&me.key_id), Arg::Int(epoch as i64)])? {
            known.evicted.insert(row[0].text());
        }
    }
    let ctx = Context { me: me.as_ref(), pool: pool.as_ref(), least_verified: o.least_verified.unwrap_or(1), max_file_bytes: o.max_file_bytes.unwrap_or(MOST_FILE_BYTES), known: &known };
    let locks = lock_counts(&o.lockfiles)?;
    let mut entries = local.read_entries();
    entries.sort_by(|a, b| (&a.crate_name, &a.version, &a.key).cmp(&(&b.crate_name, &b.version, &b.key)));
    let mut plan: Vec<(Line, Entry)> = Vec::new();
    for entry in entries {
        let outcome = decide(&entry, &ctx);
        let bytes = entry.outputs.iter().map(|o| o.size).sum::<u64>();
        plan.push((Line { key: entry.key.clone(), name: names_of(&entry), files: entry.outputs.len(), bytes, stored: None, outcome }, entry));
    }

    // the files of what is sent are read now, so that a file that is gone here is a skip and not a half upload
    for (line, entry) in &mut plan {
        if line.outcome != Outcome::Send {
            continue;
        }
        let mut stored = 0u64;
        for output in &entry.outputs {
            match local.blob(&output.blob) {
                Ok(Some(data)) if blob_matches(&output.blob, &data) => {
                    // a dry run says what the database would keep: the parts are encoded here to count them
                    if o.dry {
                        match stored_parts(&data) {
                            Ok(parts) => stored += parts.iter().map(|p| p.bytes.len() as u64).sum::<u64>(),
                            Err(why) => {
                                line.outcome = Outcome::Skip(format!("the file {} cannot be encoded: {why}", output.name));
                                break;
                            }
                        }
                    }
                }
                _ => {
                    line.outcome = Outcome::Skip(format!("the file {} is missing or damaged here", output.name));
                    break;
                }
            }
        }
        if o.dry && line.outcome == Outcome::Send {
            line.stored = Some(stored);
        }
    }
    show_plan(&plan, &o, out);
    let count_of = |wanted: fn(&Outcome) -> bool| plan.iter().filter(|(l, _)| wanted(&l.outcome)).count();
    let send_bytes: u64 = plan.iter().filter(|(l, _)| l.outcome == Outcome::Send).map(|(l, _)| l.bytes).sum();
    let send_stored: u64 = plan.iter().filter(|(l, _)| l.outcome == Outcome::Send).filter_map(|(l, _)| l.stored).sum();
    let rows = meta_rows_of(&cache_meta::MetaLog::open(&dir, POOL_SCOPE), now);
    if o.dry {
        out(&format!(
            "dry run: {} entries ({} plain, {} stored) would be sent, {} are there, {} are skipped, {} refused; {} measurement rows would be sent; no request wrote anything",
            count_of(|o| *o == Outcome::Send),
            kb(send_bytes),
            kb(send_stored),
            count_of(|o| *o == Outcome::There),
            count_of(|o| matches!(o, Outcome::Skip(_))),
            count_of(|o| matches!(o, Outcome::Refuse(_))),
            rows.len()
        ));
        let (held, capacity) = (setting_number(&settings_map, "used_bytes"), setting_number(&settings_map, "max_bytes"));
        out(&format!(
            "capacity counts stored bytes: the database held {} stored at the last run of cache store (capacity {}); this plan adds {} stored ({} plain)",
            kb(held),
            if capacity == 0 { "not set".to_string() } else { kb(capacity) },
            kb(send_stored),
            kb(send_bytes)
        ));
        if o.evict && sender.db.is_some() {
            eviction(&mut sender, &settings_map, true, now, out)?;
        }
        if sender.db.is_some() {
            out(&sender.line());
        }
        return Ok(0);
    }

    let mut sent_count = 0usize;
    let (mut sent_plain, mut sent_stored) = (0u64, 0u64);
    for (_, entry) in plan.iter().filter(|(l, _)| l.outcome == Outcome::Send) {
        let sent = send_entry(&mut sender, &local, entry, &locks, now)?;
        sent_plain += sent.plain;
        sent_stored += sent.stored;
        sent_count += 1;
    }
    for ((name, version), count) in &locks {
        sender.push(Stmt::new(
            "UPDATE entries SET refs = ?1 WHERE namespace = 'pool' AND crate = ?2 AND version = ?3 AND refs <> ?1",
            vec![Arg::Int(*count as i64), Arg::text(name), Arg::text(version)],
        ))?;
    }
    for (day, id, line) in &rows {
        sender.push(Stmt::new(
            "INSERT OR IGNORE INTO meta_rows (namespace, day, id, line) VALUES ('pool', ?1, ?2, ?3)",
            vec![Arg::text(day), Arg::text(id), Arg::text(line)],
        ))?;
    }
    sender.flush()?;
    out(&format!("sent {sent_count} entries ({} plain, {} stored; zstd per part) and {} measurement rows", kb(sent_plain), kb(sent_stored), rows.len()));
    if o.evict {
        eviction(&mut sender, &settings_map, false, now, out)?;
    }

    // the size, for the fill the Worker reports, and the line over 80 percent
    let used = used_bytes(&mut sender)?;
    set_setting(&mut sender, "used_bytes", &used.to_string())?;
    sender.flush()?;
    let max = setting_number(&settings_map, "max_bytes");
    if max > 0 {
        let percent = used * 100 / max;
        out(&format!("the database holds {} of {} ({percent} percent)", kb(used), kb(max)));
        if percent > WARN_PERCENT {
            eprintln!("AzCI: cache store: the database is {percent} percent full; --evict takes out the entries of least value");
        }
    } else {
        out(&format!("the database holds {} (no capacity is set: --max-bytes N)", kb(used)));
    }
    write_report(&dir, &plan, now, Totals { sent: sent_count, plain: sent_plain, stored: sent_stored, used, max })?;
    out(&sender.line());
    Ok(0)
}

fn show_plan(plan: &[(Line, Entry)], o: &Options, out: Out) {
    if o.json {
        let list: Vec<Value> = plan
            .iter()
            .map(|(l, _)| json!({ "key": l.key, "entry": l.name, "action": l.word(), "files": l.files, "bytes": l.bytes, "stored": l.stored, "reason": l.reason() }))
            .collect();
        out(&Value::Array(list).to_string());
        return;
    }
    if !o.dry {
        return;
    }
    for (line, _) in plan.iter().take(MOST_PLAN_LINES) {
        let why = if line.reason().is_empty() { String::new() } else { format!(": {}", line.reason()) };
        let sizes = match line.stored {
            Some(stored) => format!("{} plain, {} stored", kb(line.bytes), kb(stored)),
            None => kb(line.bytes),
        };
        out(&format!("  {:7} {} ({} files, {sizes}){why}", line.word(), line.name, line.files));
    }
    if plan.len() > MOST_PLAN_LINES {
        out(&format!("  and {} more (--json lists all)", plan.len() - MOST_PLAN_LINES));
    }
}

/// What a run sent and what the database holds after it: plain bytes of the files, the bytes stored for them, the stored bytes of the
/// whole database and its capacity (the capacity counts stored bytes).
struct Totals {
    sent: usize,
    plain: u64,
    stored: u64,
    used: u64,
    max: u64,
}

/// The line `azci cache stats` shows for the last run of `cache store` on this machine, with plain and stored bytes both named.
pub fn last_store_line(dir: &Path) -> Option<String> {
    let report = read_report(dir);
    let sent = &report["sent"];
    let number = |name: &str| sent[name].as_u64();
    let (entries, plain, stored, used) = (number("entries")?, number("plain")?, number("stored")?, number("database_stored")?);
    let capacity = match number("capacity") {
        Some(max) if max > 0 => format!(" of {} ({} percent)", kb(max), used * 100 / max),
        _ => String::new(),
    };
    Some(format!(
        "last cache store: {entries} entries sent, {} plain stored as {}; the database holds {} stored bytes{capacity} (the capacity counts stored bytes)",
        kb(plain),
        kb(stored),
        kb(used)
    ))
}

fn write_report(dir: &Path, plan: &[(Line, Entry)], now: u64, totals: Totals) -> Result<(), String> {
    let refused: Vec<Value> = plan
        .iter()
        .filter(|(l, _)| matches!(l.outcome, Outcome::Refuse(_)))
        .map(|(l, e)| json!({ "crate": e.crate_name, "version": e.version, "key": l.key, "reason": l.reason() }))
        .collect();
    let report = json!({
        "at": now,
        "refused": refused,
        "sent": { "entries": totals.sent, "plain": totals.plain, "stored": totals.stored, "database_stored": totals.used, "capacity": totals.max },
    });
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    fs::write(report_path(dir), report.to_string()).map_err(|e| format!("{}: {e}", report_path(dir).display()))
}

/// The measurement rows of registry crates, newest first up to the limit, as (day, id, line).
fn meta_rows_of(log: &cache_meta::MetaLog, now: u64) -> Vec<(String, String, String)> {
    let mut rows: Vec<(String, String, String)> = log
        .day_lines(now)
        .into_iter()
        .filter(|(_, _, row)| row.meta.registry && !row.crate_name.is_empty() && !row.version.is_empty())
        .map(|(day, line, _)| {
            let id = cache::id_of(azul_crypto::hash::HashRole::Id, &[line.as_bytes()]);
            (day, id, line)
        })
        .collect();
    if rows.len() > MOST_META_ROWS {
        rows.drain(..rows.len() - MOST_META_ROWS);
    }
    rows
}

fn send_pool_list(sender: &mut Sender, path: &Path, release: Option<&VerifyKeys>, dry: bool, now: u64, out: Out) -> Result<(), String> {
    let release = release.ok_or("no release key in this build: a pool list cannot be checked")?;
    let sig_path = cache_trust::signature_path(path);
    let text = fs::read(path).map_err(|e| format!("pool list {}: {e}", path.display()))?;
    let signature = fs::read(&sig_path).map_err(|e| format!("pool list signature {}: {e}", sig_path.display()))?;
    let pool = cache_trust::verify_pool_list(&text, &signature, release, 0)?;
    out(&format!("pool list: serial {}, {} signers, signed by the release key", pool.epoch, pool.ids().len()));
    if dry {
        return Ok(());
    }
    let newest = sender.ask("SELECT COALESCE(MAX(serial), 0) FROM pool_lists", vec![])?.first().and_then(|r| r.first()).map_or(0, Cell::int);
    if (pool.epoch as i64) <= newest {
        return Err(format!("the database holds the pool list with serial {newest}; a new one has a higher serial"));
    }
    let text = String::from_utf8(text).map_err(|_| "the pool list is not text".to_string())?;
    sender.push(Stmt::new(
        "INSERT INTO pool_lists (serial, text, sig, stored_at) VALUES (?1, ?2, ?3, ?4)",
        vec![Arg::Int(pool.epoch as i64), Arg::Text(text), Arg::Text(azul_crypto::vectors::encode_hex(&signature)), Arg::Int(now as i64)],
    ))?;
    sender.flush()
}

/// The files of an entry and then the entry: a reader that sees the entry finds its files.
/// The parts of a file as they are stored: the plain file cut at [`PART_BYTES`], each part zstd or plain. An empty file is one empty part.
fn stored_parts(data: &[u8]) -> Result<Vec<cache_encoding::Part>, String> {
    if data.is_empty() {
        return Ok(vec![cache_encoding::encode(&[], cache_encoding::LEVEL)?]);
    }
    data.chunks(PART_BYTES).map(|piece| cache_encoding::encode(piece, cache_encoding::LEVEL)).collect()
}

/// What `send_entry` stored for one entry: the plain bytes of its files and the bytes the database keeps for them.
struct Sent {
    plain: u64,
    stored: u64,
}

fn send_entry(sender: &mut Sender, local: &LocalStore, entry: &Entry, locks: &HashMap<(String, String), u64>, now: u64) -> Result<Sent, String> {
    let signer = entry.signer.as_ref().ok_or("an entry without a signature is not sent")?;
    let wanted: BTreeSet<&str> = entry.outputs.iter().map(|o| o.blob.as_str()).collect();
    let list: Vec<&str> = wanted.iter().copied().collect();
    // the files the database has, with the bytes it keeps for them
    let mut there: HashMap<String, u64> = HashMap::new();
    for chunk in list.chunks(50) {
        let sql = format!("SELECT id, stored FROM blob_files WHERE id IN ({})", in_list(chunk.len()));
        for row in sender.ask(&sql, chunk.iter().map(|id| Arg::text(id)).collect())? {
            there.insert(row[0].text(), row[1].int().max(0) as u64);
        }
    }
    let (mut plain, mut stored) = (0u64, 0u64);
    for id in &list {
        let data = local.blob(id)?.ok_or_else(|| format!("the file {id} is gone from this machine"))?;
        plain += data.len() as u64;
        if let Some(already) = there.get(*id) {
            stored += already;
            continue;
        }
        let parts = stored_parts(&data)?;
        let count = parts.len();
        let mut file_stored = 0u64;
        for (seq, part) in parts.into_iter().enumerate() {
            file_stored += part.bytes.len() as u64;
            sender.push(Stmt::new(
                "INSERT OR IGNORE INTO blob_chunks (id, seq, parts, encoding, plain, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                vec![Arg::text(id), Arg::Int(seq as i64), Arg::Int(count as i64), Arg::text(part.encoding), Arg::Int(part.plain as i64), Arg::Blob(part.bytes)],
            ))?;
            sender.flush()?;
        }
        // the row of the file comes after its last part: a file with a row is whole
        sender.push(Stmt::new(
            "INSERT OR IGNORE INTO blob_files (id, size, stored, parts) VALUES (?1, ?2, ?3, ?4)",
            vec![Arg::text(id), Arg::Int(data.len() as i64), Arg::Int(file_stored as i64), Arg::Int(count as i64)],
        ))?;
        stored += file_stored;
    }
    let doc = entry.to_json();
    let bytes = stored + doc.len() as u64;
    let refs = locks.get(&(entry.crate_name.clone(), entry.version.clone())).copied().unwrap_or(0);
    sender.push(Stmt::new(
        "INSERT OR REPLACE INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at) \
         VALUES ('pool', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        vec![
            Arg::text(&entry.key),
            Arg::text(&signer.key_id),
            Arg::Text(doc),
            Arg::text(&entry.crate_name),
            Arg::text(&entry.version),
            Arg::Int(entry.compile_ms as i64),
            Arg::Int(hit_ms_of(bytes) as i64),
            Arg::Int(bytes as i64),
            Arg::Int(refs as i64),
            Arg::Int(now as i64),
        ],
    ))?;
    for id in &list {
        sender.push(Stmt::new(
            "INSERT OR IGNORE INTO entry_blobs (namespace, key, signer, blob) VALUES ('pool', ?1, ?2, ?3)",
            vec![Arg::text(&entry.key), Arg::text(&signer.key_id), Arg::text(id)],
        ))?;
    }
    Ok(Sent { plain, stored })
}

/// Takes the entries of least value out when the database is over 90 percent of its capacity, down to 80 percent.
fn eviction(sender: &mut Sender, settings_map: &BTreeMap<String, String>, dry: bool, now: u64, out: Out) -> Result<(), String> {
    let max = setting_number(settings_map, "max_bytes");
    if max == 0 {
        out("eviction: no capacity is set (--max-bytes N), so no entry is evicted");
        return Ok(());
    }
    sender.flush()?;
    let used = used_bytes(sender)?;
    if used * 100 <= max * EVICT_FROM_PERCENT {
        out(&format!("eviction: the database is at {} percent, under {EVICT_FROM_PERCENT}: no entry is evicted", used * 100 / max));
        return Ok(());
    }
    let epoch = setting_number(settings_map, "capacity_epoch").max(1);
    let rows: Vec<Stored> = sender
        .ask("SELECT key, signer, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at, LENGTH(doc) FROM entries WHERE namespace = 'pool'", vec![])?
        .iter()
        .map(|r| Stored {
            key: r[0].text(),
            signer: r[1].text(),
            crate_name: r[2].text(),
            version: r[3].text(),
            compile_ms: r[4].int().max(0) as u64,
            hit_ms: r[5].int().max(0) as u64,
            bytes: r[6].int().max(0) as u64,
            refs: r[7].int().max(0) as u64,
            inserted_at: r[8].int().max(0) as u64,
            doc_bytes: r[9].int().max(0) as u64,
        })
        .collect();
    let mut blobs_of: HashMap<(String, String), Vec<String>> = HashMap::new();
    for r in sender.ask("SELECT key, signer, blob FROM entry_blobs WHERE namespace = 'pool'", vec![])? {
        blobs_of.entry((r[0].text(), r[1].text())).or_default().push(r[2].text());
    }
    let blob_size: HashMap<String, u64> = sender.ask("SELECT id, stored FROM blob_files", vec![])?.iter().map(|r| (r[0].text(), r[1].int().max(0) as u64)).collect();
    let target = max * EVICT_TO_PERCENT / 100;
    let plan = plan_eviction(&rows, &blobs_of, &blob_size, used, target);
    out(&format!(
        "eviction: {} percent full, {} entries of least value ({}) {}",
        used * 100 / max,
        plan.entries.len(),
        kb(plan.freed),
        if dry { "would go" } else { "go" }
    ));
    if dry {
        for &i in plan.entries.iter().take(MOST_PLAN_LINES) {
            out(&format!("  evict   {} {} (value {}, {} lock files, {})", rows[i].crate_name, rows[i].version, value_of_entry(rows[i].compile_ms, rows[i].hit_ms, rows[i].bytes, rows[i].refs), rows[i].refs, kb(rows[i].bytes)));
        }
        return Ok(());
    }
    for &i in &plan.entries {
        let r = &rows[i];
        sender.push(Stmt::new(
            "INSERT OR REPLACE INTO evicted (namespace, key, signer, crate, version, bytes, hits, saved_ms, evicted_at, reason, capacity_epoch) \
             VALUES ('pool', ?1, ?2, ?3, ?4, ?5, 0, 0, ?6, ?7, ?8)",
            vec![
                Arg::text(&r.key),
                Arg::text(&r.signer),
                Arg::text(&r.crate_name),
                Arg::text(&r.version),
                Arg::Int(r.bytes as i64),
                Arg::Int(now as i64),
                Arg::text(&format!("value {} for each byte, {} lock files", value_of_entry(r.compile_ms, r.hit_ms, r.bytes, r.refs), r.refs)),
                Arg::Int(epoch as i64),
            ],
        ))?;
        sender.push(Stmt::new("DELETE FROM entry_blobs WHERE namespace = 'pool' AND key = ?1 AND signer = ?2", vec![Arg::text(&r.key), Arg::text(&r.signer)]))?;
        sender.push(Stmt::new("DELETE FROM entries WHERE namespace = 'pool' AND key = ?1 AND signer = ?2", vec![Arg::text(&r.key), Arg::text(&r.signer)]))?;
    }
    for id in &plan.orphans {
        sender.push(Stmt::new("DELETE FROM blob_chunks WHERE id = ?1", vec![Arg::text(id)]))?;
        sender.push(Stmt::new("DELETE FROM blob_files WHERE id = ?1", vec![Arg::text(id)]))?;
    }
    set_setting(sender, "cutoff", &plan.cutoff.to_string())?;
    sender.flush()
}

#[cfg(test)]
#[path = "cache_store_test.rs"]
mod tests;
