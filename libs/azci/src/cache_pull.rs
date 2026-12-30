//! `azci cache pull`: copies the entries of the shared cache that this machine lacks into its cache folder, so that the first build
//! on the machine finds them here instead of asking the shared cache.
//!
//! * The keys come from the list of the host (`/v2/index`: pages of rows with the key, the signer, the ecosystem, the crate, the version,
//!   the stored bytes and the compile time). A key whose signers are all outside the pool list is left out; a key that is kept here is skipped.
//! * Each entry goes through the judgement of a lookup (`ChainStore::find`: signature, signer in the pool list, quorum, the digest of
//!   every file), so a pull believes an entry by the rules a build does; the entry is asked for at the route of its ecosystem. The files are written first and the entry last, so a pull that
//!   stops leaves whole entries behind, and the next call goes on from what is kept here.
//! * A request that gets no answer is sent again, [`TRIES`] times in all. At most [`PER_SECOND`] requests a second go out for the whole pull,
//!   and [`WORKERS`] entries are fetched at a time. An answer of 429 ends the pull with a line; the next call goes on.
//! * The pull stops before the folder passes 90 percent of its limit, before the disk has less free space than `--keep-free-mb`, and
//!   when `--max-mb` stored mebibytes were fetched. The entries of the largest compile time come first.
//! * At the end the entries of this folder whose signer left the pool list are removed (the entries of this machine's own key stay),
//!   and the digest of the active toolchain is made once, so that the first build starts at once.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{
    cache::{self, CacheStore, ChainStore, Entry, LocalStore, POOL_SCOPE},
    cache_http::{self, Direct, HttpStore, Remote, Sender},
    cache_pull_rust::Rust,
    cache_pull_target,
    cache_trust::{self, Trust},
    https::{self, Call, Reply},
    rustc_toolchain,
};

/// The requests a minute that the host allows for one address.
pub const HOST_PER_MINUTE: u32 = 2400;
/// The most requests that start in one second, for the whole pull: 1800 a minute, which leaves a quarter of what the host allows
/// ([`HOST_PER_MINUTE`]) for the other clients that read the same pool from the same address.
pub const PER_SECOND: u32 = 30;
/// Entries fetched at a time.
pub const WORKERS: usize = 4;
/// The most `--workers` allows.
const MOST_WORKERS: usize = 8;
/// Rows in a page of the list.
const PAGE_ROWS: usize = 500;
/// The most pages and rows read from the list.
const MOST_PAGES: usize = 1000;
const MOST_ROWS: usize = 200_000;
/// The pull stops before the folder holds more than this percent of its limit.
const FOLDER_PERCENT: u64 = 90;
/// Free space that stays on the disk, in mebibytes, unless `--keep-free-mb` says another number.
pub const DEFAULT_KEEP_FREE_MB: u64 = 6144;
/// How often one request is sent when no answer comes, for example because a page of the list took too long.
const TRIES: usize = 3;
/// The wait before a request is sent again.
const PAUSE: Duration = Duration::from_secs(1);
/// Requests in a row that fail before the pull gives up.
const MOST_FAILED_IN_A_ROW: usize = 3;
/// What the document of an entry takes on the disk, about.
const ENTRY_FILE_BYTES: u64 = 2048;
/// A line of progress for this many entries.
const PROGRESS_EVERY: usize = 50;
/// Lines of refused entries that are printed.
const MOST_REFUSAL_LINES: usize = 5;

// ---------------------------------------------------------------------------------------------------------------------------
// The list of the host

/// One row of the list: an entry as one signer made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexRow {
    pub key: String,
    pub signer: String,
    /// The ecosystem the entry belongs to: `rust`, `go`, and so on; `rust` when the host names none.
    pub ecosystem: String,
    pub crate_name: String,
    pub version: String,
    /// The bytes the host stores for the entry.
    pub bytes: u64,
    pub compile_ms: u64,
    pub added: u64,
}

/// A page of the list and the cursor of the page after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexPage {
    pub rows: Vec<IndexRow>,
    pub next: Option<String>,
}

/// The text of a page, as the host sends it.
pub fn parse_page(body: &[u8]) -> Result<IndexPage, String> {
    let doc: Value = serde_json::from_slice(body).map_err(|e| format!("a page of the list is no JSON: {e}"))?;
    if doc["format"].as_u64() != Some(1) {
        return Err("a page of the list is of another format than 1".to_string());
    }
    let rows = doc["entries"].as_array().ok_or("a page of the list has no entries")?;
    let mut page = IndexPage { rows: Vec::new(), next: doc["next"].as_str().map(str::to_string) };
    for row in rows.iter().take(1000) {
        let text = |name: &str| row[name].as_str().unwrap_or_default().to_string();
        let (key, signer) = (text("key"), text("signer"));
        if !cache::valid_id(&key) || signer.is_empty() || signer.len() > 256 {
            continue;
        }
        page.rows.push(IndexRow {
            key,
            signer,
            ecosystem: Some(text("ecosystem")).filter(|e| cache::valid_ecosystem(e)).unwrap_or_else(|| cache::RUST.to_string()),
            crate_name: text("crate"),
            version: text("version"),
            bytes: row["bytes"].as_u64().unwrap_or(0),
            compile_ms: row["compile_ms"].as_u64().unwrap_or(0),
            added: row["added"].as_u64().unwrap_or(0),
        });
    }
    Ok(page)
}

