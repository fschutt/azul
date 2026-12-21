//! The answers of an app that the proxy keeps (`[app_cache]` of `sdt.toml`): a page that the app made for a visitor who is not logged in
//! is kept in memory and given to the next visitors without asking the app, for `ttl`; after it, for `stale_while_revalidate`, the kept
//! page is still given while one request in the background asks the app for a new one.
//!
//! What is kept: the answer `200` to a `GET` that has no `Authorization`, only cookies that `allow_cookies` names, no path of `bypass` and
//! no query key of `bypass_query`, when the answer sets no cookie, says nothing of `private`, `no-store` or `no-cache`, is not compressed,
//! varies at most by `Accept-Encoding` and fits in `max_entry_kb`. The key is the scheme, the host, the version, the path and the query
//! without the keys of `ignore_query`, sorted. Nothing is kept while a share of two versions is on (the answer depends on the visitor).
//!
//! What drops it: any request that changes something (a method other than `GET`, `HEAD` and `OPTIONS`) that the app answers with a status
//! under 400 drops every page of the site, and so does a new version (each look and each store names the version). The cache of a site
//! holds at most `max_mb`, and at most `max_variants_per_path` keys of one path; the oldest page goes first.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{self, Write},
    sync::{Arc, Mutex, PoisonError},
};

use azlin_sdt::{
    pattern::Pattern,
    sitemeta_run::{glob_matches, AppCache as Rule},
};
use azrun::http::Request;

/// The key of a page, made by [`key`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    text: String,
    path: String,
    version: u64,
}

impl Key {
    /// The text of the key (`https|host|version|/path?query`).
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The key of a request whose answer may be kept, or `None` when the answer belongs to this visitor (a login, a cookie that is not
/// allowed, a path or a query key that bypasses).
#[must_use]
pub fn key(rule: &Rule, request: &Request, version: u64, secure: bool) -> Option<Key> {
    if request.method != "GET" || request.header("Authorization").is_some() {
        return None;
    }
    for cookies in request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("cookie")).map(|(_, value)| value) {
        for part in cookies.split(';') {
            let name = part.split_once('=').map_or(part, |(name, _)| name).trim();
            if !name.is_empty() && !rule.allow_cookies.iter().any(|allowed| glob_matches(allowed, name)) {
                return None;
            }
        }
    }
    let path = request.path();
    if rule.bypass.iter().any(|pattern| Pattern::parse(pattern).is_ok_and(|pattern| pattern.matches(path).is_some())) {
        return None;
    }
    let mut kept: Vec<&str> = Vec::new();
    for pair in request.query().split('&').filter(|pair| !pair.is_empty()) {
        let name = pair.split_once('=').map_or(pair, |(name, _)| name);
        if rule.bypass_query.iter().any(|pattern| glob_matches(pattern, name)) {
            return None;
        }
        if !rule.ignore_query.iter().any(|pattern| glob_matches(pattern, name)) {
            kept.push(pair);
        }
    }
    kept.sort_unstable();
    let host = request.header("Host").unwrap_or_default().to_ascii_lowercase();
    let scheme = if secure { "https" } else { "http" };
    Some(Key { text: format!("{scheme}|{host}|{version}|{path}?{}", kept.join("&")), path: path.to_string(), version })
}

/// Whether the whole answer `bytes` (head and body, as the relay wrote it) may be given to other visitors.
#[must_use]
pub fn storable(bytes: &[u8]) -> bool {
    let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") else { return false };
    let Ok(head) = std::str::from_utf8(&bytes[..end]) else { return false };
    let mut lines = head.split("\r\n");
    if !lines.next().is_some_and(|status| status.starts_with("HTTP/1.1 200 ")) {
        return false;
    }
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { return false };
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim().to_ascii_lowercase());
        let refused = match name.as_str() {
            "set-cookie" | "content-encoding" => true,
            "cache-control" => ["private", "no-store", "no-cache"].iter().any(|word| value.contains(word)),
            "vary" => value.split(',').map(str::trim).any(|part| part != "accept-encoding"),
            _ => false,
        };
        if refused {
            return false;
        }
    }
    true
}

/// The answer with the line `Age: N` after its status line.
#[must_use]
pub fn with_age(bytes: &[u8], age: u64) -> Vec<u8> {
    let at = bytes.windows(2).position(|window| window == b"\r\n").map_or(bytes.len(), |at| at + 2);
    let mut out = Vec::with_capacity(bytes.len() + 16);
    out.extend_from_slice(&bytes[..at]);
    out.extend_from_slice(format!("Age: {age}\r\n").as_bytes());
    out.extend_from_slice(&bytes[at..]);
    out
}

