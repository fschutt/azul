//! The commands of `azci cache` that talk to the cache database (cache.azlin.io) with a token, each named for its effect. It is written
//! straight to the database with the read-write token: the Worker has no write path, no machine but the owner's runs these, and the
//! token is never put on a box.
//!
//!   init-schema       makes or migrates the tables, sends no entry
//!   init-hits-db      makes the table of the hit counters in their own (second) database, sends no entry
//!   set-capacity N    sets `max_bytes`; a higher number starts a new capacity epoch (evicted entries are sent again)
//!   set-pool-list F   stores the pool list the release key signed (and the quorum with `--quorum`)
//!   store             the ONLY command that sends entries, and their measurement rows
//!   evict             takes the entries of least value out when the database is over 90 percent of its capacity
//!   remove-entries    takes entries out by signer and day, or by a file of keys
//!
//! A command does what its name says and has no other effect: a flag never changes it into another one (a `--schema` that also uploaded the
//! entries of the cache folder was the first case; the old flags are refused with the name of the command that has their effect, see
//! `cache_help::RETIRED`). `--dry` changes no row. Every command that writes records `used_bytes` from the tables (the sum of the stored
//! sizes), never from its own increments, so a run that was stopped half way leaves no wrong size for longer than the next run.
//!
//! An entry is sent only when readers would believe it and the cache may hold it: signed by the key of this machine (the key
//! the pool list names), the signature good, the entry not bad, compiled again and equal at least once, a crate of the REGISTRY
//! (a path, git or workspace crate never leaves the machine and its name is in no row), inside the limits of the schema
//! (`CACHE_SCHEMA.md`), and not evicted at this capacity. `store --dry` writes no row and says for each entry why it would go or stay.
//! Eviction: over 90 percent of `max_bytes` the entries of least value go until 80 percent are left; the value of an entry is the time a
//! hit saves (compile time minus the calculated time of a hit) for each STORED byte, times the number of Cargo.lock files given to
//! `store --lockfile` that name the crate version plus its hits of the last 90 days (counted by the Worker for each entry key and day in
//! a second Turso database and read with `evict --hits-url` and `--hits-token`; without them, or when they cannot be read, one
//! line says so and the lock files alone count); a tie goes to the oldest. What is evicted is written to `evicted` with the capacity
//! epoch and is not sent again until `set-capacity` raises the capacity (and with it the epoch).
//! A file is cut into parts of at most 1 MiB and each part is stored zstd (level 9) when that is shorter, else as it is, with its encoding
//! and its plain size in its row. The id of a file and the signature of an entry are over the plain bytes. Capacity counts stored bytes.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    io::{BufRead, Read},
    path::{Path, PathBuf},
};

use azlin_secrets::Zeroizing;
use azul_crypto::sig::VerifyKeys;
use serde_json::{json, Value};

use crate::{
    cache::{self, blob_matches, CacheStore, Entry, LocalStore, MOST_ENTRY_BYTES, MOST_OUTPUTS, POOL_SCOPE},
    cache_db::{Arg, Cell, Db, Stmt, MOST_STATEMENTS},
    cache_encoding, cache_help, cache_hits, cache_meta, cache_trust,
    cache_trust::Pool,
    rustc_cache::cache_dir_in,
    say,
    textfmt::size,
};

/// The schema as the repository holds it; `init-schema` runs this text.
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
/// While entries are sent the size of the database is written after this many.
const RECORD_USED_EVERY: usize = 50;
/// Keys in a file for `remove-entries`.
const MOST_REMOVE_KEYS: usize = 2000;
/// Cargo.lock files named with `store --lockfile`.
const MOST_LOCKFILES: usize = 64;
/// Statements are sent together until their texts add up to this.
const FLUSH_BYTES: usize = 2 << 20;
/// Lines the plan shows without `--json`.
const MOST_PLAN_LINES: usize = 200;
/// The longest token (a Turso token is a few hundred bytes).
const MOST_TOKEN_BYTES: usize = 4096;

/// What a run does: one command, one effect.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verb {
    InitSchema,
    InitHits,
    SetCapacity,
    SetPoolList,
    Store,
    Evict,
    RemoveEntries,
}

impl Verb {
    #[cfg(test)]
    pub const ALL: [Verb; 7] = [Verb::InitSchema, Verb::InitHits, Verb::SetCapacity, Verb::SetPoolList, Verb::Store, Verb::Evict, Verb::RemoveEntries];

    pub fn word(self) -> &'static str {
        match self {
            Verb::InitSchema => "init-schema",
            Verb::InitHits => "init-hits-db",
            Verb::SetCapacity => "set-capacity",
            Verb::SetPoolList => "set-pool-list",
            Verb::Store => "store",
            Verb::Evict => "evict",
            Verb::RemoveEntries => "remove-entries",
        }
    }

    #[cfg(test)]
    pub fn of(word: &str) -> Option<Verb> {
        Verb::ALL.into_iter().find(|v| v.word() == word)
    }
}

