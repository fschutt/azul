//! Proxy-wide in-memory caching control plane: the pinned site list (`control/pinned.txt`),
//! live memory pool accounting across all sites, surge headroom enforcement, and LRU eviction.
//!
//! Pinned sites keep their file index and eligible static body buffers resident in memory inside
//! `pin_budget_bytes = total_memory_bytes - effective_headroom_bytes`, and their static bodies
//! are never evicted. When unpinned memory pressure exceeds `total_memory_bytes`, eviction runs
//! in strict order:
//!
//! 1. The pages of the apps of unpinned sites (the ones asked for least recently first)
//! 2. Unpinned sites' `previous` body buffers (`without_bodies()`)
//! 3. Unpinned sites' live body buffers (LRU site first, keeping the index in RAM so bodies serve from disk)
//! 4. Last resort: the pages of the apps of pinned sites
//!
//! Pinned sites' static bodies are never evicted. A page of an app cache makes room among the app caches only (passes 1 and 4).
//!
//! Lock discipline: `MemoryPool`'s internal mutex is never held while calling into `Shared` or
//! `kept::Kept`, so eviction and cache reservation cannot deadlock.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, Weak},
    time::SystemTime,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    limits::Limits as SdtLimits,
    sitemeta::{Mode as SiteMode, Options as SiteOptions},
};

use crate::{
    kept,
    limits::Limits,
    server::Shared,
    site::{index_memory, COMPLETE_FILE, ETAG_BYTES, META_FILE, PIN_FILE_BYTES, PIN_SMALL_BYTES, SITE_HEADER},
    status::{MemoryStatus, SiteMemory},
    store::{valid_site_name, Store},
};

pub use crate::status::{MemoryStatus as ProxyMemoryStatus, SiteMemory as ProxySiteMemory};

/// The first line of `control/pinned.txt`.
pub const PINNED_HEADER: &str = "azproxy-pinned 1";
/// The most sites that may be pinned in memory at once.
pub const MAX_PINNED_SITES: usize = 256;
/// The most bytes of `control/pinned.txt` that are read.
const MAX_PINNED_BYTES: u64 = 128 * 1024;

fn control_dir(store: &Store) -> PathBuf {
    store.proxy_root().join("control")
}

/// The path of `control/pinned.txt` inside the proxy root.
#[must_use]
pub fn pinned_file(store: &Store) -> PathBuf {
    control_dir(store).join("pinned.txt")
}

/// The modification time of `control/pinned.txt`, if it exists.
#[must_use]
pub fn pinned_modified(store: &Store) -> Option<SystemTime> {
    fs::metadata(pinned_file(store)).and_then(|meta| meta.modified()).ok()
}

/// The sorted, unique list of host names pinned in memory (`control/pinned.txt`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinnedList {
    hosts: Vec<String>,
}

impl PinnedList {
    #[must_use]
    pub fn new() -> PinnedList {
        PinnedList::default()
    }

    #[must_use]
    pub fn contains(&self, host: &str) -> bool {
        self.hosts.binary_search_by(|have| have.as_str().cmp(host)).is_ok()
    }