/// Where the pages come from.
pub trait IndexSource {
    /// The page after the cursor `after` (the first page for `None`).
    fn page(&self, after: Option<&str>) -> Result<IndexPage, String>;
}

/// The list of the host, read over the store of the pull.
pub struct HttpIndex<'a> {
    pub store: &'a HttpStore,
    /// Set by the sender when the host answers 429.
    pub limited: &'a AtomicBool,
}

impl IndexSource for HttpIndex<'_> {
    fn page(&self, after: Option<&str>) -> Result<IndexPage, String> {
        match self.store.index_text(after, PAGE_ROWS)? {
            Some(body) => parse_page(&body),
            None if self.limited.load(Ordering::SeqCst) => Err("the shared cache answered 429 (too many requests) for the list of its entries: call pull again in a minute".to_string()),
            None => Err("the shared cache sent no list of its entries (no /v2/index route, or a 429 in the last 30 seconds)".to_string()),
        }
    }
}

/// Every row of the list, page after page.
pub fn read_index(source: &dyn IndexSource) -> Result<Vec<IndexRow>, String> {
    let mut rows = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..MOST_PAGES {
        let page = source.page(after.as_deref()).map_err(|why| format!("the list of the shared cache was read up to entry {}, then: {why}", rows.len()))?;
        rows.extend(page.rows);
        if rows.len() > MOST_ROWS {
            return Err(format!("the list holds more than {MOST_ROWS} rows"));
        }
        match page.next {
            None => return Ok(rows),
            Some(next) if Some(&next) == after.as_ref() => return Err("the list repeats a page".to_string()),
            Some(next) => after = Some(next),
        }
    }
    Err(format!("the list has more than {MOST_PAGES} pages"))
}

// ---------------------------------------------------------------------------------------------------------------------------
// What is wanted

/// The crate name as rustc spells it (`-` is `_`).
fn crate_key(name: &str) -> String {
    name.replace('-', "_")
}

/// Which entries are copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    All,
    /// The (crate, version) pairs of lock files or of a dependency graph.
    Pairs(BTreeSet<(String, String)>),
    /// What the jobs of a target need: the (crate, version) pairs of `rust`, and every entry of the ecosystems named in `whole`.
    Targets { pairs: BTreeSet<(String, String)>, whole: BTreeSet<String> },
}

impl Wanted {
    fn takes(&self, row: &IndexRow) -> bool {
        let pair = || (crate_key(&row.crate_name), row.version.clone());
        match self {
            Wanted::All => true,
            Wanted::Pairs(pairs) => row.ecosystem == cache::RUST && pairs.contains(&pair()),
            Wanted::Targets { pairs, whole } => whole.contains(&row.ecosystem) || (row.ecosystem == cache::RUST && pairs.contains(&pair())),
        }
    }
}

/// The (crate, version) pairs of a `Cargo.lock`.
pub fn pairs_of_lock(text: &str) -> Result<BTreeSet<(String, String)>, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| format!("the lock file is no TOML: {e}"))?;
    let packages = table.get("package").and_then(toml::Value::as_array).ok_or("the lock file lists no package")?;
    let mut pairs = BTreeSet::new();
    for package in packages.iter().filter_map(toml::Value::as_table) {
        let (name, version) = (package.get("name").and_then(toml::Value::as_str), package.get("version").and_then(toml::Value::as_str));
        if let (Some(name), Some(version)) = (name, version) {
            pairs.insert((crate_key(name), version.to_string()));
        }
    }
    Ok(pairs)
}

/// The (crate, version) pairs that `cargo metadata` lists for `package` and what it depends on.
pub fn pairs_of_metadata(text: &str, package: &str) -> Result<BTreeSet<(String, String)>, String> {
    let doc: Value = serde_json::from_str(text).map_err(|e| format!("the answer of cargo metadata is no JSON: {e}"))?;
    let mut named: BTreeMap<String, (String, String)> = BTreeMap::new();
    for p in doc["packages"].as_array().ok_or("cargo metadata lists no packages")? {
        if let (Some(id), Some(name), Some(version)) = (p["id"].as_str(), p["name"].as_str(), p["version"].as_str()) {
            named.insert(id.to_string(), (name.to_string(), version.to_string()));
        }
    }
    let start = named.iter().find(|(_, (name, _))| name == package).map(|(id, _)| id.clone()).ok_or_else(|| format!("{package}: cargo metadata lists no such package"))?;
    let mut edges: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for node in doc["resolve"]["nodes"].as_array().ok_or("cargo metadata lists no resolve graph")? {
        if let Some(id) = node["id"].as_str() {
            edges.insert(id, node["deps"].as_array().map(|d| d.iter().filter_map(|dep| dep["pkg"].as_str()).collect()).unwrap_or_default());
        }
    }
    let (mut seen, mut queue) = (BTreeSet::new(), vec![start]);
    while let Some(id) = queue.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        queue.extend(edges.get(id.as_str()).into_iter().flatten().map(|d| d.to_string()));
    }
    Ok(seen.iter().filter_map(|id| named.get(id)).map(|(name, version)| (crate_key(name), version.clone())).collect())
}

