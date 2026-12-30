//! cache.azlin.io as a store of the compile cache: it only reads. It is a place on the internet, so it is not trusted: everything
//! it answers is judged (signature, pool list, quorum, file digests, see `cache_trust.rs`) before a file is written here.
//!
//! A read from it must never hold a build up. Each request has a short timeout (`AZCI_CACHE_TIMEOUT_S`, 4 s by default, 1 to 30); the
//! first request of a process waits three times as long, because a host that was idle answers its first request late. A request that
//! gets no answer within its wait, or that is answered with a status of 500 or more, is made once more while the wait is not used up.
//! When it fails again, the crate is compiled, ONE line says that cache.azlin.io was not reachable, and the next minute no process asks
//! it again (a marker file in the cache folder; cargo starts a process for each crate, so a flag in memory would not hold). A
//! build whose cache is down costs one wait, not one for each crate.
//!
//! No entry or file is written to it from here: `put_entry` and `put_blob` are no-ops, because the only way in is `azci cache store`.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Mutex,
    },
    thread,
    time::Instant,
};

use azul_crypto::sig::VerifyKeys;
use serde_json::Value;

use crate::{
    cache::{self, CacheStore, Entry, Laps, Place},
    cache_encoding, cache_helper,
    cache_store,
    cache_trust::{self, MOST_CANDIDATES, MOST_POOL_LIST_BYTES},
    https::{self, Call, Reply},
};

/// Where the shared cache is when `AZCI_CACHE_REMOTE` does not say.
pub const DEFAULT_URL: &str = "https://cache.azlin.io";
/// The time one request may take, in seconds, without `AZCI_CACHE_TIMEOUT_S`.
pub const DEFAULT_SECONDS: u64 = 4;
/// The first request of a process waits this many times the normal wait (a host that was idle answers it late).
pub const FIRST_WAIT_FACTOR: u64 = 3;
/// The least and the most `AZCI_CACHE_TIMEOUT_S` may be.
pub const LEAST_SECONDS: u64 = 1;
pub const MOST_SECONDS: u64 = 30;
/// After a failure no process asks the remote for this many seconds.
pub const BACK_OFF_S: u64 = 60;
/// The pool list is fetched again when the one here is older than this.
pub const POOL_REFRESH_S: u64 = 3600;
/// After a fetch of the pool list that gave none, the next try is this long after.
pub const POOL_RETRY_S: u64 = 300;
/// The fill percent from which a reader says so, and how often.
pub const PRESSURE_PERCENT: u64 = 80;
pub const PRESSURE_QUIET_S: u64 = 600;
/// The most bytes of the answer to a request for entries.
const MOST_ENTRIES_BYTES: u64 = 4 << 20;
/// The most bytes of one page of the list of entries (`/v2/index`, at most 1000 rows).
const MOST_INDEX_BYTES: u64 = 8 << 20;
/// The snapshot of the list of entries is fetched again when it is older than this many seconds (the Worker keeps a page for a minute).
pub const INDEX_REFRESH_S: u64 = 300;
/// After an attempt to fetch the list, no process makes another for this many seconds; the snapshot of before serves until it is
/// [`INDEX_STALE_S`] old.
pub const INDEX_RETRY_S: u64 = 60;
/// A snapshot older than this many seconds is not used.
pub const INDEX_STALE_S: u64 = 3600;
/// The snapshot holds at most this many pages of [`INDEX_PAGE_ROWS`] rows; a pool with more entries makes a partial snapshot.
pub const MOST_INDEX_PAGES: usize = 20;
/// The rows of one page of the list that a snapshot asks for (the most the Worker gives).
pub const INDEX_PAGE_ROWS: usize = 1000;
/// The first line of the file of a snapshot.
const INDEX_HEAD: &str = "azci-index 1";
/// A part of a file is at most this long (the Worker cuts at 1 MiB): plain bytes, stored it is not longer.
const PART_BYTES: u64 = cache_encoding::PART_BYTES as u64;
/// The most parts of one file: a file is at most [`cache::MOST_BLOB_BYTES`].
const MOST_PARTS: usize = (cache::MOST_BLOB_BYTES / PART_BYTES) as usize;
/// After an answer 429 (the rate limit of the host) no process asks it for this many seconds.
pub const LIMITED_BACK_OFF_S: u64 = 30;
/// The parts of one file are fetched at most this many at a time.
pub const PARALLEL_PARTS: usize = 8;
/// What a download is taken to run at, in bytes a second, until this machine has measured one (64 Mbit/s).
pub const DEFAULT_BYTES_PER_S: u64 = 8_000_000;
/// What a round of requests is taken to cost besides the bytes, in milliseconds, until this machine has measured one (the value of the first
/// run). The reader keeps the measured round time in the cache folder (`remote-round-ms`, see [`HttpStore::round_ms`]) and uses that.
pub const ROUND_MS: u64 = 80;
/// The most a measured round may be taken to cost, in milliseconds: a line that is slower than this has every entry left out by the rule anyway.
const MOST_ROUND_MS: u64 = 5_000;
/// What the checks of one entry cost (the signature, the digest of each file, the decoding), in milliseconds. Measured (SIMPLE4, the cold pass
/// of rust-fontconfig on vps2, 18 hits of the shared cache): 9.4 ms on average.
pub const CHECKS_MS: u64 = 10;
/// A download of fewer stored bytes than this tells no speed of the line.
const MEASURE_FROM_BYTES: u64 = 256 << 10;
/// The text the reply of a request that was not sent carries.
const MARKED_DOWN: &str = "no request is sent while the last one failed";

/// The shared cache of the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub url: String,
    pub seconds: u64,
}

/// Who asks the shared cache: how long it waits when `AZCI_CACHE_TIMEOUT_S` names no time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asker {
    /// A compile goes on without the answer, so it waits 4 seconds.
    Compile,
    /// `azci cache pull` has no other way to its entries, so it waits as long as a request may take.
    Pull,
}

