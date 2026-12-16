//! cache.azlin.io as a store of the compile cache: it only reads. It is a place on the internet, so it is not trusted: everything
//! it answers is judged (signature, pool list, quorum, file digests, see `cache_trust.rs`) before a file is written here.
//!
//! A read from it must never hold a build up. Each request has a short timeout (`AZCI_CACHE_TIMEOUT_S`, 4 s by default, 1 to 30). When
//! one fails, the crate is compiled, ONE line says that cache.azlin.io was not reachable, and the next minute no process asks
//! it again (a marker file in the cache folder; cargo starts a process for each crate, so a flag in memory would not hold). A
//! build whose cache is down costs one timeout, not one for each crate.
//!
//! No entry or file is written to it from here: `put_entry` and `put_blob` are no-ops, because the only way in is `azci cache store`.

use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
};

use azul_crypto::sig::VerifyKeys;
use serde_json::Value;

use crate::{
    cache::{self, CacheStore, Entry},
    cache_store,
    cache_trust::{self, MOST_CANDIDATES, MOST_POOL_LIST_BYTES},
    https::{self, Call, Reply},
};

/// Where the shared cache is when `AZCI_CACHE_REMOTE` does not say.
pub const DEFAULT_URL: &str = "https://cache.azlin.io";
/// The time one request may take, in seconds, without `AZCI_CACHE_TIMEOUT_S`.
pub const DEFAULT_SECONDS: u64 = 4;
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
/// A part of a file is at most this long (the Worker cuts at 1 MiB).
const PART_BYTES: u64 = 1 << 20;
/// The most parts of one file: a file is at most [`cache::MOST_BLOB_BYTES`].
const MOST_PARTS: usize = (cache::MOST_BLOB_BYTES / PART_BYTES) as usize;
/// The text the reply of a request that was not sent carries.
const MARKED_DOWN: &str = "no request is sent while the last one failed";

/// The shared cache of the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub url: String,
    pub seconds: u64,
}

/// `AZCI_CACHE_TIMEOUT_S`: seconds, 1 to 30. A text that is no such number is said and replaced.
pub fn seconds_from(named: Option<&str>) -> u64 {
    let Some(text) = named.map(str::trim).filter(|t| !t.is_empty()) else { return DEFAULT_SECONDS };
    match text.parse::<u64>() {
        Ok(n) if (LEAST_SECONDS..=MOST_SECONDS).contains(&n) => n,
        Ok(n) => {
            let used = n.clamp(LEAST_SECONDS, MOST_SECONDS);
            eprintln!("AzCI: compile cache: AZCI_CACHE_TIMEOUT_S={text} is outside {LEAST_SECONDS} to {MOST_SECONDS}: {used} is used");
            used
        }
        Err(_) => {
            eprintln!("AzCI: compile cache: AZCI_CACHE_TIMEOUT_S={text} is no number of seconds: {DEFAULT_SECONDS} is used");
            DEFAULT_SECONDS
        }
    }
}

/// The remote of the environment: `AZCI_CACHE_REMOTE=off` (or `0`) has none; an address names one; without the variable it is
/// [`DEFAULT_URL`] in a build that holds the release key (a build without it could believe no answer of it).
pub fn remote_from(get: &dyn Fn(&str) -> Option<String>, release_key_is_there: bool) -> Option<Remote> {
    let named = get("AZCI_CACHE_REMOTE").map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let url = match named.as_deref() {
        Some("off" | "0" | "none") => return None,
        Some(url) => url.to_string(),
        None if release_key_is_there => DEFAULT_URL.to_string(),
        None => return None,
    };
    match crate::cache_db::server_of(&url) {
        Ok(url) => Some(Remote { url, seconds: seconds_from(get("AZCI_CACHE_TIMEOUT_S").as_deref()) }),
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
    Some(HttpStore::new(remote, dir, strict, release, !own_list))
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

/// The shared cache, read over HTTPS.
pub struct HttpStore {
    remote: Remote,
    dir: PathBuf,
    strict: bool,
    release: Option<VerifyKeys>,
    manage_pool_list: bool,
    clock: Box<dyn Fn() -> u64>,
    down: Cell<bool>,
    pool_done: Cell<bool>,
    said: Cell<u32>,
}

fn read_number(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok().and_then(|t| t.trim().parse().ok())
}

/// A file written whole or not at all: the new name is taken only when the bytes are down.
fn write_whole(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".part{}", std::process::id()));
    let part = PathBuf::from(name);
    fs::write(&part, data)?;
    fs::rename(&part, path)
}