    #[must_use]
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.hosts.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty()
    }

    /// Sets whether `host` is pinned. Keeps the list sorted and unique. Returns whether the list changed.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for an invalid host name, or a refusal (2) when pinning would pass [`MAX_PINNED_SITES`].
    pub fn set(&mut self, host: &str, pinned: bool) -> Result<bool, Failure> {
        if !valid_site_name(host) {
            return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and .")));
        }
        match self.hosts.binary_search_by(|have| have.as_str().cmp(host)) {
            Ok(_) if pinned => Ok(false),
            Err(_) if !pinned => Ok(false),
            Ok(at) => {
                self.hosts.remove(at);
                Ok(true)
            }
            Err(at) => {
                if self.hosts.len() >= MAX_PINNED_SITES {
                    return Err(Failure::new(
                        exit::REFUSED,
                        "pinned-full",
                        format!("this proxy has {MAX_PINNED_SITES} pinned sites already, the most it takes"),
                    ));
                }
                self.hosts.insert(at, host.to_string());
                Ok(true)
            }
        }
    }

    /// Removes `host` if present. Returns whether it was present.
    pub fn remove(&mut self, host: &str) -> bool {
        match self.hosts.binary_search_by(|have| have.as_str().cmp(host)) {
            Ok(at) => {
                self.hosts.remove(at);
                true
            }
            Err(_) => false,
        }
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = format!("{PINNED_HEADER}\n");
        for host in &self.hosts {
            out.push_str(host);
            out.push('\n');
        }
        out
    }

    /// Reads the text of `control/pinned.txt`.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a damaged file, duplicate host, invalid host name, or too many hosts.
    pub fn parse(text: &str) -> Result<PinnedList, Failure> {
        let damaged = |why: String| Failure::config("pinned-damaged", format!("control/pinned.txt is damaged ({why})"));
        let mut lines = text.lines();
        if lines.next() != Some(PINNED_HEADER) {
            return Err(damaged(format!("the first line is not {PINNED_HEADER:?}")));
        }
        let mut hosts: Vec<String> = Vec::new();
        for line in lines {
            if !valid_site_name(line) {
                return Err(damaged(format!("{line:?} is not a host name")));
            }
            if hosts.len() >= MAX_PINNED_SITES {
                return Err(damaged(format!("more than {MAX_PINNED_SITES} pinned sites")));
            }
            if hosts.iter().any(|have| have == line) {
                return Err(damaged(format!("{line} is listed twice")));
            }
            hosts.push(line.to_string());
        }
        hosts.sort();
        Ok(PinnedList { hosts })
    }

    /// Reads `control/pinned.txt` of the proxy owning `store`. No file means an empty list.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a damaged file, or an IO failure (74).
    pub fn load(store: &Store) -> Result<PinnedList, Failure> {
        PinnedList::load_file(&pinned_file(store))
    }

    /// Reads a pinned list from `path`. No file means an empty list.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a damaged file, or an IO failure (74).
    pub fn load_file(path: &Path) -> Result<PinnedList, Failure> {
        if !path.is_file() {
            return Ok(PinnedList::default());
        }
        let bytes = perm::read_capped(path, MAX_PINNED_BYTES)?;
        let text = String::from_utf8(bytes).map_err(|_| Failure::config("pinned-damaged", format!("{} is not text", path.display())))?;
        PinnedList::parse(&text)
    }

    /// Writes `control/pinned.txt` atomically with mode 0600.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        perm::make_private_dir(&control_dir(store))?;
        self.save_file(&pinned_file(store))
    }

    /// Writes this list to `path` atomically with mode 0600.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save_file(&self, path: &Path) -> Result<(), Failure> {
        perm::write_file(path, self.to_text().as_bytes(), 0o600, true)
    }

    /// Locks `control/pinned.lock`, loads the list, runs `change`, and writes back atomically if `change` returns `Ok`.
    ///
    /// # Errors
    ///
    /// An IO failure (74), a config failure (78) for a damaged file, or whatever `change` returns.
    pub fn update<T>(store: &Store, change: impl FnOnce(&mut PinnedList) -> Result<T, Failure>) -> Result<(PinnedList, T), Failure> {
        perm::make_private_dir(&control_dir(store))?;
        let file = pinned_file(store);
        let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&file)).map_err(|error| Failure::new(exit::IO, "io", error.detail))?;
        let mut list = PinnedList::load_file(&file)?;
        let out = change(&mut list)?;
        list.save_file(&file)?;
        Ok((list, out))
    }
}

/// Formats a refusal sentence for exceeding the pinned memory budget (`pin-budget-exceeded`).
#[must_use]
pub fn pin_budget_error(limits: &Limits, required_bytes: u64, other_pinned_bytes: u64) -> Failure {
    let budget = limits.pin_budget_bytes();
    let remaining = budget.saturating_sub(other_pinned_bytes);
    Failure::new(
        exit::REFUSED,
        "pin-budget-exceeded",
        format!(
            "pinning requires {required_bytes} bytes, leaving {remaining} bytes in the pinned budget ({budget} bytes from memory-mb={} minus surge-headroom-mb={}): raise memory-mb, lower surge-headroom-mb, or unpin another site (pin-budget-exceeded)",
            limits.memory_mb, limits.surge_headroom_mb
        ),
    )
}