impl Asker {
    fn seconds(self) -> u64 {
        match self {
            Asker::Compile => DEFAULT_SECONDS,
            Asker::Pull => MOST_SECONDS,
        }
    }
}

/// `AZCI_CACHE_TIMEOUT_S`: seconds, 1 to 30. A text that is no such number is said and replaced.
pub fn seconds_from(named: Option<&str>, asker: Asker) -> u64 {
    let unnamed = asker.seconds();
    let Some(text) = named.map(str::trim).filter(|t| !t.is_empty()) else { return unnamed };
    match text.parse::<u64>() {
        Ok(n) if (LEAST_SECONDS..=MOST_SECONDS).contains(&n) => n,
        Ok(n) => {
            let used = n.clamp(LEAST_SECONDS, MOST_SECONDS);
            eprintln!("AzCI: compile cache: AZCI_CACHE_TIMEOUT_S={text} is outside {LEAST_SECONDS} to {MOST_SECONDS}: {used} is used");
            used
        }
        Err(_) => {
            eprintln!("AzCI: compile cache: AZCI_CACHE_TIMEOUT_S={text} is no number of seconds: {unnamed} is used");
            unnamed
        }
    }
}

/// The remote of the environment: `AZCI_CACHE_REMOTE=off` (or `0`) has none; an address names one; without the variable it is
/// [`DEFAULT_URL`] in a build that holds the release key (a build without it could believe no answer of it).
pub fn remote_from(get: &dyn Fn(&str) -> Option<String>, release_key_is_there: bool) -> Option<Remote> {
    remote_for(Asker::Compile, get, release_key_is_there)
}

/// [`remote_from`] with the wait of `asker`.
pub fn remote_for(asker: Asker, get: &dyn Fn(&str) -> Option<String>, release_key_is_there: bool) -> Option<Remote> {
    let named = get("AZCI_CACHE_REMOTE").map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let url = match named.as_deref() {
        Some("off" | "0" | "none") => return None,
        Some(url) => url.to_string(),
        None if release_key_is_there => DEFAULT_URL.to_string(),
        None => return None,
    };
    match crate::cache_db::server_of(&url) {
        Ok(url) => Some(Remote { url, seconds: seconds_from(get("AZCI_CACHE_TIMEOUT_S").as_deref(), asker) }),
        Err(why) => {
            eprintln!("AzCI: compile cache: AZCI_CACHE_REMOTE: {why}; the shared cache is not used");
            None
        }
    }
}

/// The store of the remote, for a build in `dir`; `None` when no remote is set. The pool list is kept in the cache folder
/// and fetched from the remote only when `AZCI_CACHE_POOL_LIST` does not name a file of its own.
pub fn store_from(get: &dyn Fn(&str) -> Option<String>, dir: &Path, strict: bool) -> Option<HttpStore> {
    let release = cache_trust::release_key().ok();
    let remote = remote_from(get, release.is_some())?;
    let own_list = get("AZCI_CACHE_POOL_LIST").is_some_and(|v| !v.is_empty());
    let store = HttpStore::new(remote.clone(), dir, strict, release, !own_list).with_index();
    // a helper of this cache folder that is running holds the connection; one that is not is started for the builds that follow
    Some(match cache_helper::sender_for(get, dir, &remote) {
        Some(via) => store.with_sender(Box::new(via)),
        None => store,
    })
}

/// The line of `azci cache stats` for the requests of this machine to the shared cache, from `http.log` in the cache folder: how many, how
/// many made a connection of their own, and the milliseconds of the lookup of the name, of the connection (TCP and TLS) and of the wait
/// for the answer, on average, with the slowest wait. `None` while the log holds no request.
pub fn requests_line(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join("http.log")).ok()?;
    let sum = https::tally(&text);
    if sum.requests == 0 {
        return None;
    }
    let each = |total: f64| total / sum.requests as f64;
    Some(format!(
        "requests to the shared cache: {} ({} made their own connection, {} reused one, {} got no answer); on average {:.1} ms to look up the name, {:.1} ms to connect (TCP and TLS), {:.1} ms until the answer began (the slowest {:.1} ms)",
        sum.requests,
        sum.opened,
        sum.requests - sum.opened,
        sum.failed,
        each(sum.dns_ms),
        each(sum.connect_ms),
        each(sum.first_byte_ms),
        sum.slowest_first_byte_ms
    ))
}

/// The line of a reader when the shared cache is nearly full. `refused` is how many uploads of this machine the last `cache store` refused.
pub fn pressure_line(host: &str, percent: u64, refused: usize) -> String {
    let extra = if refused > 0 { format!(", {refused} of your uploads were refused (azci cache stats lists them)") } else { String::new() };
    format!("AzCI: {host} is {percent} percent full; entries that saved little time are evicted{extra}")
}

/// The host of an address, with the port when it has one.
pub fn host_of(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or(url).to_string()
}

/// Who sends the requests of a store.
pub trait Sender: Send + Sync {
    /// One request, with the policy of reaching the host: the first request waits three times the wait of the call, and a request that got
    /// no answer is made once more.
    fn send(&self, call: &Call) -> Result<Reply, String>;

    /// How long the host is to be left alone after a failure, when the sender knows (a helper that has seen it fail for a while).
    fn back_off_s(&self) -> Option<u64> {
        None
    }
}

/// The wrapper's own requests, on one agent that is kept.
pub struct Direct {
    client: https::Client,
    asked: AtomicBool,
}

impl Direct {
    pub fn new(client: https::Client) -> Direct {
        Direct { client, asked: AtomicBool::new(false) }
    }
}

impl Sender for Direct {
    fn send(&self, call: &Call) -> Result<Reply, String> {
        policy_send(&self.client, call, !self.asked.swap(true, Ordering::SeqCst))
    }
}