impl HttpStore {
    pub fn new(remote: Remote, dir: &Path, strict: bool, release: Option<VerifyKeys>, manage_pool_list: bool) -> HttpStore {
        HttpStore {
            remote,
            dir: dir.to_path_buf(),
            strict,
            release,
            manage_pool_list,
            clock: Box::new(cache::now_s),
            down: Cell::new(false),
            pool_done: Cell::new(false),
            said: Cell::new(0),
        }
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

    /// Whether the last request of any process failed a short while ago.
    pub fn marked_down(&self) -> bool {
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
        let _ = fs::create_dir_all(&self.dir);
        let _ = fs::write(self.down_marker(), (now + BACK_OFF_S).to_string());
        let why: String = why.chars().take(160).collect();
        self.say_line(&format!(
            "AzCI: {} was not reachable ({why}); the crates are compiled without it for the next {BACK_OFF_S} seconds",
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
        let _ = fs::create_dir_all(&self.dir);
        let _ = fs::write(self.pressure_marker(), (now + PRESSURE_QUIET_S).to_string());
        self.say_line(&pressure_line(&host_of(&self.remote.url), percent, cache_store::refused_count(&self.dir)));
    }

    /// One GET. `Ok(None)` is a 404; an error is a request that did not give an answer (it is said once, see `failed`).
    fn get(&self, path: &str, most: u64) -> Result<Option<Reply>, String> {
        if self.marked_down() {
            return Err(MARKED_DOWN.to_string());
        }
        let url = format!("{}{path}", self.remote.url);
        let call = Call { method: "GET", url: &url, headers: &[], body: None, seconds: self.remote.seconds, most, redirects: 0 };
        let reply = match https::send(&call) {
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
        let _ = fs::create_dir_all(&self.dir);
        let _ = fs::write(self.checked_marker(), now.to_string());
        let (Ok(Some(text)), Ok(Some(sig))) = (self.get("/v2/pool-list", MOST_POOL_LIST_BYTES as u64), self.get("/v2/pool-list.sig", 1 << 16)) else {
            return;
        };
        let seen = read_number(&self.dir.join("pool-epoch")).unwrap_or(0);
        match cache_trust::verify_pool_list(&text.body, &sig.body, release, seen) {
            Ok(_) => {
                if write_whole(&signature, &sig.body).and_then(|()| write_whole(&path, &text.body)).is_err() {
                    self.say_line(&format!("AzCI: {}: the pool list could not be kept in {}", host_of(&self.remote.url), self.dir.display()));
                }
            }
            Err(why) => self.say_line(&format!("AzCI: {}: the pool list it sent is refused: {why}", host_of(&self.remote.url))),
        }
    }

    fn entries_of(&self, key: &str) -> Result<Vec<Entry>, String> {
        if !cache::valid_id(key) {
            return Ok(Vec::new());
        }
        self.ensure_pool_list();
        let Some(reply) = self.get(&format!("/v2/entries/pool/{key}"), MOST_ENTRIES_BYTES)? else { return Ok(Vec::new()) };
        let docs: Vec<Value> = serde_json::from_slice(&reply.body).map_err(|e| format!("the entries of {key} are not a JSON list: {e}"))?;
        Ok(docs.iter().take(MOST_CANDIDATES).filter_map(|doc| Entry::parse(&doc.to_string()).ok()).collect())
    }

    fn blob_of(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        if !cache::valid_id(id) {
            return Ok(None);
        }
        let mut data: Vec<u8> = Vec::new();
        let mut parts = 1usize;
        let mut at = 0usize;
        while at < parts {
            let Some(reply) = self.get(&format!("/v2/blobs/{id}/{at}"), PART_BYTES + 1024)? else { return Ok(None) };
            if at == 0 {
                parts = reply.header("x-azci-parts").and_then(|p| p.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, MOST_PARTS);
            }
            data.extend_from_slice(&reply.body);
            if data.len() as u64 > cache::MOST_BLOB_BYTES {
                return Err(format!("the file {id} is longer than {} bytes", cache::MOST_BLOB_BYTES));
            }
            at += 1;
        }
        Ok(Some(data))
    }
}

impl CacheStore for HttpStore {
    fn label(&self) -> String {
        host_of(&self.remote.url)
    }

    fn trusted(&self) -> bool {
        false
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

    fn put_blob(&self, _id: &str, _data: &[u8]) -> Result<(), String> {
        Ok(())
    }

    fn put_entry(&self, _key: &str, _entry: &Entry) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "cache_http_test.rs"]
mod tests;