/// One entry to copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    pub ecosystem: String,
    pub crate_name: String,
    pub version: String,
    /// The bytes the host stores for it.
    pub bytes: u64,
    pub compile_ms: u64,
}

/// What a list comes to for this machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// To copy, the largest compile time first.
    pub fetch: Vec<Item>,
    /// Keys that are kept here already.
    pub here: usize,
    /// Keys none of whose signers is in the pool list.
    pub left_out: usize,
    /// Keys of other crates than the lock files or the graph name.
    pub not_wanted: usize,
}

pub fn plan(rows: &[IndexRow], pool: &BTreeSet<String>, wanted: &Wanted, holds: &dyn Fn(&str) -> bool) -> Plan {
    let mut by_key: BTreeMap<&str, Vec<&IndexRow>> = BTreeMap::new();
    for row in rows {
        by_key.entry(row.key.as_str()).or_default().push(row);
    }
    let mut plan = Plan::default();
    for (key, group) in by_key {
        if !group.iter().any(|r| pool.contains(&r.signer)) {
            plan.left_out += 1;
        } else if !group.iter().any(|r| wanted.takes(r)) {
            plan.not_wanted += 1;
        } else if holds(key) {
            plan.here += 1;
        } else {
            let first = group.iter().find(|r| pool.contains(&r.signer)).copied().unwrap_or(group[0]);
            plan.fetch.push(Item { key: key.to_string(), ecosystem: first.ecosystem.clone(), crate_name: first.crate_name.clone(), version: first.version.clone(), bytes: first.bytes, compile_ms: first.compile_ms });
        }
    }
    plan.fetch.sort_by(|a, b| b.compile_ms.cmp(&a.compile_ms).then_with(|| a.key.cmp(&b.key)));
    plan
}

// ---------------------------------------------------------------------------------------------------------------------------
// The pace

/// A request rate: at most one request starts in each gap.
pub struct Pace {
    gap: Duration,
    next: Mutex<Duration>,
}

impl Pace {
    pub fn new(per_second: u32) -> Pace {
        Pace { gap: Duration::from_micros(1_000_000 / u64::from(per_second.max(1))), next: Mutex::new(Duration::ZERO) }
    }

    /// How long a request that is ready at `now` (the time since the pull began) waits before it goes. The slot is taken.
    pub fn slot(&self, now: Duration) -> Duration {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        let at = (*next).max(now);
        *next = at + self.gap;
        at - now
    }
}

/// The shared cache as a pull asks it. A lookup of a compile gives a request 4 seconds, because the compile can go on without the answer. A
/// pull has no other way to its entries, so it waits as long as a request may take, unless `AZCI_CACHE_TIMEOUT_S` names a time.
fn patient(remote: Remote, named: Option<&str>) -> Remote {
    match named.map(str::trim) {
        None | Some("") => Remote { seconds: cache_http::MOST_SECONDS, ..remote },
        Some(_) => remote,
    }
}

/// The sender of a store of the pull: it keeps the pace, counts the requests, notes an answer of 429, and sends a request again that got no
/// answer.
pub struct Paced {
    inner: Box<dyn Sender>,
    pace: Arc<Pace>,
    started: Instant,
    limited: Arc<AtomicBool>,
    requests: Arc<AtomicU64>,
    pause: Duration,
}

impl Paced {
    pub fn new(inner: Box<dyn Sender>, pace: Arc<Pace>, started: Instant, limited: Arc<AtomicBool>, requests: Arc<AtomicU64>) -> Paced {
        Paced { inner, pace, started, limited, requests, pause: PAUSE }
    }

    /// Sends the request once, when its turn in the pace has come.
    fn once(&self, call: &Call) -> Result<Reply, String> {
        let wait = self.pace.slot(self.started.elapsed());
        if !wait.is_zero() {
            std::thread::sleep(wait);
        }
        self.requests.fetch_add(1, Ordering::Relaxed);
        self.inner.send(call)
    }
}

impl Sender for Paced {
    fn send(&self, call: &Call) -> Result<Reply, String> {
        let mut reply = self.once(call);
        for _ in 1..TRIES {
            if reply.is_ok() {
                break;
            }
            std::thread::sleep(self.pause);
            reply = self.once(call);
        }
        if reply.as_ref().is_ok_and(|r| r.status == 429) {
            self.limited.store(true, Ordering::SeqCst);
        }
        reply
    }

