//! Live memory pool accounting across all sites, surge headroom enforcement, and LRU eviction. When unpinned memory pressure exceeds
//! `total_memory_bytes`, eviction runs in strict order:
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
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError, Weak},
};

use azdrive_cli::tools::exit::Failure;

use super::{pin_budget_error, PinnedList};
use crate::{
    kept,
    limits::Limits,
    server::Shared,
    status::{MemoryStatus, SiteMemory},
};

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