/// One request with the policy: when `first` is set the wait is three times the wait of the call (a host that was idle answers late); a
/// request that gets no answer, or a status of 500 or more, is made once more with what is left of its wait, so a host that is down costs
/// one wait and not two.
pub fn policy_send(client: &https::Client, call: &Call, first: bool) -> Result<Reply, String> {
    let wait = call.seconds * if first { FIRST_WAIT_FACTOR } else { 1 };
    let started = Instant::now();
    let mut asked = Call { seconds: wait, ..*call };
    let mut sent = client.send(&asked);
    if sent.as_ref().map_or(true, |reply| reply.status >= 500) {
        let left = wait.saturating_sub(started.elapsed().as_secs_f64().ceil() as u64);
        if left >= 1 {
            asked.seconds = left;
            sent = client.send(&asked);
        }
    }
    sent
}

/// What the list of the host says about one entry: the crate, the stored bytes and the compile time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexRow {
    pub crate_name: String,
    pub version: String,
    pub bytes: u64,
    pub compile_ms: u64,
}

/// The list of the entries of the pool (`/v2/index`) as a snapshot: the rows of each key, the second it was fetched, and whether it holds
/// every entry of the host (`complete`) or the first pages only. The host does not sign the list, so a reader uses it to leave requests out
/// and never to believe an entry: what a request brings still goes through the judgement of a lookup.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    pub fetched_at: u64,
    pub complete: bool,
    pub rows: HashMap<String, Vec<IndexRow>>,
}

impl Index {
    /// The rows of one page of the list (the text the host sent), added to this snapshot; the `next` of the page, or `None` on the last one.
    /// `Err` when the text is no page of the list.
    pub fn add_page(&mut self, text: &[u8]) -> Result<Option<String>, String> {
        let page: Value = serde_json::from_slice(text).map_err(|e| format!("the list of the shared cache is no JSON: {e}"))?;
        let rows = page.get("entries").and_then(Value::as_array).ok_or("the list of the shared cache has no entries array")?;
        for row in rows {
            let (Some(key), Some(crate_name)) = (row.get("key").and_then(Value::as_str), row.get("crate").and_then(Value::as_str)) else { continue };
            if !cache::valid_id(key) || crate_name.contains(['\t', '\n']) {
                continue;
            }
            let version = row.get("version").and_then(Value::as_str).unwrap_or("");
            if version.contains(['\t', '\n']) {
                continue;
            }
            let number = |name: &str| row.get(name).and_then(Value::as_u64).unwrap_or(0);
            self.rows.entry(key.to_string()).or_default().push(IndexRow {
                crate_name: crate_name.to_string(),
                version: version.to_string(),
                bytes: number("bytes"),
                compile_ms: number("compile_ms"),
            });
        }
        Ok(page.get("next").and_then(Value::as_str).map(str::to_string))
    }

    /// The text of the snapshot file: a head line, then one line for each row, the fields separated by tabs, the rows of a key in the order
    /// the host sent them.
    pub fn to_text(&self) -> String {
        let mut keys: Vec<&String> = self.rows.keys().collect();
        keys.sort();
        let mut text = format!("{INDEX_HEAD} {} {}\n", self.fetched_at, u8::from(self.complete));
        for key in keys {
            for row in &self.rows[key] {
                text.push_str(&format!("{key}\t{}\t{}\t{}\t{}\n", row.crate_name, row.version, row.bytes, row.compile_ms));
            }
        }
        text
    }

    /// The snapshot of a file; `None` for a text of another format or a line that does not read.
    pub fn from_text(text: &str) -> Option<Index> {
        let mut lines = text.lines();
        let head: Vec<&str> = lines.next()?.split(' ').collect();
        let [name, number, fetched_at, complete] = head[..] else { return None };
        if format!("{name} {number}") != INDEX_HEAD {
            return None;
        }
        let mut index = Index { fetched_at: fetched_at.parse().ok()?, complete: complete == "1", rows: HashMap::new() };
        for line in lines {
            let [key, crate_name, version, bytes, compile_ms] = line.split('\t').collect::<Vec<_>>()[..] else { return None };
            index.rows.entry(key.to_string()).or_default().push(IndexRow {
                crate_name: crate_name.to_string(),
                version: version.to_string(),
                bytes: bytes.parse().ok()?,
                compile_ms: compile_ms.parse().ok()?,
            });
        }
        Some(index)
    }
}

/// The shared cache, read over HTTPS.
pub struct HttpStore {
    remote: Remote,
    dir: PathBuf,
    strict: bool,
    release: Option<VerifyKeys>,
    manage_pool_list: bool,
    clock: Box<dyn Fn() -> u64>,
    /// Who sends the requests: the wrapper itself on one agent that is kept (its pool keeps the connections, the log is `http.log`), or the
    /// helper of this cache folder.
    sender: Box<dyn Sender>,
    down: Cell<bool>,
    pool_done: Cell<bool>,
    said: Cell<u32>,
    /// The sizes the entries of this run declare for their files: a part is read as long as the file says, and no longer.
    declared: RefCell<HashMap<String, u64>>,
    /// The entries left out because their files take longer to fetch than they took to compile, one line each.
    notes: RefCell<Vec<String>>,
    limited_said: Cell<bool>,
    /// Where the time of a lookup went in this store: the pool list, the request for the entries, the requests for the files, and the
    /// microseconds the decoding of the parts took (the parts decode side by side, so this is the work, not the wait).
    laps: Laps,
    decode_us: AtomicU64,
    /// The reader copies the entries of the host (`azci cache pull`): its requests for entries carry `pull=1`, which leaves the counts of the
    /// entries as they are, and an entry is taken however long its files take to fetch.
    pull: bool,
    /// The ecosystem whose entries this store reads: `rust` goes by the old path of the pool, the others by their own.
    ecosystem: String,
    /// The answers of requests that `look_ahead` sent at the same time, by path; a lookup takes its answer from here in place of a request.
    ahead: RefCell<HashMap<String, Result<Reply, String>>>,
    /// The snapshot of the list of entries, read or fetched once for this process (see [`HttpStore::ensure_index`]).
    index: RefCell<Option<Index>>,
    index_done: Cell<bool>,
    /// Whether the store reads the list of entries before it sends a request for entries (see [`HttpStore::with_index`]).
    use_index: bool,
}