    fn back_off_s(&self) -> Option<u64> {
        self.inner.back_off_s()
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The pull

#[derive(Clone, Debug)]
pub struct Settings {
    pub wanted: Wanted,
    /// The most stored bytes to download.
    pub max_stored: Option<u64>,
    /// Free bytes that stay on the disk.
    pub keep_free: u64,
    /// The limit of the cache folder in bytes.
    pub folder_limit: u64,
    pub dry: bool,
    pub workers: usize,
    /// The target and the first line of `rustc -V` of this machine: an entry made for another is left alone once its document is read
    /// (`None` copies every entry).
    pub only: Option<(String, String)>,
}

/// What the machine is: who is in the pool, which key is its own, how much disk is free, and where a line goes.
pub struct Machine<'a> {
    pub pool: BTreeSet<String>,
    /// The key id of the node key of this machine.
    pub own: Option<String>,
    pub free_bytes: &'a (dyn Fn() -> Option<u64> + Sync),
    /// Set when the host answers 429.
    pub limited: &'a AtomicBool,
    pub say: &'a (dyn Fn(&str) + Sync),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub rows: usize,
    pub fetched: usize,
    pub here: usize,
    pub left_out: usize,
    pub not_wanted: usize,
    /// The host dropped the entry since the list was read.
    pub missing: usize,
    pub refused: usize,
    /// Entries of another target or another rustc: the document was read, no file was asked for.
    pub other_host: usize,
    pub refusals: Vec<String>,
    pub failed: usize,
    pub stored_bytes: u64,
    pub plain_bytes: u64,
    pub removed: usize,
    pub would_fetch: usize,
    pub would_fetch_bytes: u64,
    pub would_remove: usize,
    /// Why the pull ended before every entry was copied.
    pub stopped: Option<String>,
    pub seconds: u64,
}

/// How a pull ended, for a script that calls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Entries were copied or were here already, or the host has none that was asked for.
    Done,
    /// The host has entries that were asked for, and this folder has none of them: each was refused, or the pull stopped before the first.
    CameEmpty,
}

impl End {
    pub fn code(self) -> u8 {
        match self {
            End::Done => 0,
            End::CameEmpty => 1,
        }
    }
}

impl Report {
    pub fn end(&self) -> End {
        let wanted = self.refused + self.failed + self.missing > 0 || self.stopped.is_some();
        if self.fetched + self.here == 0 && wanted {
            End::CameEmpty
        } else {
            End::Done
        }
    }
}

#[derive(Default)]
struct Shared {
    next: AtomicUsize,
    fetched: AtomicUsize,
    missing: AtomicUsize,
    refused: AtomicUsize,
    other_host: AtomicUsize,
    failed: AtomicUsize,
    failed_in_a_row: AtomicUsize,
    stored: AtomicU64,
    plain: AtomicU64,
    written: AtomicU64,
    stop: Mutex<Option<String>>,
    refusals: Mutex<Vec<String>>,
}

impl Shared {
    fn stop(&self, why: String) {
        self.stop.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(why);
    }

    fn stopped(&self) -> bool {
        self.stop.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
}

/// Whether a local entry is of a signer that left the pool: it has a signature of a key that is neither in the list nor this machine's own.
fn left(machine: &Machine, entry: &Entry) -> bool {
    entry.signer.as_ref().is_some_and(|s| !machine.pool.contains(&s.key_id) && machine.own.as_deref() != Some(s.key_id.as_str()))
}

/// Whole mebibytes (1 048 576 bytes), rounded up: the unit of every size the pull prints.
fn mebibytes(bytes: u64) -> u64 {
    bytes.div_ceil(1 << 20)
}

/// Copies the entries of the list that this folder lacks. `make_chain` makes the stores of one worker for one ecosystem (this folder, then
/// the shared cache in the mode of the pull, at the route of that ecosystem); a worker makes its own, when it first needs one.
pub fn pull(
    settings: &Settings,
    machine: &Machine,
    index: &dyn IndexSource,
    local: &LocalStore,
    make_chain: &(dyn Fn(&str) -> Result<ChainStore, String> + Sync),
) -> Result<Report, String> {
    let started = Instant::now();
    let rows = read_index(index)?;
    let plan = plan(&rows, &machine.pool, &settings.wanted, &|key| local.holds(key));
    let mut report = Report { rows: rows.len(), here: plan.here, left_out: plan.left_out, not_wanted: plan.not_wanted, ..Report::default() };
    if settings.dry {
        report.would_fetch = plan.fetch.len();
        report.would_fetch_bytes = plan.fetch.iter().map(|i| i.bytes).sum();
        report.would_remove = local.read_entries().iter().filter(|e| left(machine, e)).count();
        report.seconds = started.elapsed().as_secs();
        return Ok(report);
    }
    let shared = Shared::default();
    let folder_start = local.usage().bytes;
    let workers = settings.workers.max(1).min(plan.fetch.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| work(settings, machine, &plan, &shared, folder_start, started, make_chain));
        }
    });
    report.fetched = shared.fetched.load(Ordering::SeqCst);
    report.missing = shared.missing.load(Ordering::SeqCst);
    report.refused = shared.refused.load(Ordering::SeqCst);
    report.other_host = shared.other_host.load(Ordering::SeqCst);
    report.failed = shared.failed.load(Ordering::SeqCst);
    report.stored_bytes = shared.stored.load(Ordering::SeqCst);
    report.plain_bytes = shared.plain.load(Ordering::SeqCst);
    report.refusals = shared.refusals.into_inner().unwrap_or_else(|e| e.into_inner());
    report.stopped = shared.stop.into_inner().unwrap_or_else(|e| e.into_inner());
    report.removed = local.remove_where(&|entry| left(machine, entry));
    report.seconds = started.elapsed().as_secs();
    Ok(report)
}