#[derive(Default)]
struct Options {
    /// The cache database: its address and the token (`-` until it is read from standard input).
    url: Option<String>,
    token: Option<Zeroizing<String>>,
    from: Option<PathBuf>,
    dry: bool,
    max_file_bytes: Option<u64>,
    /// The counter database (hits per entry key and day) of `evict`: its address and its token.
    hits_url: Option<String>,
    hits_token: Option<Zeroizing<String>>,
    /// `remove-entries`: the entries of `--signer` inserted on `--day`, or those named in `--keys-file`.
    signer: Option<String>,
    day: Option<String>,
    keys_file: Option<PathBuf>,
    quorum: Option<usize>,
    /// `set-capacity`: the ecosystem whose ceiling is set (the whole capacity when the flag is absent).
    ecosystem: Option<String>,
    /// The words that are no flag: BYTES of `set-capacity`, FILE of `set-pool-list`.
    words: Vec<String>,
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

/// The arguments of a command checked and read, with no file opened and no request made (the help runs its examples through it).
#[cfg(test)]
pub fn parse_only(verb: Verb, args: &[String]) -> Result<(), String> {
    parse(verb, args).map(|_| ())
}

/// The arguments of one command. `cache_help::validate` has the say on which flags it has (one table for the help and for this), so a
/// flag of another command, or one that was retired, is an error that names the command to use.
fn parse(verb: Verb, args: &[String]) -> Result<Options, String> {
    cache_help::validate(verb.word(), args)?;
    let mut o = Options::default();
    let mut at = 0;
    while at < args.len() {
        let name = args[at].as_str();
        match name {
            "--url" => o.url = Some(value_of(args, &mut at, name)?.to_string()),
            "--token" => o.token = Some(Zeroizing::new(value_of(args, &mut at, name)?.to_string())),
            "--from" => o.from = Some(PathBuf::from(value_of(args, &mut at, name)?)),
            "--dry" => o.dry = true,
            "--json" => o.json = true,
            "--max-file-bytes" => {
                let bytes: u64 = number(value_of(args, &mut at, name)?, name)?;
                if bytes == 0 || bytes > MOST_FILE_BYTES {
                    return Err(format!("--max-file-bytes {bytes}: from 1 to {MOST_FILE_BYTES} (a reader refuses a file over that)"));
                }
                o.max_file_bytes = Some(bytes);
            }
            "--hits-url" => o.hits_url = Some(value_of(args, &mut at, name)?.to_string()),
            "--hits-token" => o.hits_token = Some(Zeroizing::new(value_of(args, &mut at, name)?.to_string())),
            "--signer" => o.signer = Some(value_of(args, &mut at, name)?.to_string()),
            "--day" => o.day = Some(value_of(args, &mut at, name)?.to_string()),
            "--keys-file" => o.keys_file = Some(PathBuf::from(value_of(args, &mut at, name)?)),
            "--quorum" => o.quorum = Some(number(value_of(args, &mut at, name)?, name)?),
            "--ecosystem" => {
                let name_of = value_of(args, &mut at, name)?;
                if !cache::valid_ecosystem(name_of) {
                    return Err(format!("--ecosystem {name_of:?} is no name: a lower case letter, then at most 15 lower case letters and digits"));
                }
                o.ecosystem = Some(name_of.to_string());
            }
            "--least-verified" => o.least_verified = Some(number(value_of(args, &mut at, name)?, name)?),
            "--lockfile" => {
                if o.lockfiles.len() >= MOST_LOCKFILES {
                    return Err(format!("more than {MOST_LOCKFILES} --lockfile"));
                }
                o.lockfiles.push(PathBuf::from(value_of(args, &mut at, name)?));
            }
            other if !other.starts_with("--") => o.words.push(other.to_string()),
            other => return Err(format!("{other}: not a flag of azci cache {}", verb.word())),
        }
        at += 1;
    }
    if verb == Verb::Store {
        if let Some(word) = o.signer.as_deref() {
            if !matches!(word, "self" | "pool") {
                return Err(format!("--signer {word}: self (the key of this machine, the default) or pool (any key of the pool list)"));
            }
        }
    }
    Ok(o)
}

/// The note that a token on the command line gets: the process list and the shell history show it, and `flag -` reads it from standard input.
pub fn literal_token_note(flag: &str) -> String {
    format!("AzCI: {flag} TOKEN on the command line is shown by the process list and kept by the shell history; {flag} - reads the token from standard input")
}

/// The token of a command: the text after `--token` as it is, or, when that is `-`, the next line of standard input. With `--token -` and
/// `--hits-token -` both, the first line is the token of the cache database and the second the token of the counter database. A token
/// that is read this way stays out of the process list and the shell history. The notes returned name each flag that carried the token itself.
fn resolve_tokens(o: &mut Options, next_line: &mut dyn FnMut() -> Option<String>) -> Result<Vec<String>, String> {
    let mut notes = Vec::new();
    for (token, flag) in [(&mut o.token, "--token"), (&mut o.hits_token, "--hits-token")] {
        let Some(given) = token.as_ref() else { continue };
        let text = if given.as_str() == "-" {
            Zeroizing::new(next_line().ok_or_else(|| format!("{flag} - reads one line of standard input, and there is none"))?)
        } else {
            notes.push(literal_token_note(flag));
            given.clone()
        };
        let text = Zeroizing::new(text.trim().to_string());
        if text.is_empty() {
            return Err(format!("{flag}: the token is empty"));
        }
        if text.len() > MOST_TOKEN_BYTES {
            return Err(format!("{flag}: more than {MOST_TOKEN_BYTES} bytes, a token is shorter"));
        }
        *token = Some(text);
    }
    Ok(notes)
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
    /// The (signer, key) pairs the database holds an entry for.
    there: HashSet<(String, String)>,
    /// The (signer, key) pairs evicted at the capacity epoch in force.
    evicted: HashSet<(String, String)>,
}

struct Context<'a> {
    me: Option<&'a Me>,
    pool: Option<&'a Pool>,
    least_verified: u32,
    /// The longest file, in plain bytes, an entry may hold to be sent (`MOST_FILE_BYTES` or what `--max-file-bytes` lowered it to).
    max_file_bytes: u64,
    known: &'a Known,
    /// `--signer pool`: an entry signed by any key of the pool list is judged here; otherwise only the key of this machine.
    pool_signers: bool,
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
                "the file {} of {} {} is {} plain bytes ({:.1} MiB), at most {max_file_bytes} for one file{named}",
                output.name,
                entry.crate_name,
                entry.version,
                output.size,
                output.size as f64 / 1_048_576.0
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
    if ctx.pool_signers {
        let Some(pool) = ctx.pool else {
            return Outcome::Refuse("the pool list of the database is not at hand, so the signer cannot be judged".to_string());
        };
        let Some(keys) = pool.key(&signer.key_id) else {
            return Outcome::Refuse(format!("signed by the key {}, which is not in the pool list (serial {}), so readers would refuse it", signer.key_id, pool.epoch));
        };
        if let Err(why) = cache_trust::check_signature(entry, &entry.key, keys) {
            return Outcome::Refuse(format!("the signature of the key {} is no good: {why}", signer.key_id));
        }
    } else {
        let Some(me) = ctx.me else {
            return Outcome::Skip("this machine has no signing key (azci cache pool-key --create makes one)".to_string());
        };
        if signer.key_id != me.key_id {
            return Outcome::Skip(format!("signed by the key {}, not by the key of this machine ({}); --signer pool sends the entries of every key of the pool list", signer.key_id, me.key_id));
        }
        if let Err(why) = cache_trust::check_signature(entry, &entry.key, &me.keys) {
            return Outcome::Skip(format!("the signature is no good: {why}"));
        }
        if let Some(pool) = ctx.pool {
            if pool.key(&me.key_id).is_none() {
                return Outcome::Skip(format!("the key of this machine ({}) is not in the pool list, so readers would refuse it", me.key_id));
            }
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
    let pair = (signer.key_id.clone(), entry.key.clone());
    if ctx.known.there.contains(&pair) {
        return Outcome::There;
    }
    if ctx.known.evicted.contains(&pair) {
        return Outcome::Refuse("evicted at this capacity; it is sent again when azci cache set-capacity raises the capacity".to_string());
    }
    Outcome::Send
}

/// One entry of the plan.
#[derive(Debug, Clone)]
struct Line {
    key: String,
    /// The id of the key that signed the entry (empty without a signature).
    signer: String,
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

/// The bytes the database holds for the cache as one SQL expression: files as they are stored (zstd per part), entries, rows, pool lists.
const USED_SQL: &str = "(SELECT COALESCE(SUM(stored), 0) FROM blob_files) + (SELECT COALESCE(SUM(LENGTH(doc)), 0) FROM entries) \
         + (SELECT COALESCE(SUM(LENGTH(line)), 0) FROM meta_rows) + (SELECT COALESCE(SUM(LENGTH(text) + LENGTH(sig)), 0) FROM pool_lists)";

/// The bytes the database holds for the cache, summed from the tables.
fn used_bytes(sender: &mut Sender) -> Result<u64, String> {
    let rows = sender.ask(&format!("SELECT {USED_SQL}"), vec![])?;
    Ok(rows.first().and_then(|r| r.first()).map_or(0, |c| c.int().max(0) as u64))
}

/// Writes `used_bytes` as the tables hold it now, whatever an earlier run (one that was stopped, say) left: the sum is read from the
/// tables, no run adds to what it found.
fn record_used(sender: &mut Sender) -> Result<u64, String> {
    let used = used_bytes(sender)?;
    set_setting(sender, "used_bytes", &used.to_string())?;
    sender.flush()?;
    Ok(used)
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
    let Some(path) = cache_trust::sign_key_path(get) else { return Ok(None) };
    Ok(cache_trust::load_signing(&path)?.map(|s| Me { key_id: s.key_id().to_string(), keys: s.verify_keys() }))
}

/// One row of the entries table, as eviction reads it.
#[derive(Clone, Debug)]
struct Stored {
    key: String,
    signer: String,
    ecosystem: String,
    crate_name: String,
    version: String,
    compile_ms: u64,
    hit_ms: u64,
    bytes: u64,
    refs: u64,
    /// The hits of the last 90 days that the Worker counted (0 when they are not read).
    hits: u64,
    inserted_at: u64,
    doc_bytes: u64,
}

impl Stored {
    /// What the saved time for each byte is multiplied with: the lock files that name the crate and the hits.
    fn weight(&self) -> u64 {
        self.refs.saturating_add(self.hits)
    }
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
    order.sort_by_key(|&i| (value_of_entry(rows[i].compile_ms, rows[i].hit_ms, rows[i].bytes, rows[i].weight()), rows[i].inserted_at, rows[i].key.clone()));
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
        plan.cutoff = plan.cutoff.max(value_of_entry(row.compile_ms, row.hit_ms, row.bytes, row.weight()));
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

/// `azci cache init-schema|init-hits-db|set-capacity|set-pool-list|store|evict|remove-entries`.
pub fn command(verb: Verb, args: &[String]) -> Result<u8, String> {
    let env = crate::environment::variables();
    let get = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let release = cache_trust::release_key().ok();
    let stdin = std::io::stdin();
    let mut next_line = || {
        let mut line = String::new();
        match stdin.lock().take(MOST_TOKEN_BYTES as u64 + 2).read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line),
        }
    };
    run(verb, args, &get, &mut |line| say(line), release.as_ref(), &mut next_line)
}

/// The pool list in `path` with its signature, when the release key of this build signed it.
fn pool_at(path: &Path, release: Option<&VerifyKeys>) -> Option<Pool> {
    let release = release?;
    let text = fs::read(path).ok()?;
    let signature = fs::read(cache_trust::signature_path(path)).ok()?;
    cache_trust::verify_pool_list(&text, &signature, release, 0).ok()
}

fn run(verb: Verb, args: &[String], get: &dyn Fn(&str) -> Option<String>, out: Out, release: Option<&VerifyKeys>, stdin: &mut dyn FnMut() -> Option<String>) -> Result<u8, String> {
    let mut o = parse(verb, args)?;
    for note in resolve_tokens(&mut o, stdin)? {
        eprintln!("{note}");
    }
    let (url, token) = (o.url.clone(), o.token.clone());
    // a dry run of a command that writes needs no database: it says what it would do
    let writes_alone = matches!(verb, Verb::InitSchema | Verb::InitHits | Verb::SetCapacity | Verb::SetPoolList | Verb::Store);
    let db = match (&url, &token) {
        (Some(url), Some(token)) => Some(Db::new(url, token)?),
        _ if o.dry && writes_alone => None,
        (Some(_), None) => return Err("no token: --token TOKEN (the read-write one for a command that writes; --token - reads it from standard input)".to_string()),
        (None, _) => return Err("no address of the database: --url URL".to_string()),
    };
    if o.dry && db.is_none() {
        out("dry run without the database: the entries are not compared with what it holds");
    }
    let mut sender = Sender::new(db.as_ref());
    let now = crate::clock::now_s();
    if matches!(verb, Verb::InitSchema | Verb::InitHits) {
        return init_tables(verb, &mut sender, &o, out);
    }
    let mut settings_map = if sender.db.is_some() {
        settings(&mut sender).map_err(|why| if why.contains("no such table") { format!("{why} (azci cache init-schema makes the tables)") } else { why })?
    } else {
        BTreeMap::new()
    };
    match verb {
        Verb::SetCapacity => set_capacity(&mut sender, &o, &mut settings_map, out),
        Verb::SetPoolList => set_pool_list(&mut sender, &o, release, now, out),
        Verb::Evict => evict(&mut sender, &o, &settings_map, now, out),
        Verb::RemoveEntries => remove_entries(&mut sender, &o, &settings_map, now, out),
        Verb::Store => store(&mut sender, &o, &settings_map, get, release, now, out),
        Verb::InitSchema | Verb::InitHits => unreachable!("the tables are made above"),
    }
}

/// The line that ends a command that changed settings: the size of the database as the tables hold it, then the request count.
fn end_of_settings(sender: &mut Sender, dry: bool, out: Out) -> Result<u8, String> {
    if !dry && sender.db.is_some() {
        record_used(sender)?;
    }
    if sender.db.is_some() {
        out(&sender.line());
    }
    Ok(0)
}

/// `init-schema` and `init-hits-db`: the tables are made and that is all. No entry is read from the cache folder and none is sent, in any
/// state of that folder (the flag that did both was the first incident).
fn init_tables(verb: Verb, sender: &mut Sender, o: &Options, out: Out) -> Result<u8, String> {
    let (what, text) = if verb == Verb::InitHits { ("counter schema", cache_hits::SCHEMA) } else { ("schema", SCHEMA) };
    let statements = schema_statements(text);
    // a database of before the ecosystems has no column `ecosystem`: it is added to the tables that hold one, once (SQLite has no
    // ADD COLUMN IF NOT EXISTS), and every row that is there reads `rust` without a copy
    let added = if verb == Verb::InitSchema && sender.db.is_some() { tables_without_ecosystem(sender)? } else { Vec::new() };
    if o.dry {
        out(&format!("{what}: {} statements would run", statements.len()));
        for table in &added {
            out(&format!("{what}: the column ecosystem would be added to {table}"));
        }
        return Ok(0);
    }
    let count = statements.len();
    for table in &added {
        sender.push(Stmt::new(&format!("ALTER TABLE {table} ADD COLUMN ecosystem TEXT NOT NULL DEFAULT 'rust'"), vec![]))?;
    }
    for text in statements {
        sender.push(Stmt::new(&text, vec![]))?;
    }
    sender.flush()?;
    for table in &added {
        out(&format!("{what}: the column ecosystem is added to {table}; its rows read rust"));
    }
    out(&format!("{what}: {count} statements run"));
    if verb == Verb::InitSchema {
        record_used(sender)?;
    }
    out(&sender.line());
    Ok(0)
}

/// The tables of an older database that lack the column `ecosystem` (a table that is not there is made with it by the schema).
fn tables_without_ecosystem(sender: &mut Sender) -> Result<Vec<&'static str>, String> {
    let mut missing = Vec::new();
    for table in ["entries", "evicted"] {
        let columns = sender.ask(&format!("PRAGMA table_info({table})"), vec![])?;
        if !columns.is_empty() && !columns.iter().any(|row| row[1].text() == "ecosystem") {
            missing.push(table);
        }
    }
    Ok(missing)
}

/// `set-capacity BYTES`, and with `--ecosystem NAME` the ceiling of that ecosystem: the setting `max_bytes.<ecosystem>`.
fn set_capacity(sender: &mut Sender, o: &Options, settings_map: &mut BTreeMap<String, String>, out: Out) -> Result<u8, String> {
    let bytes: u64 = number(&o.words[0], "BYTES")?;
    if bytes == 0 {
        return Err("BYTES 0: a capacity is at least one byte (a database with no capacity set evicts no entry)".to_string());
    }
    let (name, label) = match &o.ecosystem {
        Some(eco) => (format!("max_bytes.{eco}"), format!("capacity of {eco}")),
        None => ("max_bytes".to_string(), "capacity".to_string()),
    };
    let old = setting_number(settings_map, &name);
    out(&format!("{label}: {old} -> {bytes} bytes"));
    if !o.dry {
        set_setting(sender, &name, &bytes.to_string())?;
        if old > 0 && bytes > old {
            let epoch = setting_number(settings_map, "capacity_epoch").max(1) + 1;
            set_setting(sender, "capacity_epoch", &epoch.to_string())?;
            out(&format!("capacity epoch {epoch}: entries evicted before are sent again"));
        }
    }
    end_of_settings(sender, o.dry, out)
}

/// `set-pool-list FILE [--quorum N]`.
fn set_pool_list(sender: &mut Sender, o: &Options, release: Option<&VerifyKeys>, now: u64, out: Out) -> Result<u8, String> {
    if let Some(quorum) = o.quorum {
        if !(1..=cache_trust::MOST_QUORUM).contains(&quorum) {
            return Err(format!("--quorum is 1 to {}", cache_trust::MOST_QUORUM));
        }
        out(&format!("quorum: {quorum}"));
        if !o.dry {
            set_setting(sender, "quorum", &quorum.to_string())?;
        }
    }
    send_pool_list(sender, Path::new(&o.words[0]), release, o.dry, now, out)?;
    end_of_settings(sender, o.dry, out)
}

/// `evict`: the entries of least value go when the database is over 90 percent of its capacity.
fn evict(sender: &mut Sender, o: &Options, settings_map: &BTreeMap<String, String>, now: u64, out: Out) -> Result<u8, String> {
    let hits = read_hit_counts(o, now, out);
    eviction(sender, settings_map, &hits, o.dry, now, out)?;
    end_of_settings(sender, o.dry, out)
}

/// The newest pool list of the database, checked with the release key of this build; the list file of this machine when there is no database.
fn live_pool(sender: &mut Sender, release: Option<&VerifyKeys>, local: &Path, out: Out) -> Result<Option<Pool>, String> {
    let Some(release) = release else {
        return Err("--signer pool judges the signers by the pool list, and this build has no release key to check it with".to_string());
    };
    if sender.db.is_none() {
        return Ok(pool_at(local, Some(release)));
    }
    let rows = sender.ask("SELECT serial, text, sig FROM pool_lists ORDER BY serial DESC LIMIT 1", vec![])?;
    let Some(row) = rows.first() else {
        return Err("--signer pool: the database holds no pool list (azci cache set-pool-list stores one)".to_string());
    };
    let signature = azul_crypto::vectors::decode_hex(&row[2].text()).ok_or("the signature of the pool list in the database is no hex")?;
    let pool = cache_trust::verify_pool_list(row[1].text().as_bytes(), &signature, release, 0)?;
    out(&format!("pool list of the database: serial {}, {} signers, signed by the release key", pool.epoch, pool.ids().len()));
    Ok(Some(pool))
}

/// `store`: the only command that sends entries.
fn store(sender: &mut Sender, o: &Options, settings_map: &BTreeMap<String, String>, get: &dyn Fn(&str) -> Option<String>, release: Option<&VerifyKeys>, now: u64, out: Out) -> Result<u8, String> {
    let dir = match &o.from {
        Some(dir) => dir.clone(),
        None => cache_dir_in(get)?,
    };
    // what this machine holds and what the database says about it
    let local = LocalStore::open(&dir, u64::MAX / 2)?;
    let me = me_of(get)?;
    let pool_path = get("AZCI_CACHE_POOL_LIST").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| cache_trust::default_pool_path(&dir));
    let pool_signers = o.signer.as_deref() == Some("pool");
    let pool = if pool_signers { live_pool(sender, release, &pool_path, out)? } else { pool_at(&pool_path, release) };
    if pool.is_none() {
        out("pool list: none was read here; entries are sent, and readers refuse them until the pool list names this machine's key");
    }
    let mut known = Known::default();
    let mut ids: Vec<String> = Vec::new();
    if pool_signers {
        if let Some(pool) = &pool {
            ids = pool.ids();
        }
    } else if let Some(me) = &me {
        ids.push(me.key_id.clone());
    }
    if sender.db.is_some() {
        let epoch = setting_number(settings_map, "capacity_epoch").max(1);
        for id in &ids {
            for row in sender.ask("SELECT key FROM entries WHERE namespace = 'pool' AND signer = ?1", vec![Arg::text(id)])? {
                known.there.insert((id.clone(), row[0].text()));
            }
            for row in sender.ask("SELECT key FROM evicted WHERE namespace = 'pool' AND signer = ?1 AND capacity_epoch = ?2", vec![Arg::text(id), Arg::Int(epoch as i64)])? {
                known.evicted.insert((id.clone(), row[0].text()));
            }
        }
    }
    let ctx = Context { me: me.as_ref(), pool: pool.as_ref(), least_verified: o.least_verified.unwrap_or(1), max_file_bytes: o.max_file_bytes.unwrap_or(MOST_FILE_BYTES), known: &known, pool_signers };
    let locks = lock_counts(&o.lockfiles)?;
    let mut entries = local.read_entries();
    entries.sort_by(|a, b| (&a.crate_name, &a.version, &a.key).cmp(&(&b.crate_name, &b.version, &b.key)));
    let mut plan: Vec<(Line, Entry)> = Vec::new();
    for entry in entries {
        let outcome = decide(&entry, &ctx);
        let bytes = entry.outputs.iter().map(|o| o.size).sum::<u64>();
        plan.push((Line { key: entry.key.clone(), signer: entry.signer.as_ref().map(|s| s.key_id.clone()).unwrap_or_default(), name: names_of(&entry), files: entry.outputs.len(), bytes, stored: None, outcome }, entry));
    }