fn read_number(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok().and_then(|t| t.trim().parse().ok())
}

impl HttpStore {
    pub fn new(remote: Remote, dir: &Path, strict: bool, release: Option<VerifyKeys>, manage_pool_list: bool) -> HttpStore {
        HttpStore {
            remote,
            dir: dir.to_path_buf(),
            strict,
            release,
            manage_pool_list,
            clock: Box::new(crate::clock::now_s),
            sender: Box::new(Direct::new(https::Client::new(0).logged(dir.join("http.log")))),
            down: Cell::new(false),
            pool_done: Cell::new(false),
            said: Cell::new(0),
            declared: RefCell::new(HashMap::new()),
            notes: RefCell::new(Vec::new()),
            limited_said: Cell::new(false),
            laps: Laps::default(),
            decode_us: AtomicU64::new(0),
            pull: false,
            ecosystem: cache::RUST.to_string(),
            ahead: RefCell::new(HashMap::new()),
            index: RefCell::new(None),
            index_done: Cell::new(false),
            use_index: false,
        }
    }

    /// The same store, deciding from the snapshot of the list of entries (see [`HttpStore::ensure_index`]) which requests for entries are
    /// worth making. The stores of a build ask for it; the stores of a pull and of other ecosystems read the entries as they are.
    pub fn with_index(mut self) -> HttpStore {
        self.use_index = true;
        self
    }

    /// The same store for a reader that copies the entries of the host.
    pub fn for_pull(mut self) -> HttpStore {
        self.pull = true;
        self
    }

    /// Brings the pool list of the cache folder up to date (once for this process, as a lookup does first).
    pub fn pool_ready(&self) {
        self.ensure_pool_list();
    }

    /// One page of the list of entries: the text the host sent after the entry `after` (the `next` of the page before; the first page when
    /// it is `None`), at most `limit` rows. `None` when the host has no such route.
    pub fn index_text(&self, after: Option<&str>, limit: usize) -> Result<Option<Vec<u8>>, String> {
        let cursor = after.map(|a| format!("&after={a}")).unwrap_or_default();
        let result = self.get(&format!("/v2/index?limit={limit}{cursor}"), MOST_INDEX_BYTES);
        let reply = self.soft(result)?;
        Ok(reply.map(|r| r.body))
    }

    /// The list of entries of the host as pages of one request each, up to [`MOST_INDEX_PAGES`]; `None` when the host sends no list or a page
    /// that does not read. `complete` says whether the last page was reached.
    fn fetch_index(&self) -> Option<Index> {
        let mut index = Index { fetched_at: self.now(), complete: false, rows: HashMap::new() };
        let mut after: Option<String> = None;
        for _ in 0..MOST_INDEX_PAGES {
            let text = self.index_text(after.as_deref(), INDEX_PAGE_ROWS).ok()??;
            match index.add_page(&text).ok()? {
                Some(next) => after = Some(next),
                None => {
                    index.complete = true;
                    return Some(index);
                }
            }
        }
        Some(index)
    }

    /// Reads the snapshot of the list from the cache folder, or fetches the list, once for this process: a snapshot younger than
    /// [`INDEX_REFRESH_S`] is read; an older one is fetched again, and one attempt in [`INDEX_RETRY_S`] seconds is made for all processes
    /// (they share the marker). While no fresh snapshot is there the one of before serves until it is [`INDEX_STALE_S`] old. A reader of
    /// another ecosystem, a pull and a host that is marked down or limited use none.
    fn ensure_index(&self) {
        if self.index_done.replace(true) || !self.use_index || self.pull || self.ecosystem != cache::RUST || self.marked_down() || self.marked_limited() {
            return;
        }
        let now = self.now();
        let kept = fs::read_to_string(self.index_path()).ok().and_then(|text| Index::from_text(&text));
        let age = |index: &Index| now.saturating_sub(index.fetched_at);
        if let Some(index) = kept.as_ref().filter(|index| age(index) < INDEX_REFRESH_S) {
            *self.index.borrow_mut() = Some(index.clone());
            return;
        }
        let tried = read_number(&self.index_marker());
        if !tried.is_some_and(|at| now < at + INDEX_RETRY_S) {
            let _ = crate::private::make_folder(&self.dir);
            let _ = crate::private::write(&self.index_marker(), now.to_string());
            if let Some(fetched) = self.fetch_index() {
                let _ = crate::fsio::write_whole(&self.index_path(), fetched.to_text().as_bytes());
                *self.index.borrow_mut() = Some(fetched);
                return;
            }
        }
        *self.index.borrow_mut() = kept.filter(|index| age(index) < INDEX_STALE_S);
    }

    /// The same store, its requests sent by `sender` (the helper of the cache folder).
    pub fn with_sender(mut self, sender: Box<dyn Sender>) -> HttpStore {
        self.sender = sender;
        self
    }

    /// The store as it reads the entries of one ecosystem: `/v2/entries/<ecosystem>/<key>`.
    pub fn for_ecosystem(mut self, ecosystem: &str) -> HttpStore {
        self.ecosystem = ecosystem.to_string();
        self
    }

    /// For tests: the time of the clock the markers go by.
    #[cfg(test)]
    pub fn with_clock(mut self, clock: Box<dyn Fn() -> u64>) -> HttpStore {
        self.clock = clock;
        self
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }

    /// How many lines this store has said (the unreachable line, the line over 80 percent, a refused pool list).
    #[cfg(test)]
    pub fn lines_said(&self) -> u32 {
        self.said.get()
    }

    fn say_line(&self, line: &str) {
        self.said.set(self.said.get() + 1);
        eprintln!("{line}");
    }

    fn down_marker(&self) -> PathBuf {
        self.dir.join("remote-down")
    }

    fn pressure_marker(&self) -> PathBuf {
        self.dir.join("remote-pressure")
    }

    fn checked_marker(&self) -> PathBuf {
        self.dir.join("pool-list.checked")
    }

    fn limited_marker(&self) -> PathBuf {
        self.dir.join("remote-limited")
    }