/// One worker: takes the next entry of the plan until the plan is done or a reason to stop shows.
fn work(settings: &Settings, machine: &Machine, plan: &Plan, shared: &Shared, folder_start: u64, started: Instant, make_chain: &(dyn Fn(&str) -> Result<ChainStore, String> + Sync)) {
    let mut chains: BTreeMap<String, ChainStore> = BTreeMap::new();
    loop {
        if shared.stopped() {
            return;
        }
        if machine.limited.load(Ordering::SeqCst) {
            shared.stop("the shared cache answered 429 (too many requests): call pull again in a minute and it goes on from here".to_string());
            return;
        }
        if shared.failed_in_a_row.load(Ordering::SeqCst) >= MOST_FAILED_IN_A_ROW {
            shared.stop("the shared cache gave no answer three times in a row: call pull again when it is reachable".to_string());
            return;
        }
        if let Some(most) = settings.max_stored {
            if shared.stored.load(Ordering::SeqCst) >= most {
                shared.stop(format!("--max-mb: {} MiB of stored bytes were fetched", mebibytes(most)));
                return;
            }
        }
        if let Some(free) = (machine.free_bytes)() {
            if free < settings.keep_free {
                shared.stop(format!("the disk has {} MiB free, --keep-free-mb asks for {} MiB", free >> 20, settings.keep_free >> 20));
                return;
            }
        }
        let used = folder_start + shared.written.load(Ordering::SeqCst);
        if used >= settings.folder_limit / 100 * FOLDER_PERCENT {
            shared.stop(format!(
                "the cache folder would pass {FOLDER_PERCENT} percent of its limit ({} MiB used of {} MiB); AZCI_CACHE_MAX_MB raises the limit",
                used >> 20,
                settings.folder_limit >> 20
            ));
            return;
        }
        let at = shared.next.fetch_add(1, Ordering::SeqCst);
        let Some(item) = plan.fetch.get(at) else { return };
        if !chains.contains_key(&item.ecosystem) {
            match make_chain(&item.ecosystem) {
                Ok(chain) => {
                    chains.insert(item.ecosystem.clone(), chain);
                }
                Err(why) => {
                    shared.stop(format!("the stores could not be opened: {why}"));
                    return;
                }
            }
        }
        let leave = |entry: &Entry| -> Option<String> {
            let (target, rustc) = settings.only.as_ref()?;
            if item.ecosystem == cache::RUST {
                return (entry.target != *target || entry.producer.rustc != *rustc).then(|| format!("{} with {}", entry.target, entry.producer.rustc));
            }
            // an entry of another ecosystem names no rustc, and its target is the system and the processor
            (entry.target != crate::cache_goprog::this_machine()).then(|| entry.target.clone())
        };
        match chains[&item.ecosystem].find_unless(&item.key, POOL_SCOPE, Some(&leave)) {
            Ok(Some(found)) => {
                let plain: u64 = if found.entry.bad { 0 } else { found.entry.outputs.iter().map(|o| o.size).sum() };
                shared.written.fetch_add(plain + ENTRY_FILE_BYTES, Ordering::SeqCst);
                shared.plain.fetch_add(plain, Ordering::SeqCst);
                shared.stored.fetch_add(item.bytes, Ordering::SeqCst);
                shared.failed_in_a_row.store(0, Ordering::SeqCst);
                let done = shared.fetched.fetch_add(1, Ordering::SeqCst) + 1;
                if done % PROGRESS_EVERY == 0 {
                    (machine.say)(&format!(
                        "pull: {done} of {} entries, {} MiB stored, {} s",
                        plan.fetch.len(),
                        mebibytes(shared.stored.load(Ordering::SeqCst)),
                        started.elapsed().as_secs()
                    ));
                }
            }
            Ok(None) => {
                if !machine.limited.load(Ordering::SeqCst) {
                    shared.missing.fetch_add(1, Ordering::SeqCst);
                }
            }
            Err(why) if why.contains(cache::LEFT_OUT) => {
                shared.other_host.fetch_add(1, Ordering::SeqCst);
                shared.failed_in_a_row.store(0, Ordering::SeqCst);
            }
            Err(why) if why.contains("entry refused") => {
                shared.refused.fetch_add(1, Ordering::SeqCst);
                let mut lines = shared.refusals.lock().unwrap_or_else(|e| e.into_inner());
                if lines.len() < MOST_REFUSAL_LINES {
                    lines.push(format!("{} {}: {why}", item.crate_name, item.version));
                }
            }
            Err(why) => {
                shared.failed.fetch_add(1, Ordering::SeqCst);
                if shared.failed_in_a_row.fetch_add(1, Ordering::SeqCst) + 1 >= MOST_FAILED_IN_A_ROW {
                    shared.stop(format!("the shared cache gave no answer three times in a row ({why}): call pull again when it is reachable"));
                }
            }
        }
    }
}