/// Formats a refusal sentence when the proxy's total memory pool cannot admit an unpinned site's index (`memory-full`).
#[must_use]
pub fn memory_full_error(limits: &Limits, required_bytes: u64, remaining_bytes: u64) -> Failure {
    Failure::new(
        exit::REFUSED,
        "memory-full",
        format!(
            "loading requires {required_bytes} bytes, leaving {remaining_bytes} bytes of memory-mb={} (surge-headroom-mb={}): raise memory-mb or remove a site (memory-full)",
            limits.memory_mb, limits.surge_headroom_mb
        ),
    )
}

/// Measures `(index_bytes, eligible_body_bytes)` of a decoded version folder without hashing or loading file bodies.
/// Returns `(0, 0)` when the folder cannot be inspected as a valid version.
#[must_use]
pub fn measure_version_memory(dir: &Path) -> (u64, u64) {
    if dir.join(COMPLETE_FILE).exists() {
        measure_zip_version(dir).unwrap_or((0, 0))
    } else {
        measure_first_version(dir).unwrap_or((0, 0))
    }
}

fn measure_zip_version(dir: &Path) -> Option<(u64, u64)> {
    let limits = SdtLimits::hard();
    let meta_bytes = perm::read_capped(&dir.join(META_FILE), limits.meta_bytes as u64).ok()?;
    let text = std::str::from_utf8(&meta_bytes).ok()?;
    let meta = azlin_sdt::sitemeta::parse(text, &SiteOptions { mode: SiteMode::Built, program_version: env!("CARGO_PKG_VERSION").to_string() }, &limits).ok()?;
    let generated = meta.generated?;
    let index_bytes = index_memory(generated.files.iter().filter_map(|(name, _)| name.strip_prefix("files")).map(|path| (path.len(), azlin_sdt::path::content_type(path).len(), ETAG_BYTES)));
    let with_copy: HashSet<&str> = generated.files.iter().filter_map(|(name, _)| name.strip_prefix("variants/")).filter_map(|rest| rest.split_once('/').map(|(_, path)| path)).collect();
    let mut bodies: u64 = 0;
    let mut number: usize = 0;
    let mut by_name: BTreeMap<&str, usize> = BTreeMap::new();
    for (name, _) in &generated.files {
        if let Some(path) = name.strip_prefix("files") {
            let size = fs::metadata(dir.join("f").join(number.to_string())).ok().map_or(0, |meta| meta.len());
            let rel = path.strip_prefix('/').unwrap_or(path);
            if size <= PIN_FILE_BYTES && (size <= PIN_SMALL_BYTES || !with_copy.contains(rel)) {
                bodies = bodies.saturating_add(size);
            }
            by_name.insert(path, number);
            number += 1;
        } else if let Some(rest) = name.strip_prefix("variants/") {
            let Some((kind, path)) = rest.split_once('/') else { continue };
            let key = format!("/{path}");
            let Some(&num) = by_name.get(key.as_str()) else { continue };
            if !matches!(kind, "br" | "gzip") {
                continue;
            }
            let size = fs::metadata(dir.join("v").join(kind).join(num.to_string())).ok().map_or(0, |meta| meta.len());
            bodies = bodies.saturating_add(size);
        }
    }
    Some((index_bytes, bodies))
}

fn measure_first_version(dir: &Path) -> Option<(u64, u64)> {
    let text = std::str::from_utf8(&perm::read_capped(&dir.join("site.idx"), 64 * 1024 * 1024).ok()?).ok()?.to_string();
    let mut lines = text.lines();
    if lines.next() != Some(SITE_HEADER) {
        return None;
    }
    let mut rows: Vec<(usize, usize, usize)> = Vec::new();
    for line in lines {
        let parts: Vec<&str> = line.split('\t').collect();
        if let ["file", _, _, etag, _, content_type, path] = parts.as_slice() {
            rows.push((path.len(), content_type.len(), etag.len()));
        }
    }
    // First-form versions never pin body buffers in memory.
    Some((index_memory(rows.into_iter()), 0))
}