/// What a look found.
#[derive(Debug, PartialEq, Eq)]
pub enum Look {
    /// A page that is younger than `ttl`.
    Fresh { bytes: Arc<[u8]>, age: u64 },
    /// A page within `stale_while_revalidate`; `refresh` is true for the one request that asks the app for a new one.
    Stale { bytes: Arc<[u8]>, age: u64, refresh: bool },
    /// No page: ask the app.
    Miss,
}

struct Entry {
    path: String,
    stored: u64,
    bytes: Arc<[u8]>,
}

/// Optional proxy-wide memory budget hook for an app cache.
/// Called outside the cache's own mutex to avoid lock-ordering cycles during eviction.
pub trait Budget: Send + Sync {
    /// Reserves `bytes` for `host`, reclaiming lower-priority buffers if needed. Returns `false` if refused.
    fn reserve(&self, host: &str, bytes: u64) -> bool;
    /// Releases `bytes` previously reserved for `host`.
    fn release(&self, host: &str, bytes: u64);
}

#[derive(Default)]
struct Inner {
    /// The version the pages are of; a look or a store for another one drops them.
    version: Option<u64>,
    entries: HashMap<String, Entry>,
    /// The keys, the oldest first.
    order: VecDeque<String>,
    bytes: usize,
    refreshing: HashSet<String>,
    /// The version that is live for everybody, as the loop of the site said last ([`Cache::live`]).
    live: Option<u64>,
    /// The last version whose `warm` paths were fetched (or are being fetched).
    warmed: Option<u64>,
    /// Whether a fetch of the `warm` paths runs now: one at a time.
    warming: bool,
    /// What the fetches of the `warm` paths found, for the log of the loop of the site ([`Cache::take_notes`]).
    notes: Vec<String>,
    /// Optional proxy-wide memory budget hook and the host name it accounts under.
    budget: Option<(String, Arc<dyn Budget>)>,
    /// How often the pages were dropped by a change ([`Cache::purge`]).
    purges: u64,
}

/// The most notes of the warm fetches that wait for the log; more are dropped.
const MOST_NOTES: usize = 8;

impl Inner {
    fn clear(&mut self) -> (usize, usize) {
        let count = self.entries.len();
        let freed = self.bytes;
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
        self.refreshing.clear();
        (count, freed)
    }

    fn for_version(&mut self, version: u64) -> usize {
        if self.version != Some(version) {
            let (_, freed) = self.clear();
            self.version = Some(version);
            return freed;
        }
        0
    }

    fn remove(&mut self, key: &str) -> usize {
        if let Some(entry) = self.entries.remove(key) {
            let freed = entry.bytes.len();
            self.bytes = self.bytes.saturating_sub(freed);
            self.order.retain(|have| have != key);
            return freed;
        }
        0
    }
}

/// The pages of one site.
#[derive(Default)]
pub struct Cache {
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (pages, bytes) = self.size();
        f.debug_struct("Cache").field("pages", &pages).field("bytes", &bytes).finish()
    }
}

impl Cache {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Attaches a proxy-wide memory budget hook for `host`.
    pub fn set_budget(&self, host: impl Into<String>, budget: Arc<dyn Budget>) {
        self.lock().budget = Some((host.into(), budget));
    }

    /// Evicts oldest entries (FIFO) until at least `target_bytes` are freed or the cache is empty.
    /// Does not invoke the global budget hook (the caller accounts for reclaimed bytes directly).
    /// Returns `(evicted_count, freed_bytes)`.
    pub fn evict_bytes(&self, target_bytes: usize) -> (usize, usize) {
        if target_bytes == 0 {
            return (0, 0);
        }
        let mut inner = self.lock();
        let mut count = 0usize;
        let mut freed = 0usize;
        while freed < target_bytes {
            let Some(oldest) = inner.order.pop_front() else { break };
            if let Some(entry) = inner.entries.remove(&oldest) {
                let len = entry.bytes.len();
                inner.bytes = inner.bytes.saturating_sub(len);
                freed = freed.saturating_add(len);
                count += 1;
            }
        }
        (count, freed)
    }