/// The line that names the pace of the pull, printed before it starts.
pub fn pace_line(per_second: u32, workers: usize) -> String {
    format!(
        "pull: at most {per_second} requests a second ({} a minute) for the whole pull, {workers} {} at a time; the host allows {HOST_PER_MINUTE} requests a minute for one address",
        u64::from(per_second) * 60,
        if workers == 1 { "entry" } else { "entries" }
    )
}

/// The lines that end a pull.
pub fn summary_lines(report: &Report, settings: &Settings, folder_bytes: u64, free_bytes: Option<u64>) -> Vec<String> {
    let mut lines = Vec::new();
    if settings.dry {
        lines.push(format!(
            "pull (dry): {} entries to copy ({} MiB stored), {} here already, {} left out (signer not in the pool list), {} not asked for; {} entries of signers that left the pool would be removed",
            report.would_fetch,
            mebibytes(report.would_fetch_bytes),
            report.here,
            report.left_out,
            report.not_wanted,
            report.would_remove
        ));
        return lines;
    }
    for refusal in &report.refusals {
        lines.push(format!("pull: refused: {refusal}"));
    }
    let free = free_bytes.map_or(String::new(), |f| format!(", {:.1} GiB free", f as f64 / (1u64 << 30) as f64));
    lines.push(format!(
        "pull: {} entries in {} s: {} new, {} here already, {} left out (signer not in the pool list), {} left out (another target or rustc), {} refused, {} gone from the host, {} failed; {:.2} GiB downloaded; removed {} entries of signers that left the pool; folder {} MiB of {} MiB{free}",
        report.fetched + report.here,
        report.seconds,
        report.fetched,
        report.here,
        report.left_out,
        report.other_host,
        report.refused,
        report.missing,
        report.failed,
        report.stored_bytes as f64 / (1u64 << 30) as f64,
        report.removed,
        mebibytes(folder_bytes),
        mebibytes(settings.folder_limit)
    ));
    if let Some(why) = &report.stopped {
        lines.push(format!("pull: stopped after {} new entries: {why}", report.fetched));
    }
    if report.end() == End::CameEmpty && report.refused > 0 {
        lines.push(format!("pull: nothing was copied: {} entries were refused, a build on this machine refuses them too and compiles these crates itself", report.refused));
    }
    lines
}

// ---------------------------------------------------------------------------------------------------------------------------
// The command

/// The values of `--name VALUE` (a flag may repeat) and the arguments without them.
fn take_values(args: &[String], name: &str) -> (Vec<String>, Vec<String>) {
    let (mut values, mut rest, mut at) = (Vec::new(), Vec::new(), 0);
    while at < args.len() {
        if args[at] == name && at + 1 < args.len() {
            values.push(args[at + 1].clone());
            at += 2;
        } else {
            rest.push(args[at].clone());
            at += 1;
        }
    }
    (values, rest)
}

fn number(text: &str, flag: &str) -> Result<u64, String> {
    text.parse::<u64>().map_err(|_| format!("{flag} {text:?} is no number of mebibytes"))
}

/// What the arguments ask for.
#[derive(Debug, PartialEq, Eq)]
pub struct Asked {
    pub all: bool,
    pub locks: Vec<String>,
    pub graph: Option<String>,
    /// `ci:EVENT`, `ci` or a workflow file: what its jobs need is copied.
    pub target: Option<String>,
    /// Tool lists that the programs of a target are judged by (`--manifest`).
    pub manifests: Vec<String>,
    pub max_mb: Option<u64>,
    pub keep_free_mb: u64,
    pub dry: bool,
    pub workers: usize,
    pub all_hosts: bool,
}