/// Estimates eligible body buffer bytes directly from an open `.sdt` container index (before decoding).
#[must_use]
pub fn estimate_sdt_body_bytes(file: &azlin_sdt::sdtfile::SdtFile) -> u64 {
    let with_copy: HashSet<&str> = file
        .index
        .entries
        .iter()
        .filter_map(|entry| match entry.part {
            azlin_sdt::zip::Part::Variant(azlin_sdt::zip::Variant::Br | azlin_sdt::zip::Variant::Gzip) => Some(entry.path.as_str()),
            _ => None,
        })
        .collect();
    let mut bodies: u64 = 0;
    for entry in &file.index.entries[2..] {
        match entry.part {
            azlin_sdt::zip::Part::File => {
                if entry.unpacked <= PIN_FILE_BYTES && (entry.unpacked <= PIN_SMALL_BYTES || !with_copy.contains(entry.path.as_str())) {
                    bodies = bodies.saturating_add(entry.unpacked);
                }
            }
            azlin_sdt::zip::Part::Variant(azlin_sdt::zip::Variant::Br | azlin_sdt::zip::Variant::Gzip) => {
                bodies = bodies.saturating_add(entry.unpacked);
            }
            _ => {}
        }
    }
    bodies
}

/// Sums `(index_bytes + eligible_body_bytes)` of every pinned site on `proxy` other than `exclude_host`.
#[must_use]
pub fn other_pinned_bytes(proxy: &Store, pinned: &PinnedList, exclude_host: Option<&str>) -> u64 {
    let mut total: u64 = 0;
    for host in pinned.hosts() {
        if exclude_host == Some(host.as_str()) {
            continue;
        }
        let Ok(site_store) = proxy.site(host) else { continue };
        let Ok(Some(dir)) = site_store.current() else { continue };
        let (index_bytes, body_bytes) = measure_version_memory(&dir);
        total = total.saturating_add(index_bytes).saturating_add(body_bytes);
    }
    total
}

/// Sums `(index_bytes + eligible_body_bytes)` of all sites currently in `pinned`.
#[must_use]
pub fn total_pinned_bytes(proxy: &Store, pinned: &PinnedList) -> u64 {
    other_pinned_bytes(proxy, pinned, None)
}

#[derive(Default)]
struct SiteAccount {
    pinned: bool,
    index_bytes: u64,
    body_bytes: u64,
    app_cache_bytes: u64,
    last_hit: u64,
    shared: Option<Weak<Shared>>,
}

struct PoolInner {
    total_bytes: u64,
    surge_headroom_bytes: u64,
    pin_budget_bytes: u64,
    evictions: u64,
    sites: BTreeMap<String, SiteAccount>,
}

impl PoolInner {
    fn pinned_used(&self) -> u64 {
        self.sites.values().filter(|s| s.pinned).map(|s| s.index_bytes.saturating_add(s.body_bytes)).sum()
    }

    fn unpinned_used(&self) -> u64 {
        self.sites.values().filter(|s| !s.pinned).map(|s| s.index_bytes.saturating_add(s.body_bytes)).sum()
    }

    fn app_cache_used(&self) -> u64 {
        self.sites.values().map(|s| s.app_cache_bytes).sum()
    }

    fn total_used(&self) -> u64 {
        self.sites.values().map(|s| s.index_bytes.saturating_add(s.body_bytes).saturating_add(s.app_cache_bytes)).sum()
    }
}

/// Proxy-wide memory accounting and LRU eviction coordinator.
pub struct MemoryPool {
    inner: Mutex<PoolInner>,
}