    fn rate_marker(&self) -> PathBuf {
        self.dir.join("remote-throughput")
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("remote-index")
    }

    fn index_marker(&self) -> PathBuf {
        self.dir.join("remote-index.checked")
    }

    fn round_marker(&self) -> PathBuf {
        self.dir.join("remote-round-ms")
    }

    /// What this machine measured for the time of one round of requests to the host, in milliseconds, or [`ROUND_MS`] before the first one.
    pub fn round_ms(&self) -> u64 {
        read_number(&self.round_marker()).filter(|v| *v > 0).unwrap_or(ROUND_MS).min(MOST_ROUND_MS)
    }

    /// One measured round (the wait for the answer of a request for entries) joins the value in the marker: three parts of the value before
    /// it and one of the new one, so a single slow answer moves the value a quarter of the way.
    fn note_round(&self, ms: u64) {
        let ms = ms.clamp(1, MOST_ROUND_MS);
        let next = match read_number(&self.round_marker()).filter(|v| *v > 0) {
            Some(before) => (before * 3 + ms).div_ceil(4),
            None => ms,
        };
        let _ = crate::private::make_folder(&self.dir);
        let _ = crate::private::write(&self.round_marker(), next.to_string());
    }

    /// Whether the host answered 429 a short while ago: no request goes out and the crates are compiled.
    fn marked_limited(&self) -> bool {
        self.limited_said.get() || read_number(&self.limited_marker()).is_some_and(|until| until > self.now())
    }

    /// The host answered 429 (its rate limit): the file in hand is not fetched, the crate is compiled, ONE line says so (by the process that
    /// first sees it), and for half a minute no process asks. Never an error: a limit is no failure of the build.
    fn limited(&self) {
        let first = !self.limited_said.replace(true);
        let now = self.now();
        let said_by_other = read_number(&self.limited_marker()).is_some_and(|until| until > now);
        let _ = crate::private::make_folder(&self.dir);
        let _ = crate::private::write(&self.limited_marker(), (now + LIMITED_BACK_OFF_S).to_string());
        if first && !said_by_other {
            self.say_line(&format!(
                "AzCI: {} answered 429 (too many requests): the file is not fetched and the crate is compiled; no request goes out for {LIMITED_BACK_OFF_S} seconds",
                host_of(&self.remote.url)
            ));
        }
    }

    /// What this machine measured for the speed of the host in bytes a second, or the default.
    fn bytes_per_s(&self) -> u64 {
        read_number(&self.rate_marker()).filter(|v| *v > 0).unwrap_or(DEFAULT_BYTES_PER_S)
    }

    /// Whether the last request of any process failed a short while ago, so that a compile goes on without the host. A pull asks all the same:
    /// it counts its failures itself and stops at the third in a row.
    pub fn marked_down(&self) -> bool {
        if self.pull {
            return false;
        }
        self.down.get() || read_number(&self.down_marker()).is_some_and(|until| until > self.now())
    }

    /// The failure of a request: said once (by the process that first finds the remote down) and remembered for a minute. A strict
    /// build neither says it nor remembers it: the failure is an error of the lookup.
    fn failed(&self, why: &str) {
        self.down.set(true);
        if self.strict {
            return;
        }
        let now = self.now();
        if read_number(&self.down_marker()).is_some_and(|until| until > now) {
            return;
        }
        let _ = crate::private::make_folder(&self.dir);
        // a helper that has seen the host fail for a while names a longer back-off than the first minute
        let seconds = self.sender.back_off_s().unwrap_or(BACK_OFF_S).max(BACK_OFF_S);
        let _ = crate::private::write(&self.down_marker(), (now + seconds).to_string());
        let why: String = why.chars().take(160).collect();
        self.say_line(&format!(
            "AzCI: {} was not reachable ({why}); the crates are compiled without it for the next {seconds} seconds",
            host_of(&self.remote.url)
        ));
    }

    /// The reader's line when the shared cache is nearly full: once for a run (the markers keep it quiet for ten minutes).
    fn note_fill(&self, reply: &Reply) {
        let Some(percent) = reply.header("x-azci-cache-fill").and_then(|v| v.trim().parse::<u64>().ok()) else { return };
        if percent < PRESSURE_PERCENT || self.strict {
            return;
        }
        let now = self.now();
        if read_number(&self.pressure_marker()).is_some_and(|until| until > now) {
            return;
        }
        let _ = crate::private::make_folder(&self.dir);
        let _ = crate::private::write(&self.pressure_marker(), (now + PRESSURE_QUIET_S).to_string());
        self.say_line(&pressure_line(&host_of(&self.remote.url), percent, cache_store::refused_count(&self.dir)));
    }

    /// One GET. `Ok(None)` is a 404; an error is a request that did not give an answer (it is said once, see `failed`).
    fn get(&self, path: &str, most: u64) -> Result<Option<Reply>, String> {
        if self.marked_down() {
            return Err(MARKED_DOWN.to_string());
        }
        if self.marked_limited() {
            return Ok(None);
        }
        let url = format!("{}{path}", self.remote.url);
        let call = Call { method: "GET", url: &url, headers: &[], body: None, seconds: self.remote.seconds, most, redirects: 0 };
        let ready = self.ahead.borrow_mut().remove(path);
        let sent = match ready {
            Some(sent) => sent,
            None => {
                let asked = Instant::now();
                let sent = self.sender.send(&call);
                // the answer of a request for entries is small, so the wait for it is the round time of the line
                if path.starts_with("/v2/entries/") && sent.as_ref().is_ok_and(|reply| reply.status < 500) {
                    self.note_round(asked.elapsed().as_millis() as u64);
                }
                sent
            }
        };
        let reply = match sent {
            Ok(reply) => reply,
            Err(why) => {
                self.failed(&why);
                return Err(why);
            }
        };
        self.note_fill(&reply);
        match reply.status {
            200 => Ok(Some(reply)),
            404 => Ok(None),
            429 => {
                self.limited();
                Ok(None)
            }
            status => {
                let why = format!("status {status}");
                self.failed(&why);
                Err(why)
            }
        }
    }