    /// The page of `key` at the time `now`.
    pub fn look(&self, rule: &Rule, key: &Key, now: u64) -> Look {
        let (result, released, hook) = {
            let mut inner = self.lock();
            let mut released = inner.for_version(key.version);
            let Some(entry) = inner.entries.get(&key.text) else {
                let hook = (released > 0).then(|| inner.budget.clone()).flatten();
                return self.finish_look(Look::Miss, released, hook);
            };
            let age = now.saturating_sub(entry.stored);
            let bytes = Arc::clone(&entry.bytes);
            if age < rule.ttl {
                let hook = (released > 0).then(|| inner.budget.clone()).flatten();
                (Look::Fresh { bytes, age }, released, hook)
            } else if age < rule.ttl.saturating_add(rule.stale_while_revalidate) {
                let refresh = inner.refreshing.insert(key.text.clone());
                let hook = (released > 0).then(|| inner.budget.clone()).flatten();
                (Look::Stale { bytes, age, refresh }, released, hook)
            } else {
                released = released.saturating_add(inner.remove(&key.text));
                let hook = (released > 0).then(|| inner.budget.clone()).flatten();
                (Look::Miss, released, hook)
            }
        };
        self.finish_look(result, released, hook)
    }

    fn finish_look(&self, result: Look, released: usize, hook: Option<(String, Arc<dyn Budget>)>) -> Look {
        if let Some((host, budget)) = hook {
            budget.release(&host, released as u64);
        }
        result
    }

    /// Keeps the answer `bytes` for `key` when it may be kept ([`storable`]) and fits. Returns whether it was kept. Only a look changes the
    /// version of the pages: a page of another version than the last look's (a refresh or a warm fetch that ended after a switch) is not kept,
    /// so it cannot drop the pages of the version that visitors get now.
    pub fn store(&self, rule: &Rule, key: &Key, bytes: Vec<u8>, now: u64) -> bool {
        let entry_cap = usize::try_from(rule.max_entry_kb.saturating_mul(1024)).unwrap_or(usize::MAX);
        let total_cap = usize::try_from(rule.max_mb.saturating_mul(1024 * 1024)).unwrap_or(usize::MAX);
        let len = bytes.len();
        let (hook, released) = {
            let mut inner = self.lock();
            inner.refreshing.remove(&key.text);
            if len > entry_cap || len > total_cap || !storable(&bytes) {
                return false;
            }
            if inner.version.is_some_and(|version| version != key.version) {
                return false;
            }
            let mut released = inner.for_version(key.version);
            released = released.saturating_add(inner.remove(&key.text));
            let variants = usize::try_from(rule.max_variants_per_path).unwrap_or(usize::MAX).max(1);
            while inner.entries.values().filter(|entry| entry.path == key.path).count() >= variants {
                let Some(oldest) = inner.order.iter().find(|have| inner.entries.get(*have).is_some_and(|entry| entry.path == key.path)).cloned() else { break };
                released = released.saturating_add(inner.remove(&oldest));
            }
            while inner.bytes.saturating_add(len) > total_cap {
                let Some(oldest) = inner.order.front().cloned() else { break };
                released = released.saturating_add(inner.remove(&oldest));
            }
            let Some(hook) = inner.budget.clone() else {
                inner.bytes += len;
                inner.order.push_back(key.text.clone());
                inner.entries.insert(key.text.clone(), Entry { path: key.path.clone(), stored: now, bytes: bytes.into() });
                return true;
            };
            (hook, released)
        };
        // Global budget reservation happens outside `self.inner` so eviction can never deadlock.
        let (host, budget) = hook;
        if released > 0 {
            budget.release(&host, released as u64);
        }
        if !budget.reserve(&host, len as u64) {
            return false;
        }
        let mut inner = self.lock();
        if inner.version.is_some_and(|version| version != key.version) {
            drop(inner);
            budget.release(&host, len as u64);
            return false;
        }
        let mut extra_released = inner.remove(&key.text);
        let variants = usize::try_from(rule.max_variants_per_path).unwrap_or(usize::MAX).max(1);
        while inner.entries.values().filter(|entry| entry.path == key.path).count() >= variants {
            let Some(oldest) = inner.order.iter().find(|have| inner.entries.get(*have).is_some_and(|entry| entry.path == key.path)).cloned() else { break };
            extra_released = extra_released.saturating_add(inner.remove(&oldest));
        }
        while inner.bytes.saturating_add(len) > total_cap {
            let Some(oldest) = inner.order.front().cloned() else { break };
            extra_released = extra_released.saturating_add(inner.remove(&oldest));
        }
        inner.bytes += len;
        inner.order.push_back(key.text.clone());
        inner.entries.insert(key.text.clone(), Entry { path: key.path.clone(), stored: now, bytes: bytes.into() });
        drop(inner);
        if extra_released > 0 {
            budget.release(&host, extra_released as u64);
        }
        true
    }