impl std::fmt::Debug for MemoryPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.lock();
        f.debug_struct("MemoryPool")
            .field("total_bytes", &inner.total_bytes)
            .field("surge_headroom_bytes", &inner.surge_headroom_bytes)
            .field("pin_budget_bytes", &inner.pin_budget_bytes)
            .field("pinned_used", &inner.pinned_used())
            .field("unpinned_used", &inner.unpinned_used())
            .field("app_cache_used", &inner.app_cache_used())
            .field("evictions", &inner.evictions)
            .finish()
    }
}

impl Default for MemoryPool {
    fn default() -> MemoryPool {
        MemoryPool::new(&Limits::default())
    }
}

impl MemoryPool {
    #[must_use]
    pub fn new(limits: &Limits) -> MemoryPool {
        MemoryPool::from_bytes(limits.total_memory_bytes(), limits.effective_headroom_bytes())
    }

    #[must_use]
    pub fn from_bytes(total_bytes: u64, surge_headroom_bytes: u64) -> MemoryPool {
        let headroom = surge_headroom_bytes.min(total_bytes);
        MemoryPool {
            inner: Mutex::new(PoolInner {
                total_bytes,
                surge_headroom_bytes: headroom,
                pin_budget_bytes: total_bytes.saturating_sub(headroom),
                evictions: 0,
                sites: BTreeMap::new(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PoolInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.lock().total_bytes
    }

    #[must_use]
    pub fn surge_headroom_bytes(&self) -> u64 {
        self.lock().surge_headroom_bytes
    }

    #[must_use]
    pub fn pin_budget_bytes(&self) -> u64 {
        self.lock().pin_budget_bytes
    }

    #[must_use]
    pub fn evictions(&self) -> u64 {
        self.lock().evictions
    }

    #[must_use]
    pub fn is_pinned_site(&self, host: &str) -> bool {
        self.lock().sites.get(host).is_some_and(|site| site.pinned)
    }

    #[must_use]
    pub fn pinned_used_bytes(&self) -> u64 {
        self.lock().pinned_used()
    }

    #[must_use]
    pub fn unpinned_used_bytes(&self) -> u64 {
        self.lock().unpinned_used()
    }

    #[must_use]
    pub fn app_cache_used_bytes(&self) -> u64 {
        self.lock().app_cache_used()
    }

    #[must_use]
    pub fn used_bytes(&self) -> u64 {
        self.lock().total_used()
    }

    /// Registers a running site with the pool.
    pub fn register(&self, host: &str, pinned: bool, shared: &Arc<Shared>) {
        shared.set_pinned(pinned);
        let (index_bytes, body_bytes) = shared.memory_usage();
        let app_cache_bytes = shared.kept.size().1 as u64;
        let last_hit = shared.last_hit();
        let mut inner = self.lock();
        let account = inner.sites.entry(host.to_string()).or_default();
        account.pinned = pinned;
        account.index_bytes = index_bytes;
        account.body_bytes = body_bytes;
        account.app_cache_bytes = app_cache_bytes;
        account.last_hit = last_hit;
        account.shared = Some(Arc::downgrade(shared));
    }

    /// Removes a site that stopped running.
    pub fn unregister(&self, host: &str) {
        self.lock().sites.remove(host);
    }

    /// Updates a site's pinned flag in the pool (and on its `Shared`, if still alive).
    pub fn set_pinned(&self, host: &str, pinned: bool) {
        let shared = {
            let mut inner = self.lock();
            let account = inner.sites.entry(host.to_string()).or_default();
            account.pinned = pinned;
            account.shared.as_ref().and_then(Weak::upgrade)
        };
        if let Some(shared) = shared {
            shared.set_pinned(pinned);
        }
    }

    /// Reconciles the pinned flag of every registered site against `pinned`.
    pub fn sync_pinned(&self, pinned: &PinnedList) {
        let updates: Vec<(String, bool, Option<Arc<Shared>>)> = {
            let mut inner = self.lock();
            inner
                .sites
                .iter_mut()
                .map(|(host, account)| {
                    let want = pinned.contains(host);
                    account.pinned = want;
                    (host.clone(), want, account.shared.as_ref().and_then(Weak::upgrade))
                })
                .collect()
        };
        for (_, want, shared) in updates {
            if let Some(shared) = shared {
                shared.set_pinned(want);
            }
        }
    }

    /// Records explicit `(index_bytes, body_bytes)` for `host` (e.g., before swapping a site or in unit tests).
    pub fn set_site_usage(&self, host: &str, index_bytes: u64, body_bytes: u64) {
        let mut inner = self.lock();
        let account = inner.sites.entry(host.to_string()).or_default();
        account.index_bytes = index_bytes;
        account.body_bytes = body_bytes;
    }

    /// Records a cache hit timestamp for LRU eviction ordering. A site that is not registered (it was removed a moment ago) is left alone.
    pub fn touch(&self, host: &str, now: u64) {
        if let Some(account) = self.lock().sites.get_mut(host) {
            account.last_hit = account.last_hit.max(now);
        }
    }

    /// How many body bytes the site may load without taking any other site's: for a site whose bodies were evicted, once there is room again.
    #[must_use]
    pub fn free_room(&self, host: &str) -> u64 {
        self.refresh_from_shared();
        let inner = self.lock();
        let bodies = inner.sites.get(host).map_or(0, |site| site.body_bytes);
        inner.total_bytes.saturating_sub(inner.total_used().saturating_sub(bodies))
    }

    /// Refreshes accounting from every registered site's live `Shared` state without holding the pool lock across `Shared` locks.
    pub fn refresh_from_shared(&self) {
        let handles: Vec<(String, Option<Arc<Shared>>)> = self.lock().sites.iter().map(|(host, account)| (host.clone(), account.shared.as_ref().and_then(Weak::upgrade))).collect();
        let mut readings: Vec<(String, u64, u64, u64, u64)> = Vec::with_capacity(handles.len());
        for (host, shared) in handles {
            let Some(shared) = shared else { continue };
            let (index_bytes, body_bytes) = shared.memory_usage();
            let app_cache_bytes = shared.kept.size().1 as u64;
            let last_hit = shared.last_hit();
            readings.push((host, index_bytes, body_bytes, app_cache_bytes, last_hit));
        }
        let mut inner = self.lock();
        for (host, index_bytes, body_bytes, app_cache_bytes, last_hit) in readings {
            if let Some(account) = inner.sites.get_mut(&host) {
                account.index_bytes = index_bytes;
                account.body_bytes = body_bytes;
                account.app_cache_bytes = app_cache_bytes;
                if last_hit > account.last_hit {
                    account.last_hit = last_hit;
                }
            }
        }
    }

    /// Checks whether pinning `required_bytes` for `host` fits within `limits.pin_budget_bytes()`.
    ///
    /// # Errors
    ///
    /// `pin-budget-exceeded` (exit 2) naming `memory-mb`, `surge-headroom-mb`, required bytes, and remaining headroom.
    pub fn check_pin_admission(&self, limits: &Limits, host: &str, required_bytes: u64) -> Result<(), Failure> {
        let other_pinned: u64 = self.lock().sites.iter().filter(|(name, s)| name.as_str() != host && s.pinned).map(|(_, s)| s.index_bytes.saturating_add(s.body_bytes)).sum();
        if other_pinned.saturating_add(required_bytes) > limits.pin_budget_bytes() {
            return Err(pin_budget_error(limits, required_bytes, other_pinned));
        }
        Ok(())
    }

    /// Computes how many body bytes a site may load right now without exceeding `total_bytes`, evicting lower-priority buffers if
    /// needed. `sizes` is what [`measure_version_memory`] says of the version: no more is asked for (and evicted) than it holds.
    pub fn budget_for_site(&self, host: &str, pinned: bool, sizes: (u64, u64), limits: &Limits) -> u64 {
        let (index_bytes, body_bytes) = sizes;
        self.refresh_from_shared();
        if pinned {
            let other_pinned: u64 = self.lock().sites.iter().filter(|(name, s)| name.as_str() != host && s.pinned).map(|(_, s)| s.index_bytes.saturating_add(s.body_bytes)).sum();
            let remaining = limits.pin_budget_bytes().saturating_sub(other_pinned).saturating_sub(index_bytes);
            let _ = self.evict_for(index_bytes.saturating_add(remaining.min(body_bytes)), Some(host));
            return remaining;
        }
        let share_cap = limits.pin_bytes(index_bytes).min(body_bytes);
        let used_other: u64 = self.lock().sites.iter().filter(|(name, _)| name.as_str() != host).map(|(_, s)| s.index_bytes.saturating_add(s.body_bytes).saturating_add(s.app_cache_bytes)).sum();
        let needed = used_other.saturating_add(index_bytes).saturating_add(share_cap).saturating_sub(self.total_bytes());
        if needed > 0 {
            let _ = self.evict_for(needed, Some(host));
        }
        let after_other: u64 = self.lock().sites.iter().filter(|(name, _)| name.as_str() != host).map(|(_, s)| s.index_bytes.saturating_add(s.body_bytes).saturating_add(s.app_cache_bytes)).sum();
        self.total_bytes().saturating_sub(after_other).saturating_sub(index_bytes).min(share_cap)
    }

    /// Evicts up to `needed` bytes (stopping once `used + needed <= total_bytes` or no evictable bytes remain)
    /// in strict priority order:
    /// 1. the pages of the apps of unpinned sites (oldest site first, least recently asked for first),
    /// 2. unpinned sites' `previous` body buffers,
    /// 3. unpinned sites' live body buffers (LRU site first, index stays in RAM),
    /// 4. last resort: the pages of the apps of pinned sites.
    ///
    /// Pinned sites' static bodies are never evicted.
    /// Returns the total bytes reclaimed.
    pub fn evict_for(&self, needed: u64, exclude_host: Option<&str>) -> u64 {
        self.evict(needed, exclude_host, true)
    }

    /// [`MemoryPool::evict_for`]; without `bodies` only the pages of the app caches go (passes 1 and 4): a page of an app is never worth
    /// the files of a site.
    fn evict(&self, needed: u64, exclude_host: Option<&str>, bodies: bool) -> u64 {
        if needed == 0 {
            return 0;
        }
        self.refresh_from_shared();
        let mut reclaimed: u64 = 0;

        let surplus = || -> u64 {
            let inner = self.lock();
            inner.total_used().saturating_add(needed).saturating_sub(inner.total_bytes)
        };
        if surplus() == 0 {
            return 0;
        }

        // Snapshot candidates ordered by LRU (lowest last_hit first, then host name for determinism).
        let snapshot = |want_pinned: bool| -> Vec<(String, Arc<Shared>)> {
            let mut rows: Vec<(u64, String, Arc<Shared>)> = {
                let inner = self.lock();
                inner
                    .sites
                    .iter()
                    .filter(|(host, account)| account.pinned == want_pinned && exclude_host != Some(host.as_str()))
                    .filter_map(|(host, account)| account.shared.as_ref().and_then(Weak::upgrade).map(|shared| (account.last_hit, host.clone(), shared)))
                    .collect()
            };
            rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            rows.into_iter().map(|(_, host, shared)| (host, shared)).collect()
        };

        // Pass 1: unpinned sites' app_cache.
        let unpinned = snapshot(false);
        for (host, shared) in &unpinned {
            let want = surplus();
            if want == 0 {
                return reclaimed;
            }
            let (count, freed) = shared.kept.evict_bytes(want as usize);
            if freed > 0 {
                let freed = freed as u64;
                reclaimed = reclaimed.saturating_add(freed);
                let mut inner = self.lock();
                inner.evictions = inner.evictions.saturating_add(count as u64);
                if let Some(account) = inner.sites.get_mut(host) {
                    account.app_cache_bytes = account.app_cache_bytes.saturating_sub(freed);
                }
            }
        }

        // Pass 2: unpinned sites' previous body buffers.
        for (host, shared) in unpinned.iter().filter(|_| bodies) {
            if surplus() == 0 {
                return reclaimed;
            }
            let freed = shared.drop_previous_bodies();
            if freed > 0 {
                reclaimed = reclaimed.saturating_add(freed);
                let (index_bytes, body_bytes) = shared.memory_usage();
                let mut inner = self.lock();
                inner.evictions = inner.evictions.saturating_add(1);
                if let Some(account) = inner.sites.get_mut(host) {
                    account.index_bytes = index_bytes;
                    account.body_bytes = body_bytes;
                }
            }
        }

        // Pass 3: unpinned sites' live body buffers (LRU site first; index stays resident).
        for (host, shared) in unpinned.iter().filter(|_| bodies) {
            if surplus() == 0 {
                return reclaimed;
            }
            let freed = shared.unpin_bodies();
            if freed > 0 {
                reclaimed = reclaimed.saturating_add(freed);
                let (index_bytes, body_bytes) = shared.memory_usage();
                let mut inner = self.lock();
                inner.evictions = inner.evictions.saturating_add(1);
                if let Some(account) = inner.sites.get_mut(host) {
                    account.index_bytes = index_bytes;
                    account.body_bytes = body_bytes;
                }
            }
        }

        // Pass 4 (last resort): pinned sites' app_cache. NEVER evict pinned static bodies.
        let pinned = snapshot(true);
        for (host, shared) in &pinned {
            let want = surplus();
            if want == 0 {
                return reclaimed;
            }
            let (count, freed) = shared.kept.evict_bytes(want as usize);
            if freed > 0 {
                let freed = freed as u64;
                reclaimed = reclaimed.saturating_add(freed);
                let mut inner = self.lock();
                inner.evictions = inner.evictions.saturating_add(count as u64);
                if let Some(account) = inner.sites.get_mut(host) {
                    account.app_cache_bytes = account.app_cache_bytes.saturating_sub(freed);
                }
            }
        }

        reclaimed
    }

    /// Produces a live [`MemoryStatus`] snapshot for `<proxy_root>/memory.txt`.
    #[must_use]
    pub fn snapshot(&self, now: u64) -> MemoryStatus {
        self.refresh_from_shared();
        let inner = self.lock();
        let sites: Vec<SiteMemory> = inner
            .sites
            .iter()
            .map(|(host, account)| SiteMemory {
                host: host.clone(),
                pinned: account.pinned,
                index_bytes: account.index_bytes,
                body_bytes: account.body_bytes,
                app_cache_bytes: account.app_cache_bytes,
            })
            .collect();
        MemoryStatus {
            checked: now,
            total_bytes: inner.total_bytes,
            surge_headroom_bytes: inner.surge_headroom_bytes,
            pin_budget_bytes: inner.pin_budget_bytes,
            pinned_used_bytes: inner.pinned_used(),
            app_cache_used_bytes: inner.app_cache_used(),
            unpinned_used_bytes: inner.unpinned_used(),
            evictions: inner.evictions,
            sites,
        }
    }
}

impl kept::Budget for MemoryPool {
    fn free(&self, _host: &str) -> u64 {
        let inner = self.lock();
        inner.total_bytes.saturating_sub(inner.total_used())
    }

    fn reserve(&self, host: &str, bytes: u64) -> bool {
        let over = {
            let inner = self.lock();
            inner.total_used().saturating_add(bytes) > inner.total_bytes
        };
        if over {
            let _ = self.evict(bytes, None, false);
        }
        let mut inner = self.lock();
        if inner.total_used().saturating_add(bytes) > inner.total_bytes {
            return false;
        }
        // A request that ends after its site was removed keeps nothing: an account with no owner would never be given back.
        let Some(account) = inner.sites.get_mut(host) else { return false };
        account.app_cache_bytes = account.app_cache_bytes.saturating_add(bytes);
        true
    }

    fn release(&self, host: &str, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let mut inner = self.lock();
        if let Some(account) = inner.sites.get_mut(host) {
            account.app_cache_bytes = account.app_cache_bytes.saturating_sub(bytes);
        }
    }
}

#[cfg(test)]
#[path = "memory_test.rs"]
mod tests;