    /// A failure is an error only in a strict build; else the lookup goes on without the remote.
    fn soft<T: Default>(&self, result: Result<T, String>) -> Result<T, String> {
        match result {
            Err(why) if self.strict => Err(why),
            Err(_) => Ok(T::default()),
            Ok(value) => Ok(value),
        }
    }

    /// Brings the pool list of the cache folder up to date, once for this process: when there is none or it is older than an
    /// hour. What the remote sends is kept only when the release key of this build signed it and its serial is not lower than
    /// the one seen.
    fn ensure_pool_list(&self) {
        let started = Instant::now();
        self.ensure_pool_list_once();
        self.laps.add("pool_list", started);
    }

    fn ensure_pool_list_once(&self) {
        if !self.manage_pool_list || self.pool_done.replace(true) {
            return;
        }
        let Some(release) = &self.release else { return };
        let path = cache_trust::default_pool_path(&self.dir);
        let signature = cache_trust::signature_path(&path);
        let have = path.is_file() && signature.is_file();
        let checked = read_number(&self.checked_marker());
        let now = self.now();
        let due = match (have, checked) {
            (_, None) => true,
            (true, Some(at)) => now >= at + POOL_REFRESH_S,
            (false, Some(at)) => now >= at + POOL_RETRY_S,
        };
        if !due {
            return;
        }
        let _ = crate::private::make_folder(&self.dir);
        let _ = crate::private::write(&self.checked_marker(), now.to_string());
        let (Ok(Some(text)), Ok(Some(sig))) = (self.get("/v2/pool-list", MOST_POOL_LIST_BYTES as u64), self.get("/v2/pool-list.sig", 1 << 16)) else {
            return;
        };
        let seen = cache_trust::serial_floor(read_number(&self.dir.join("pool-epoch")).unwrap_or(0));
        match cache_trust::verify_pool_list(&text.body, &sig.body, release, seen) {
            Ok(_) => {
                if crate::fsio::write_whole(&signature, &sig.body).and_then(|()| crate::fsio::write_whole(&path, &text.body)).is_err() {
                    self.say_line(&format!("AzCI: {}: the pool list could not be kept in {}", host_of(&self.remote.url), self.dir.display()));
                }
            }
            Err(why) => self.say_line(&format!("AzCI: {}: the pool list it sent is refused: {why}", host_of(&self.remote.url))),
        }
    }

    /// The requests for the entries of all `keys`, sent at the same time on one thread each; the lookups that follow take the answers from
    /// `ahead`. A host that is marked down or limited gets none, and the answers of an earlier call that stayed unused are dropped.
    fn look_ahead_entries(&self, keys: &[&str]) {
        self.ahead.borrow_mut().clear();
        if keys.len() < 2 || self.marked_down() || self.marked_limited() {
            return;
        }
        let route = if self.ecosystem == cache::RUST { "pool" } else { self.ecosystem.as_str() };
        let flag = if self.pull { "?pull=1" } else { "" };
        let paths: Vec<String> = keys
            .iter()
            .filter(|key| cache::valid_id(key) && matches!(self.index_verdict(key), Verdict::Ask))
            .map(|key| format!("/v2/entries/{route}/{key}{flag}"))
            .collect();
        if paths.len() < 2 {
            return;
        }
        // the pool list first, once: the requests for the entries follow the request for the list
        self.ensure_pool_list();
        let asked = Instant::now();
        let urls: Vec<String> = paths.iter().map(|path| format!("{}{path}", self.remote.url)).collect();
        let (sender, seconds) = (&*self.sender, self.remote.seconds);
        let replies: Vec<Result<Reply, String>> = thread::scope(|scope| {
            let running: Vec<_> = urls
                .iter()
                .map(|url| {
                    scope.spawn(move || {
                        let call = Call { method: "GET", url, headers: &[], body: None, seconds, most: MOST_ENTRIES_BYTES, redirects: 0 };
                        sender.send(&call)
                    })
                })
                .collect();
            running.into_iter().map(|one| one.join().unwrap_or_else(|_| Err("a request ended in a panic".to_string()))).collect()
        });
        self.laps.add("entries_request", asked);
        if replies.iter().all(|reply| reply.as_ref().is_ok_and(|r| r.status < 500)) {
            self.note_round(asked.elapsed().as_millis() as u64);
        }
        let mut ahead = self.ahead.borrow_mut();
        for (path, reply) in paths.into_iter().zip(replies) {
            ahead.insert(path, reply);
        }
    }

    /// What the snapshot of the list says about a key before any request goes out: the host holds no entry under it (`Absent`, only when the
    /// snapshot holds every entry of the host), every entry under it saved less time than its fetch costs, entries request included
    /// (`Cheap`, with the line that says so), or the request is worth making (`Ask`, also when there is no snapshot).
    fn index_verdict(&self, key: &str) -> Verdict {
        self.ensure_index();
        let index = self.index.borrow();
        let Some(index) = index.as_ref() else { return Verdict::Ask };
        let Some(rows) = index.rows.get(key) else { return if index.complete { Verdict::Absent } else { Verdict::Ask } };
        let (rate, round) = (self.bytes_per_s(), self.round_ms());
        let mut first = None;
        for row in rows {
            // the stored bytes are never more than the plain ones, so this count of parts is the least the entry has
            let parts = row.bytes.div_ceil(PART_BYTES).max(1);
            let estimate = fetch_estimate_ms(row.bytes, parts, rate, round) + round;
            if row.compile_ms >= estimate {
                return Verdict::Ask;
            }
            first.get_or_insert_with(|| slow_note(&row.crate_name, &row.version, row.bytes, estimate, rate, row.compile_ms));
        }
        first.map_or(Verdict::Ask, Verdict::Cheap)
    }