/// The arguments after `pull`, once `--dir` is taken out.
pub fn parse_args(args: &[String]) -> Result<Asked, String> {
    let (locks, rest) = take_values(args, "--lock");
    let (graphs, rest) = take_values(&rest, "--graph");
    let (max, rest) = take_values(&rest, "--max-mb");
    let (keep, rest) = take_values(&rest, "--keep-free-mb");
    let (workers, rest) = take_values(&rest, "--workers");
    let (manifests, rest) = take_values(&rest, "--manifest");
    let all = rest.iter().any(|a| a == "--all");
    let dry = rest.iter().any(|a| a == "--dry");
    let all_hosts = rest.iter().any(|a| a == "--all-hosts");
    if let Some(other) = rest.iter().find(|a| a.starts_with("--") && !matches!(a.as_str(), "--all" | "--dry" | "--all-hosts")) {
        return Err(format!("{other}: not an argument of azci cache pull"));
    }
    let targets: Vec<&String> = rest.iter().filter(|a| !a.starts_with("--")).collect();
    if targets.len() > 1 {
        return Err("azci cache pull: one target, ci:push, ci:pr, ci or a workflow file".to_string());
    }
    let sources = usize::from(all) + usize::from(!locks.is_empty()) + usize::from(!graphs.is_empty()) + targets.len();
    if sources != 1 {
        return Err("azci cache pull: say what to copy with one of --all, --lock FILE, --graph PACKAGE or a target (ci:push, ci:pr, ci or a workflow file)".to_string());
    }
    if graphs.len() > 1 {
        return Err("azci cache pull: one --graph PACKAGE".to_string());
    }
    if !manifests.is_empty() && targets.is_empty() {
        return Err("azci cache pull: --manifest names the tool list that a target is judged by".to_string());
    }
    Ok(Asked {
        all,
        locks,
        graph: graphs.into_iter().next(),
        target: targets.first().map(|t| t.to_string()),
        manifests,
        max_mb: max.last().map(|t| number(t, "--max-mb")).transpose()?,
        keep_free_mb: keep.last().map(|t| number(t, "--keep-free-mb")).transpose()?.unwrap_or(DEFAULT_KEEP_FREE_MB),
        dry,
        workers: match workers.last() {
            Some(t) => match t.parse::<usize>() {
                Ok(n) if (1..=MOST_WORKERS).contains(&n) => n,
                _ => return Err(format!("--workers {t:?}: a number from 1 to {MOST_WORKERS}")),
            },
            None => WORKERS,
        },
        all_hosts,
    })
}

/// The words for a `--graph` that cargo could not answer: the crate cargo could not download when stderr names one, the first line of
/// stderr otherwise, and the two ways out.
pub fn graph_failure(program: &str, stderr: &str) -> String {
    let program = Path::new(program).file_name().and_then(|n| n.to_str()).unwrap_or(program);
    let first = stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("it gave no reason");
    let missing = stderr.lines().find(|l| l.contains("failed to download")).and_then(|l| l.split('`').nth(1));
    let cause = match missing {
        Some(package) => format!("{program} could not download `{package}`"),
        None => format!("{program} metadata stopped: {first}"),
    };
    format!(
        "--graph reads every crate of the graph through {program} metadata --offline, so each crate has to be on this disk: {cause}. `{program} fetch` in the workspace puts every crate on this disk, and `azci cache pull --lock FILE` reads the packages of a Cargo.lock instead"
    )
}

/// The (crate, version) pairs the arguments ask for. `rust` has the cargo that answers `--graph`.
fn wanted_of(asked: &Asked, rust: &Rust) -> Result<Wanted, String> {
    if asked.all {
        return Ok(Wanted::All);
    }
    let mut pairs = BTreeSet::new();
    for lock in &asked.locks {
        let text = std::fs::read_to_string(lock).map_err(|e| format!("{lock}: {e}"))?;
        pairs.extend(pairs_of_lock(&text).map_err(|why| format!("{lock}: {why}"))?);
    }
    if let Some(package) = &asked.graph {
        pairs.extend(pairs_of_metadata(&rust.metadata()?, package)?);
    }
    Ok(Wanted::Pairs(pairs))
}

/// The host target and the first line of `rustc -V` of the active toolchain; `None` when rustc does not answer.
fn host_of(rust: &Rust) -> Option<(String, String)> {
    let text = rust.rustc(&["-vV"]).ok()?;
    let host = text.lines().find_map(|l| l.strip_prefix("host: "))?.trim().to_string();
    Some((host, text.lines().next()?.trim().to_string()))
}

/// Makes the digest of the active toolchain, which a first build would make: the line to print.
fn toolchain_line(rust: &Rust, dir: &Path) -> String {
    let started = Instant::now();
    let made = (|| {
        let version = rust.rustc(&["-vV"])?;
        let sysroot = rust.rustc(&["--print", "sysroot"])?;
        let host = version.lines().find_map(|l| l.strip_prefix("host: ")).unwrap_or("").trim().to_string();
        rustc_toolchain::digest(dir, Path::new(sysroot.trim()), &[host.as_str(), ""]).map(|_| version.lines().next().unwrap_or("rustc").to_string())
    })();
    match made {
        Ok(name) => format!("pull: the digest of {name} is kept for the first build ({} ms)", started.elapsed().as_millis()),
        Err(why) => format!("pull: the digest of the toolchain was not made ({why}); the first build makes it"),
    }
}