    // the files of what is sent are read now, so that a file that is gone here is a skip and not a half upload
    for (line, entry) in &mut plan {
        if line.outcome != Outcome::Send {
            continue;
        }
        let mut stored = 0u64;
        for output in &entry.outputs {
            let read = if pool_signers { local.raw_blob(&output.blob) } else { local.blob(&output.blob) };
            match read {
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
                Ok(Some(_)) if pool_signers => {
                    line.outcome = Outcome::Refuse(format!("the file {} does not match its hash {}", output.name, output.blob));
                    break;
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
    show_plan(&plan, o, out);
    let count_of = |wanted: fn(&Outcome) -> bool| plan.iter().filter(|(l, _)| wanted(&l.outcome)).count();
    let send_bytes: u64 = plan.iter().filter(|(l, _)| l.outcome == Outcome::Send).map(|(l, _)| l.bytes).sum();
    let send_stored: u64 = plan.iter().filter(|(l, _)| l.outcome == Outcome::Send).filter_map(|(l, _)| l.stored).sum();
    let rows = meta_rows_of(&cache_meta::MetaLog::open(&dir, POOL_SCOPE), now);
    if o.dry {
        out(&format!(
            "dry run: {} entries ({} plain, {} stored) would be sent, {} are there, {} are skipped, {} refused; {} measurement rows would be sent; no request wrote anything",
            count_of(|o| *o == Outcome::Send),
            size(send_bytes),
            size(send_stored),
            count_of(|o| *o == Outcome::There),
            count_of(|o| matches!(o, Outcome::Skip(_))),
            count_of(|o| matches!(o, Outcome::Refuse(_))),
            rows.len()
        ));
        let (held, capacity) = (setting_number(settings_map, "used_bytes"), setting_number(settings_map, "max_bytes"));
        out(&format!(
            "capacity counts stored bytes: the database held {} stored at the last run of cache store (capacity {}); this plan adds {} stored ({} plain)",
            size(held),
            if capacity == 0 { "not set".to_string() } else { size(capacity) },
            size(send_stored),
            size(send_bytes)
        ));
        if sender.db.is_some() {
            out(&sender.line());
        }
        return Ok(0);
    }

    let mut sent_count = 0usize;
    let (mut sent_plain, mut sent_stored) = (0u64, 0u64);
    for (_, entry) in plan.iter().filter(|(l, _)| l.outcome == Outcome::Send) {
        let sent = send_entry(sender, &local, entry, &locks, now)?;
        sent_plain += sent.plain;
        sent_stored += sent.stored;
        sent_count += 1;
        // a run that is stopped half way leaves the size of what it wrote, not the one of its start
        if sent_count % RECORD_USED_EVERY == 0 {
            record_used(sender)?;
        }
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
    out(&format!("sent {sent_count} entries ({} plain, {} stored; zstd per part) and {} measurement rows", size(sent_plain), size(sent_stored), rows.len()));

    // the size, for the fill the Worker reports, and the line over 80 percent
    let used = record_used(sender)?;
    let max = setting_number(settings_map, "max_bytes");
    if max > 0 {
        let percent = used * 100 / max;
        out(&format!("the database holds {} of {} ({percent} percent)", size(used), size(max)));
        if percent > WARN_PERCENT {
            eprintln!("AzCI: cache store: the database is {percent} percent full; azci cache evict takes out the entries of least value");
        }
    } else {
        out(&format!("the database holds {} (no capacity is set: azci cache set-capacity BYTES)", size(used)));
    }
    write_report(&dir, &plan, now, Totals { sent: sent_count, plain: sent_plain, stored: sent_stored, used, max })?;
    out(&sender.line());
    Ok(0)
}

fn show_plan(plan: &[(Line, Entry)], o: &Options, out: Out) {
    if o.json {
        let list: Vec<Value> = plan
            .iter()
            .map(|(l, _)| json!({ "key": l.key, "signer": l.signer, "entry": l.name, "action": l.word(), "files": l.files, "bytes": l.bytes, "stored": l.stored, "reason": l.reason() }))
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
            Some(stored) => format!("{} plain, {} stored", size(line.bytes), size(stored)),
            None => size(line.bytes),
        };
        let by = if o.signer.as_deref() == Some("pool") { format!(" signed by {}", line.signer.chars().take(8).collect::<String>()) } else { String::new() };
        out(&format!("  {:7} {} ({} files, {sizes}){by}{why}", line.word(), line.name, line.files));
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
        Some(max) if max > 0 => format!(" of {} ({} percent)", size(max), used * 100 / max),
        _ => String::new(),
    };
    Some(format!(
        "last cache store: {entries} entries sent, {} plain stored as {}; the database holds {} stored bytes{capacity} (the capacity counts stored bytes)",
        size(plain),
        size(stored),
        size(used)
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
    crate::private::make_folder(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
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
        "INSERT OR REPLACE INTO entries (namespace, key, signer, doc, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at, ecosystem) \
         VALUES ('pool', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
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
            Arg::text(&entry.ecosystem),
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

/// The hits of each entry key as far as they could be read.
#[derive(Default)]
struct HitCounts {
    counts: Option<HashMap<String, u64>>,
}

impl HitCounts {
    fn of(&self, key: &str) -> u64 {
        self.counts.as_ref().and_then(|c| c.get(key)).copied().unwrap_or(0)
    }
}

/// Reads the hit counts for an eviction, or says in one line why the entries are ranked by the saved time and the lock files alone.
fn read_hit_counts(o: &Options, now: u64, out: Out) -> HitCounts {
    let read = || -> Result<HashMap<String, u64>, String> {
        let (Some(url), Some(token)) = (&o.hits_url, &o.hits_token) else {
            return Err("--hits-url and --hits-token name the counter database and its token".to_string());
        };
        cache_hits::read(&Db::new(url, token)?, now)
    };
    match read() {
        Ok(counts) => {
            out(&format!("hit counts: {} entries asked for in the last {} days (counted by the Worker for each entry key and day)", counts.len(), cache_hits::DAYS));
            HitCounts { counts: Some(counts) }
        }
        Err(why) => {
            out(&format!("hit counts are not read ({why}): the entries are ranked by the saved time for each stored byte and the lock files alone"));
            HitCounts::default()
        }
    }
}

/// The UTC day `YYYY-MM-DD` as the second its day begins.
fn day_start(day: &str) -> Result<u64, String> {
    let bad = || format!("--day {day}: the form is YYYY-MM-DD");
    let parts: Vec<&str> = day.split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
        return Err(bad());
    }
    let (y, m, d): (i64, i64, i64) = (parts[0].parse().map_err(|_| bad())?, parts[1].parse().map_err(|_| bad())?, parts[2].parse().map_err(|_| bad())?);
    if !(1970..=2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return Err(bad());
    }
    // the days since 1970-01-01 of a calendar day (proleptic Gregorian)
    let year = if m <= 2 { y - 1 } else { y };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let start = ((era * 146_097 + day_of_era - 719_468) * 86_400) as u64;
    if cache_meta::day_of(start) != day {
        return Err(bad());
    }
    Ok(start)
}

/// The where clause of `remove-entries` (over the table `entries`), its parameters, and a few words for the reason written to `evicted`:
/// the entries of `--signer` inserted on `--day`, and/or the keys of `--keys-file`. Never every entry.
fn remove_selector(o: &Options) -> Result<(String, Vec<Arg>, String), String> {
    let mut clause = "namespace = 'pool'".to_string();
    let mut args: Vec<Arg> = Vec::new();
    let mut what: Vec<String> = Vec::new();
    match (&o.signer, &o.day) {
        (Some(signer), Some(day)) => {
            if signer.is_empty() || signer.len() > 64 || !signer.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("--signer {signer}: the id of a signing key is hexadecimal digits"));
            }
            let start = day_start(day)?;
            args.push(Arg::text(signer));
            clause.push_str(&format!(" AND signer = ?{}", args.len()));
            args.push(Arg::Int(start as i64));
            args.push(Arg::Int((start + 86_400) as i64));
            clause.push_str(&format!(" AND inserted_at >= ?{} AND inserted_at < ?{}", args.len() - 1, args.len()));
            what.push(format!("signer {signer}, day {day}"));
        }
        (None, None) => {}
        _ => return Err("--signer and --day go together: the entries of that signer that were inserted on that day".to_string()),
    }
    if let Some(path) = &o.keys_file {
        let text = fs::read_to_string(path).map_err(|e| format!("keys file {}: {e}", path.display()))?;
        let mut keys: BTreeSet<String> = BTreeSet::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if !cache::valid_id(line) {
                return Err(format!("keys file {}: \"{line}\" is no key of an entry", path.display()));
            }
            keys.insert(line.to_string());
        }
        if keys.is_empty() || keys.len() > MOST_REMOVE_KEYS {
            return Err(format!("keys file {}: {} keys, from 1 to {MOST_REMOVE_KEYS}", path.display(), keys.len()));
        }
        let mut marks = Vec::new();
        for key in &keys {
            args.push(Arg::text(key));
            marks.push(format!("?{}", args.len()));
        }
        clause.push_str(&format!(" AND key IN ({})", marks.join(", ")));
        what.push(format!("{} keys of a file", keys.len()));
    }
    if what.is_empty() {
        return Err("remove-entries names what to take out: --signer with --day, or --keys-file (never every entry)".to_string());
    }
    Ok((clause, args, what.join(", ")))
}

/// `remove-entries`: takes entries out of the cache database. Each goes to `evicted` (it is not sent again at this capacity), its rows of
/// `entry_blobs` and `entries` go, and the files that no entry names any more go with it (those that a kept entry names stay); files
/// that no entry names at all (a run that was stopped leaves some) are taken out too. The size of the database is written in the same
/// batch, between BEGIN and COMMIT. `--dry` lists what would go and writes no row.
fn remove_entries(sender: &mut Sender, o: &Options, settings_map: &BTreeMap<String, String>, now: u64, out: Out) -> Result<u8, String> {
    let (clause, args, what) = remove_selector(o)?;
    let rows = sender.ask(&format!("SELECT key, signer, crate, version, bytes, inserted_at FROM entries WHERE {clause} ORDER BY inserted_at, key"), args.clone())?;
    let named = format!("SELECT namespace, key, signer FROM entries WHERE {clause}");
    let gone = sender.ask(
        &format!(
            "SELECT COUNT(*), COALESCE(SUM(stored), 0) FROM blob_files WHERE id IN (SELECT blob FROM entry_blobs WHERE (namespace, key, signer) IN ({named})) \
             AND id NOT IN (SELECT blob FROM entry_blobs WHERE (namespace, key, signer) NOT IN ({named}))"
        ),
        args.clone(),
    )?;
    let stay = sender.ask(
        &format!(
            "SELECT COUNT(*) FROM blob_files WHERE id IN (SELECT blob FROM entry_blobs WHERE (namespace, key, signer) IN ({named})) \
             AND id IN (SELECT blob FROM entry_blobs WHERE (namespace, key, signer) NOT IN ({named}))"
        ),
        args.clone(),
    )?;
    let loose = sender.ask("SELECT COUNT(*), COALESCE(SUM(stored), 0) FROM blob_files WHERE id NOT IN (SELECT blob FROM entry_blobs)", vec![])?;
    let (entry_bytes, doc_rows): (u64, usize) = (rows.iter().map(|r| r[4].int().max(0) as u64).sum(), rows.len());
    let cell = |answer: &Vec<Vec<Cell>>, at: usize| answer.first().and_then(|r| r.get(at)).map_or(0, |c| c.int().max(0) as u64);
    let (gone_files, gone_bytes, stay_files) = (cell(&gone, 0), cell(&gone, 1), cell(&stay, 0));
    let (loose_files, loose_bytes) = (cell(&loose, 0), cell(&loose, 1));
    let before_setting = setting_number(settings_map, "used_bytes");
    let before_tables = used_bytes(sender)?;
    out(&format!(
        "remove ({what}): {doc_rows} entries ({} stored with their files), {gone_files} files that no other entry names ({}) go with them, {stay_files} files stay because a kept entry names them; {loose_files} loose files that no entry names ({}) {} too",
        size(entry_bytes),
        size(gone_bytes),
        size(loose_bytes),
        if o.dry { "would go" } else { "go" }
    ));
    for r in rows.iter().take(MOST_PLAN_LINES) {
        out(&format!("  remove  {} {} (key {}, signer {}, inserted {}, {})", r[2].text(), r[3].text(), r[0].text().chars().take(16).collect::<String>(), r[1].text().chars().take(8).collect::<String>(), cache_meta::day_of(r[5].int().max(0) as u64), size(r[4].int().max(0) as u64)));
    }
    if rows.len() > MOST_PLAN_LINES {
        out(&format!("  and {} more", rows.len() - MOST_PLAN_LINES));
    }
    if o.dry {
        out(&format!("dry run: no row is written; the size of the database is {} by the tables ({} by its setting)", size(before_tables), size(before_setting)));
        out(&sender.line());
        return Ok(0);
    }
    if rows.is_empty() && loose_files == 0 {
        out("no entry matches and no file is loose: no row is removed");
        out(&sender.line());
        return Ok(0);
    }
    let epoch = setting_number(settings_map, "capacity_epoch").max(1);
    let first = args.len();
    let mut with_reason = args.clone();
    with_reason.extend([Arg::Int(now as i64), Arg::text(&format!("removed with cache remove-entries ({what})")), Arg::Int(epoch as i64)]);
    sender.push(Stmt::new("BEGIN", vec![]))?;
    sender.push(Stmt::new(
        &format!(
            "INSERT OR REPLACE INTO evicted (namespace, key, signer, crate, version, bytes, hits, saved_ms, evicted_at, reason, capacity_epoch, ecosystem) \
             SELECT namespace, key, signer, crate, version, bytes, 0, 0, ?{}, ?{}, ?{}, ecosystem FROM entries WHERE {clause}",
            first + 1,
            first + 2,
            first + 3
        ),
        with_reason,
    ))?;
    sender.push(Stmt::new(&format!("DELETE FROM entry_blobs WHERE (namespace, key, signer) IN ({named})"), args.clone()))?;
    sender.push(Stmt::new(&format!("DELETE FROM entries WHERE {clause}"), args))?;
    sender.push(Stmt::new("DELETE FROM blob_chunks WHERE id NOT IN (SELECT blob FROM entry_blobs)", vec![]))?;
    sender.push(Stmt::new("DELETE FROM blob_files WHERE id NOT IN (SELECT blob FROM entry_blobs)", vec![]))?;
    sender.push(Stmt::new(&format!("INSERT OR REPLACE INTO settings (name, value) VALUES ('used_bytes', (SELECT CAST(({USED_SQL}) AS TEXT)))"), vec![]))?;
    sender.push(Stmt::new("COMMIT", vec![]))?;
    sender.flush()?;
    let after = used_bytes(sender)?;
    let recorded = setting_number(&settings(sender)?, "used_bytes");
    out(&format!("removed {doc_rows} entries; used_bytes: the setting said {}, the tables held {}, now {} (setting {})", size(before_setting), size(before_tables), size(after), size(recorded)));
    out(&sender.line());
    Ok(0)
}

/// The bytes one ecosystem takes: its files as stored (a file that two ecosystems name counts for both) and its documents.
const USED_OF_ECOSYSTEM_SQL: &str = "(SELECT COALESCE(SUM(stored), 0) FROM blob_files WHERE id IN (SELECT eb.blob FROM entry_blobs eb \
         JOIN entries e ON e.namespace = eb.namespace AND e.key = eb.key AND e.signer = eb.signer WHERE e.ecosystem = ?1)) \
         + (SELECT COALESCE(SUM(LENGTH(doc)), 0) FROM entries WHERE ecosystem = ?1)";

/// The ceilings of the ecosystems that have one: the settings `max_bytes.<ecosystem>`, in the order of the names.
fn ceilings(settings_map: &BTreeMap<String, String>) -> Vec<(String, u64)> {
    settings_map
        .iter()
        .filter_map(|(name, value)| name.strip_prefix("max_bytes.").map(|eco| (eco.to_string(), value.parse::<u64>().unwrap_or(0))))
        .filter(|(_, bytes)| *bytes > 0)
        .collect()
}

/// Takes the entries of least value out when an ecosystem is over 90 percent of its own ceiling, down to 80 percent, and then when the
/// database is over 90 percent of its capacity, down to 80 percent. The capacity alone holds an ecosystem that has no ceiling set.
fn eviction(sender: &mut Sender, settings_map: &BTreeMap<String, String>, hits: &HitCounts, dry: bool, now: u64, out: Out) -> Result<(), String> {
    let max = setting_number(settings_map, "max_bytes");
    let own = ceilings(settings_map);
    if max == 0 && own.is_empty() {
        out("eviction: no capacity is set (azci cache set-capacity BYTES), so no entry is evicted");
        return Ok(());
    }
    for (ecosystem, ceiling) in &own {
        evict_pass(sender, settings_map, hits, Some(ecosystem), *ceiling, dry, now, out)?;
    }
    if max > 0 {
        evict_pass(sender, settings_map, hits, None, max, dry, now, out)?;
    }
    Ok(())
}

/// One pass of eviction: the entries of one ecosystem against its ceiling, or all entries against the capacity.
#[allow(clippy::too_many_arguments)]
fn evict_pass(sender: &mut Sender, settings_map: &BTreeMap<String, String>, hits: &HitCounts, ecosystem: Option<&str>, max: u64, dry: bool, now: u64, out: Out) -> Result<(), String> {
    let what = ecosystem.map_or_else(|| "eviction".to_string(), |e| format!("eviction of {e}"));
    sender.flush()?;
    let used = match ecosystem {
        None => used_bytes(sender)?,
        Some(eco) => sender.ask(&format!("SELECT {USED_OF_ECOSYSTEM_SQL}"), vec![Arg::text(eco)])?.first().and_then(|r| r.first()).map_or(0, |c| c.int().max(0) as u64),
    };
    if used * 100 <= max * EVICT_FROM_PERCENT {
        let at = if ecosystem.is_some() { "at" } else { "the database is at" };
        out(&format!("{what}: {at} {} percent, under {EVICT_FROM_PERCENT}: no entry is evicted", used * 100 / max));
        return Ok(());
    }
    let epoch = setting_number(settings_map, "capacity_epoch").max(1);
    let select = "SELECT key, signer, crate, version, compile_ms, hit_ms, bytes, refs, inserted_at, LENGTH(doc), ecosystem FROM entries WHERE namespace = 'pool'";
    let asked = match ecosystem {
        None => sender.ask(select, vec![])?,
        Some(eco) => sender.ask(&format!("{select} AND ecosystem = ?1"), vec![Arg::text(eco)])?,
    };
    let rows: Vec<Stored> = asked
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
            hits: hits.of(&r[0].text()),
            inserted_at: r[8].int().max(0) as u64,
            doc_bytes: r[9].int().max(0) as u64,
            ecosystem: r[10].text(),
        })
        .collect();
    // the files of every entry are counted, of every ecosystem: a file that another ecosystem names stays
    let mut blobs_of: HashMap<(String, String), Vec<String>> = HashMap::new();
    for r in sender.ask("SELECT key, signer, blob FROM entry_blobs WHERE namespace = 'pool'", vec![])? {
        blobs_of.entry((r[0].text(), r[1].text())).or_default().push(r[2].text());
    }
    let blob_size: HashMap<String, u64> = sender.ask("SELECT id, stored FROM blob_files", vec![])?.iter().map(|r| (r[0].text(), r[1].int().max(0) as u64)).collect();
    let target = max * EVICT_TO_PERCENT / 100;
    let plan = plan_eviction(&rows, &blobs_of, &blob_size, used, target);
    out(&format!(
        "{what}: {} percent full, {} entries of least value ({}) {}",
        used * 100 / max,
        plan.entries.len(),
        size(plan.freed),
        if dry { "would go" } else { "go" }
    ));
    if dry {
        for &i in plan.entries.iter().take(MOST_PLAN_LINES) {
            out(&format!("  evict   {} {} (value {}, {} lock files, {} hits, {})", rows[i].crate_name, rows[i].version, value_of_entry(rows[i].compile_ms, rows[i].hit_ms, rows[i].bytes, rows[i].weight()), rows[i].refs, rows[i].hits, size(rows[i].bytes)));
        }
        return Ok(());
    }
    for &i in &plan.entries {
        let r = &rows[i];
        sender.push(Stmt::new(
            "INSERT OR REPLACE INTO evicted (namespace, key, signer, crate, version, bytes, hits, saved_ms, evicted_at, reason, capacity_epoch, ecosystem) \
             VALUES ('pool', ?1, ?2, ?3, ?4, ?5, ?9, 0, ?6, ?7, ?8, ?10)",
            vec![
                Arg::text(&r.key),
                Arg::text(&r.signer),
                Arg::text(&r.crate_name),
                Arg::text(&r.version),
                Arg::Int(r.bytes as i64),
                Arg::Int(now as i64),
                Arg::text(&format!("value {} for each byte, {} lock files, {} hits", value_of_entry(r.compile_ms, r.hit_ms, r.bytes, r.weight()), r.refs, r.hits)),
                Arg::Int(epoch as i64),
                Arg::Int(r.hits as i64),
                Arg::text(&r.ecosystem),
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