    fn entries_of(&self, key: &str) -> Result<Vec<Entry>, String> {
        if !cache::valid_id(key) {
            return Ok(Vec::new());
        }
        match self.index_verdict(key) {
            Verdict::Ask => {}
            Verdict::Absent => return Ok(Vec::new()),
            Verdict::Cheap(note) => {
                self.notes.borrow_mut().push(note);
                return Ok(Vec::new());
            }
        }
        self.ensure_pool_list();
        // rustc entries keep the path of the pool (the alias of the ecosystem rust), so a host that was not changed yet answers them
        let route = if self.ecosystem == cache::RUST { "pool" } else { self.ecosystem.as_str() };
        let asked = Instant::now();
        let flag = if self.pull { "?pull=1" } else { "" };
        let got = self.get(&format!("/v2/entries/{route}/{key}{flag}"), MOST_ENTRIES_BYTES);
        self.laps.add("entries_request", asked);
        let Some(reply) = got? else { return Ok(Vec::new()) };
        let docs: Vec<Value> = serde_json::from_slice(&reply.body).map_err(|e| format!("the entries of {key} are not a JSON list: {e}"))?;
        // the bytes the host stores for each entry (its files, as zstd parts, and its document), in the order of the documents
        let stored: Vec<u64> = reply
            .header("x-azci-stored")
            .map(|list| list.split(',').filter_map(|n| n.trim().parse().ok()).collect())
            .unwrap_or_default();
        let mut entries: Vec<Entry> = Vec::new();
        for (at, doc) in docs.iter().enumerate().take(MOST_CANDIDATES) {
            let Ok(entry) = Entry::parse(&doc.to_string()) else { continue };
            if let Some(&bytes) = stored.get(at).filter(|_| !self.pull) {
                let parts: u64 = entry.outputs.iter().map(|o| o.size.div_ceil(PART_BYTES).max(1)).sum();
                let rate = self.bytes_per_s();
                let estimate = fetch_estimate_ms(bytes, parts, rate, self.round_ms());
                if estimate > entry.compile_ms {
                    // a hit that takes longer than the compile it saves is no hit: the crate is compiled and the log says why
                    self.notes.borrow_mut().push(slow_note(&entry.crate_name, &entry.version, bytes, estimate, rate, entry.compile_ms));
                    continue;
                }
            }
            entries.push(entry);
        }
        let mut declared = self.declared.borrow_mut();
        for output in entries.iter().flat_map(|e| e.outputs.iter()) {
            declared.insert(output.blob.clone(), output.size);
        }
        Ok(entries)
    }

    /// A file, part by part. The row of a part names its encoding and the plain bytes it holds; a part decodes into a buffer of that size,
    /// and when an entry of this run declared the size of the file, every part must have the size that follows from it. The first part
    /// says how many there are; the others are fetched [`PARALLEL_PARTS`] at a time. A 429 on any part ends the fetch of the file: it is
    /// not an error, the crate is compiled.
    fn blob_of(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        let asked = Instant::now();
        let got = self.blob_parts(id);
        self.laps.add("blobs_request", asked);
        got
    }

    fn blob_parts(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        if !cache::valid_id(id) {
            return Ok(None);
        }
        if self.marked_down() {
            return Err(MARKED_DOWN.to_string());
        }
        if self.marked_limited() {
            return Ok(None);
        }
        let started = Instant::now();
        let declared = self.declared.borrow().get(id).copied();
        let first = match fetch_part(&*self.sender, &self.remote, id, 0) {
            Ok(Got::Part(reply)) => reply,
            Ok(Got::Missing) => return Ok(None),
            Ok(Got::Limited) => {
                self.limited();
                return Ok(None);
            }
            Err(why) => {
                self.failed(&why);
                return Err(why);
            }
        };
        self.note_fill(&first);
        let parts = first.header("x-azci-parts").and_then(|p| p.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, MOST_PARTS);
        if let Some(size) = declared {
            let wanted = (size.div_ceil(PART_BYTES) as usize).max(1);
            if parts != wanted {
                return Err(self.refuse(id, 0, &format!("the file has {parts} parts, its entry says {size} bytes ({wanted} parts)")));
            }
        }
        let expected = |at: usize| match declared {
            Some(size) => Some(cache_encoding::plain_of(size, at)),
            None if at + 1 < parts => Some(cache_encoding::PART_BYTES),
            None => None,
        };
        let decode_us = &self.decode_us;
        let mut data: Vec<u8> = match decode_reply(&first, expected(0), decode_us) {
            Ok(bytes) => bytes,
            Err(why) => return Err(self.refuse(id, 0, &why)),
        };
        let mut stored_bytes = first.body.len() as u64;
        if parts > 1 {
            let next = AtomicUsize::new(1);
            let stop = AtomicBool::new(false);
            let slots: Mutex<Vec<Option<Result<(Vec<u8>, u64), Fail>>>> = Mutex::new((0..parts).map(|_| None).collect());
            let (sender, remote) = (&*self.sender, &self.remote);
            std::thread::scope(|scope| {
                for _ in 0..PARALLEL_PARTS.min(parts - 1) {
                    scope.spawn(|| {
                        while !stop.load(Ordering::SeqCst) {
                            let at = next.fetch_add(1, Ordering::SeqCst);
                            if at >= parts {
                                break;
                            }
                            let result = match fetch_part(sender, remote, id, at) {
                                Ok(Got::Part(reply)) => decode_reply(&reply, expected(at), decode_us).map(|bytes| (bytes, reply.body.len() as u64)).map_err(Fail::Refused),
                                Ok(Got::Missing) => Err(Fail::Missing),
                                Ok(Got::Limited) => Err(Fail::Limited),
                                Err(why) => Err(Fail::Failed(why)),
                            };
                            if result.is_err() {
                                stop.store(true, Ordering::SeqCst);
                            }
                            slots.lock().unwrap_or_else(|e| e.into_inner())[at] = Some(result);
                        }
                    });
                }
            });
            let slots = slots.into_inner().unwrap_or_else(|e| e.into_inner());
            for (at, slot) in slots.into_iter().enumerate().skip(1) {
                match slot {
                    Some(Ok((bytes, stored))) => {
                        data.extend_from_slice(&bytes);
                        stored_bytes += stored;
                    }
                    Some(Err(Fail::Limited)) => {
                        self.limited();
                        return Ok(None);
                    }
                    Some(Err(Fail::Missing)) => return Ok(None),
                    Some(Err(Fail::Refused(why))) => return Err(self.refuse(id, at, &why)),
                    Some(Err(Fail::Failed(why))) => {
                        self.failed(&why);
                        return Err(why);
                    }
                    None => return Ok(None),
                }
                if data.len() as u64 > cache::MOST_BLOB_BYTES {
                    return Err(format!("the file {id} is longer than {} bytes", cache::MOST_BLOB_BYTES));
                }
            }
        }
        // the speed of the line, for the estimate of the next entry: only a download big enough says something
        let ms = started.elapsed().as_millis().max(1) as u64;
        if stored_bytes >= MEASURE_FROM_BYTES {
            let _ = crate::private::make_folder(&self.dir);
            let _ = crate::private::write(&self.rate_marker(), (stored_bytes * 1000 / ms).max(1).to_string());
        }
        Ok(Some(data))
    }