/// `azci cache pull ...`, after the arguments were checked against the help table.
pub fn command(dir: &Path, limit_bytes: u64, env: &[(String, String)], args: &[String]) -> Result<u8, String> {
    let get = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let (_, args) = take_values(args, "--dir");
    let asked = parse_args(&args)?;
    let rust = Rust::of(&get, &std::env::current_dir().map_err(|e| format!("this folder: {e}"))?)?;
    // a target is read like `azci check` reads it: its jobs say which ecosystems, crates and tools are needed
    let (wanted, needs) = match &asked.target {
        Some(word) => {
            let chosen = cache_pull_target::choose(word, None)?;
            let catalogue = crate::check::catalogue_of(&asked.manifests)?;
            crate::check::require_tool_list(&catalogue)?;
            let needs = cache_pull_target::walk(&chosen, &catalogue, &mut *crate::step_plan::open_cache())?;
            for line in needs.lines(word) {
                crate::say(&line);
            }
            (needs.wanted(), Some(needs))
        }
        None => (wanted_of(&asked, &rust)?, None),
    };
    let release = cache_trust::release_key().ok();
    let Some(remote) = cache_http::remote_from(&get, release.is_some()) else {
        return Err("the shared cache is off: AZCI_CACHE_REMOTE names the address that pull copies from".to_string());
    };
    let remote = patient(remote, get("AZCI_CACHE_TIMEOUT_S").as_deref());
    let local = LocalStore::open(dir, limit_bytes)?;
    let (pace, limited, requests, started) = (Arc::new(Pace::new(PER_SECOND)), Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)), Instant::now());
    let paced = || -> Box<dyn Sender> {
        // not over the helper: after one failure it answers nobody for a minute, so that a compile does not wait, and a pull would end there
        let inner = Box::new(Direct::new(https::Client::new(0).logged(dir.join("http.log"))));
        Box::new(Paced::new(inner, pace.clone(), started, limited.clone(), requests.clone()))
    };
    // the list, and the pool list that the entries are judged by
    let own_list = get("AZCI_CACHE_POOL_LIST").is_some_and(|v| !v.is_empty());
    let lister = HttpStore::new(remote.clone(), dir, true, release.clone(), !own_list).for_pull().with_sender(paced());
    lister.pool_ready();
    let pool = Trust::from_get(&get, dir).pool().map_err(|why| format!("no pool list to judge the entries by: {why}"))?;
    let own = cache_trust::sign_key_path(&get).and_then(|path| cache_trust::load_signing(&path).ok().flatten()).map(|s| s.key_id().to_string());
    let free_bytes = || crate::system::disk_kb(dir).map(|(_, free)| free.saturating_mul(1024));
    let print_line = |line: &str| crate::say(line);
    let machine = Machine { pool: pool.ids().into_iter().collect(), own, free_bytes: &free_bytes, limited: &limited, say: &print_line };
    let settings = Settings {
        wanted,
        max_stored: asked.max_mb.map(|mb| mb.saturating_mul(1 << 20)),
        keep_free: asked.keep_free_mb.saturating_mul(1 << 20),
        folder_limit: limit_bytes,
        dry: asked.dry,
        workers: asked.workers,
        only: if asked.all_hosts { None } else { host_of(&rust) },
    };
    let make_chain = |ecosystem: &str| -> Result<ChainStore, String> {
        let chain_local = LocalStore::open(dir, limit_bytes)?;
        let http = HttpStore::new(remote.clone(), dir, true, release.clone(), false).for_pull().for_ecosystem(ecosystem).with_sender(paced());
        let peers: Vec<Box<dyn CacheStore>> = vec![Box::new(http)];
        Ok(ChainStore::new(chain_local, peers, true).with_trust(Trust::from_get(&get, dir)))
    };
    let index = HttpIndex { store: &lister, limited: &limited };
    crate::say(&pace_line(PER_SECOND, settings.workers));
    if let Some((target, rustc)) = &settings.only {
        crate::say(&format!("pull: entries made for another target or rustc than {target} with {rustc} are left alone (--all-hosts copies them)"));
    }
    let report = pull(&settings, &machine, &index, &local, &make_chain)?;
    let usage = local.usage().bytes;
    for line in summary_lines(&report, &settings, usage, (machine.free_bytes)()) {
        crate::say(&line);
    }
    if !settings.dry && report.fetched + report.here > 0 {
        crate::say(&toolchain_line(&rust, dir));
    }
    crate::say(&format!("pull: {} requests to the shared cache", requests.load(Ordering::Relaxed)));
    let Some(needs) = needs else { return Ok(report.end().code()) };
    let bring = |names: &[String]| -> Result<usize, String> {
        let store = crate::job::Store::open_default()?;
        crate::tool_use::fetch_for_job(&store, names, &mut crate::secrets::Wanted::default()).map(|tools| tools.len())
    };
    let tools = cache_pull_target::bring_tools(&needs, settings.dry, &bring);
    for line in tools.line().iter().chain(needs.steps.iter()) {
        crate::say(line);
    }
    Ok(tools.code().max(report.end().code()))
}

#[cfg(test)]
#[path = "cache_pull_test.rs"]
mod tests;