    /// A refresh of `key` that ended without a page to keep: the next look may start another.
    pub fn release(&self, key: &Key) {
        self.lock().refreshing.remove(&key.text);
    }

    /// Drops every page; returns how many there were.
    pub fn purge(&self) -> usize {
        let (count, freed, hook) = {
            let mut inner = self.lock();
            let (count, freed) = inner.clear();
            inner.purges = inner.purges.wrapping_add(1);
            let hook = (freed > 0).then(|| inner.budget.clone()).flatten();
            (count, freed, hook)
        };
        if let Some((host, budget)) = hook {
            budget.release(&host, freed as u64);
        }
        count
    }

    /// A number that is another one after each [`Cache::purge`]. An answer that the app began before a change and that is stored after it
    /// is of the time before: who stores one compares the number from before the request, and drops the pages when it is another.
    #[must_use]
    pub fn purges(&self) -> u64 {
        self.lock().purges
    }

    /// How many pages and bytes are kept.
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        let inner = self.lock();
        (inner.entries.len(), inner.bytes)
    }

    /// The loop of the site says that `version` is live for everybody now (the runner has switched to it and no share is on).
    pub fn live(&self, version: u64) {
        self.lock().live = Some(version);
    }

    /// Whether `version` is the one that [`Cache::live`] named last.
    #[must_use]
    pub fn is_live(&self, version: u64) -> bool {
        self.lock().live == Some(version)
    }

    /// [`Cache::store`] for a warm fetch: the page of the version that is live for everybody is kept, and the pages of an older version are
    /// dropped (no visitor has asked for the new one yet, so no look has switched the version). A page of any other version is not kept.
    pub fn store_live(&self, rule: &Rule, key: &Key, bytes: Vec<u8>, now: u64) -> bool {
        let (released, hook) = {
            let mut inner = self.lock();
            if inner.live != Some(key.version) {
                return false;
            }
            let released = inner.for_version(key.version);
            let hook = (released > 0).then(|| inner.budget.clone()).flatten();
            (released, hook)
        };
        if let Some((host, budget)) = hook {
            budget.release(&host, released as u64);
        }
        self.store(rule, key, bytes, now)
    }

    /// Whether the `warm` paths of `version` are to be fetched now: once for each version, and never while a fetch of them runs.
    pub fn claim_warm(&self, version: u64) -> bool {
        let mut inner = self.lock();
        if inner.warming || inner.warmed == Some(version) {
            return false;
        }
        inner.warmed = Some(version);
        inner.warming = true;
        true
    }

    /// The fetch of the `warm` paths ended; `note` is its line for the log.
    pub fn warm_done(&self, note: String) {
        let mut inner = self.lock();
        inner.warming = false;
        if inner.notes.len() < MOST_NOTES {
            inner.notes.push(note);
        }
    }

    /// The lines of the warm fetches that ended since the last call.
    pub fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().notes)
    }
}

/// Whether a request with this method changes something, so that a good answer to it drops the pages of the site.
#[must_use]
pub fn changes(method: &str) -> bool {
    !matches!(method, "GET" | "HEAD" | "OPTIONS")
}

/// A writer that passes the answer on (to the visitor) and keeps a copy of it up to `cap` bytes; `over` says the copy was given up.
pub struct Keep<'a> {
    pub inner: Option<&'a mut dyn Write>,
    pub copy: Vec<u8>,
    pub cap: usize,
    pub over: bool,
}

impl<'a> Keep<'a> {
    #[must_use]
    pub fn new(inner: Option<&'a mut dyn Write>, cap: usize) -> Keep<'a> {
        Keep { inner, copy: Vec::new(), cap, over: false }
    }

    fn hold(&mut self, part: &[u8]) {
        if self.over {
            return;
        }
        if self.copy.len().saturating_add(part.len()) > self.cap {
            self.over = true;
            self.copy = Vec::new();
        } else {
            self.copy.extend_from_slice(part);
        }
    }
}

impl Write for Keep<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = match self.inner.as_mut() {
            Some(inner) => inner.write(buf)?,
            None => buf.len(),
        };
        self.hold(&buf[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.as_mut().map_or(Ok(()), |inner| inner.flush())
    }
}

#[cfg(test)]
#[path = "appcache_test.rs"]
mod tests;