    /// The one line a refused part is said in, and the error of the lookup.
    fn refuse(&self, id: &str, at: usize, why: &str) -> String {
        let line = format!("{}: the file {id}, part {at}, is refused: {why}", host_of(&self.remote.url));
        self.say_line(&format!("AzCI: {line}"));
        line
    }
}

/// What one request for a part of a file gave.
enum Got {
    Part(Reply),
    Missing,
    Limited,
}

/// Why a part of a file was not got.
enum Fail {
    Limited,
    Missing,
    Refused(String),
    Failed(String),
}

/// One GET of a part, by what a thread needs alone: no state of the store, so parts can be fetched side by side.
fn fetch_part(sender: &dyn Sender, remote: &Remote, id: &str, at: usize) -> Result<Got, String> {
    let url = format!("{}/v2/blobs/{id}/{at}", remote.url);
    let call = Call { method: "GET", url: &url, headers: &[], body: None, seconds: remote.seconds, most: PART_BYTES + 1024, redirects: 0 };
    let reply = sender.send(&call)?;
    match reply.status {
        200 => Ok(Got::Part(reply)),
        404 => Ok(Got::Missing),
        429 => Ok(Got::Limited),
        status => Err(format!("status {status}")),
    }
}

/// The plain bytes of the answer for a part: its encoding and the size it says it holds come from the headers, the size must be
/// the one the file needs when that is known, and the decoder writes no more than that.
fn decode_reply(reply: &Reply, expected: Option<usize>, decode_us: &AtomicU64) -> Result<Vec<u8>, String> {
    let started = Instant::now();
    let decoded = decode_reply_bytes(reply, expected);
    decode_us.fetch_add(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX), Ordering::Relaxed);
    decoded
}

fn decode_reply_bytes(reply: &Reply, expected: Option<usize>) -> Result<Vec<u8>, String> {
    let encoding = reply.header("x-azci-encoding").map_or(cache_encoding::IDENTITY, str::trim);
    // a part that names no size holds what it has, if it is stored plain
    let plain = match reply.header("x-azci-plain-size").map(|p| p.trim().parse::<usize>()) {
        Some(Ok(n)) => n,
        Some(Err(_)) => return Err("the size of the part is no number".to_string()),
        None if encoding == cache_encoding::IDENTITY => reply.body.len(),
        None => return Err("the part names no size".to_string()),
    };
    if let Some(expected) = expected {
        if plain != expected {
            return Err(format!("the part says it holds {plain} bytes, the file needs {expected} here"));
        }
    }
    cache_encoding::decode(encoding, &reply.body, plain)
}

/// What the snapshot of the list says about a key (see [`HttpStore::index_verdict`]).
enum Verdict {
    Ask,
    Absent,
    Cheap(String),
}

/// The line for an entry that is left out because its fetch takes longer than the compile it saves.
fn slow_note(crate_name: &str, version: &str, bytes: u64, estimate_ms: u64, bytes_per_s: u64, compile_ms: u64) -> String {
    format!(
        "{crate_name} {version}: {:.1} MiB stored, about {:.1} s to fetch at {:.1} MiB/s, the compile took {:.1} s",
        bytes as f64 / 1_048_576.0,
        estimate_ms as f64 / 1000.0,
        bytes_per_s as f64 / 1_048_576.0,
        compile_ms as f64 / 1000.0
    )
}

/// How long the files of a hit take to fetch once its entry is in hand, in milliseconds: the stored bytes at the speed of the line, a round of
/// requests (`round_ms` each) for each [`PARALLEL_PARTS`] parts, and the checks of the entry ([`CHECKS_MS`]).
pub fn fetch_estimate_ms(stored_bytes: u64, parts: u64, bytes_per_s: u64, round_ms: u64) -> u64 {
    stored_bytes.saturating_mul(1000) / bytes_per_s.max(1) + parts.div_ceil(PARALLEL_PARTS as u64) * round_ms + CHECKS_MS
}

impl CacheStore for HttpStore {
    fn label(&self) -> String {
        host_of(&self.remote.url)
    }

    fn place(&self) -> Place {
        Place::Internet
    }

    fn look_ahead(&self, keys: &[&str]) {
        self.look_ahead_entries(keys);
    }

    fn entry(&self, key: &str) -> Result<Option<Entry>, String> {
        Ok(self.entries(key)?.into_iter().next())
    }

    fn entries(&self, key: &str) -> Result<Vec<Entry>, String> {
        let result = self.entries_of(key);
        self.soft(result)
    }

    fn blob(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        let result = self.blob_of(id);
        self.soft(result)
    }

    fn take_times(&self) -> Vec<(&'static str, f64)> {
        self.laps.add_us("decode_cpu", u128::from(self.decode_us.swap(0, Ordering::Relaxed)));
        self.laps.take()
    }

    fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *self.notes.borrow_mut())
    }
}

#[cfg(test)]
#[path = "cache_http_test.rs"]
mod tests;
