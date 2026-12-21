use std::sync::Arc;

use azlin_sdt::sitemeta_run::AppCache as Rule;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    appcache::{self, Budget, Cache},
    fixtures::{container, keyset, open, SITE},
    server::Shared,
    site::Site,
    store::version_name,
};

fn proxy_store(dir: &TempDir) -> Store {
    let store = Store::new(dir.path().join("proxy"));
    store.ensure().unwrap();
    store
}

fn make_site_with_body(proxy: &Store, host: &str, version: u64, body_len: usize) -> (Store, Site) {
    let site_store = proxy.ensure_site(host).unwrap();
    let keys = keyset();
    let body = vec![b'x'; body_len];
    let (bytes, _) = container(&keys, SITE, version, &[("index.html", &body)]);
    let opened = open(bytes, &keys);
    let name = version_name(version, &opened.root());
    let dir = site_store.versions_dir().join(&name);
    crate::fixtures::decode(&opened, &dir).unwrap();
    site_store.set_current(&name).unwrap();
    let site = Site::load_with_budget(&dir, 1024 * 1024).unwrap();
    (site_store, site)
}

fn cache_rule() -> Rule {
    Rule {
        ttl: 60,
        stale_while_revalidate: 600,
        stale_if_error: 3600,
        max_entry_kb: 16,
        max_mb: 1,
        max_variants_per_path: 4,
        ignore_query: Vec::new(),
        bypass: Vec::new(),
        bypass_query: Vec::new(),
        allow_cookies: Vec::new(),
        warm: Vec::new(),
    }
}

fn cache_key(host: &str, path: &str) -> appcache::Key {
    let raw = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    let req = azrun::http::read_request(&mut std::io::Cursor::new(raw.as_bytes()), 65536).unwrap();
    appcache::key(&cache_rule(), &req, 1, true).unwrap()
}

fn html_response(body_len: usize) -> Vec<u8> {
    format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n{}", "a".repeat(body_len)).into_bytes()
}

#[test]
fn pinned_list_sorts_dedups_caps_rejects_damaged_and_works_from_site_store() {
    let dir = TempDir::new("azproxy-pinned");
    let proxy = proxy_store(&dir);
    let mut list = PinnedList::new();
    assert!(list.set("b.test", true).unwrap());
    assert!(list.set("a.test", true).unwrap());
    assert!(!list.set("a.test", true).unwrap());
    assert_eq!(list.hosts(), ["a.test", "b.test"]);
    list.save(&proxy).unwrap();
    // Loading via a child site store resolves `<proxy_root>/control/pinned.txt`.
    let child = proxy.ensure_site("a.test").unwrap();
    assert_eq!(PinnedList::load(&child).unwrap(), list);
    assert!(pinned_file(&child).starts_with(proxy.root()));
    assert!(!pinned_file(&child).starts_with(proxy.state_dir()));
    assert_eq!(PinnedList::parse(&list.to_text()).unwrap(), list);
    assert!(PinnedList::parse("wrong 1\n").is_err());
    assert!(PinnedList::parse("azproxy-pinned 1\na.test\na.test\n").is_err());
    assert!(PinnedList::parse("azproxy-pinned 1\nBAD\n").is_err());
    let mut full = PinnedList::new();
    for i in 0..MAX_PINNED_SITES {
        full.set(&format!("s{i}.test"), true).unwrap();
    }
    let err = full.set("extra.test", true).unwrap_err();
    assert_eq!(err.code, "pinned-full");
    assert!(list.set("a.test", false).unwrap());
    assert_eq!(list.hosts(), ["b.test"]);
    assert!(list.remove("b.test"));
    assert!(!list.remove("b.test"));
    assert!(list.is_empty());
}

#[test]
fn pin_admission_refuses_with_clear_settings_and_remaining_headroom() {
    let limits = Limits { memory_mb: 16, surge_headroom_mb: 15, ..Limits::default() };
    let pool = MemoryPool::new(&limits);
    assert_eq!(pool.pin_budget_bytes(), 1024 * 1024);
    pool.set_site_usage("a.test", 200_000, 600_000);
    pool.set_pinned("a.test", true);
    let err = pool.check_pin_admission(&limits, "b.test", 300_000).unwrap_err();
    assert_eq!((err.exit, err.code.as_str()), (exit::REFUSED, "pin-budget-exceeded"));
    for needle in ["memory-mb=16", "surge-headroom-mb=15", "300000", "248576"] {
        assert!(err.message.contains(needle), "missing {needle} in {}", err.message);
    }
    pool.check_pin_admission(&limits, "b.test", 200_000).unwrap();
    // Re-checking an already pinned host excludes its own current bytes.
    pool.check_pin_admission(&limits, "a.test", 900_000).unwrap();
}

#[test]
fn eviction_follows_strict_priority_order_and_never_evicts_pinned_static_bodies() {
    let dir = TempDir::new("azproxy-evict");
    let proxy = proxy_store(&dir);
    let (_, pinned_live) = make_site_with_body(&proxy, "pin.test", 1, 2000);
    let (_, unpin_old_live) = make_site_with_body(&proxy, "old.test", 1, 2000);
    let (_, unpin_old_prev) = make_site_with_body(&proxy, "old.test", 2, 2000);
    let (_, unpin_new_live) = make_site_with_body(&proxy, "new.test", 1, 2000);

    let pinned_shared = Arc::new(Shared::new(Some(pinned_live)));
    let old_shared = Arc::new(Shared::new(Some(unpin_old_prev)));
    old_shared.set(unpin_old_live);
    let new_shared = Arc::new(Shared::new(Some(unpin_new_live)));

    old_shared.touch(10);
    new_shared.touch(100);
    pinned_shared.touch(1);

    let pool = Arc::new(MemoryPool::from_bytes(200_000, 0));
    pool.register("pin.test", true, &pinned_shared);
    pool.register("old.test", false, &old_shared);
    pool.register("new.test", false, &new_shared);

    let rule = cache_rule();
    let p_cache = html_response(500);
    let u_cache = html_response(500);
    assert!(pinned_shared.app_cache.store(&rule, &cache_key("pin.test", "/p"), p_cache.clone(), 1));
    assert!(old_shared.app_cache.store(&rule, &cache_key("old.test", "/u"), u_cache.clone(), 1));

    // Shrink pool artificially by asking for enough bytes to force pass 1 only (unpinned app_cache).
    let used = pool.snapshot(10).sites.iter().map(|s| s.index_bytes + s.body_bytes + s.app_cache_bytes).sum::<u64>();
    let target_pass1 = 200_000 - used + u_cache.len() as u64;
    let freed1 = pool.evict_for(target_pass1, None);
    assert_eq!(freed1, u_cache.len() as u64);
    assert_eq!(old_shared.app_cache.size().0, 0);
    assert_eq!(pinned_shared.app_cache.size().0, 1, "pinned app_cache must survive pass 1");
    assert_eq!(old_shared.get().unwrap().pinned_bytes(), 2000, "live body must survive pass 1");

    // Pass 2: unpinned previous bodies dropped before unpinned live bodies.
    let freed2 = pool.evict_for(200_000 - (used - u_cache.len() as u64) + 2000, None);
    assert_eq!(freed2, 2000);
    assert_eq!(old_shared.older(old_shared.get().as_deref())[0].pinned_bytes(), 0);
    assert_eq!(old_shared.get().unwrap().pinned_bytes(), 2000, "live body must survive pass 2");
    assert_eq!(new_shared.get().unwrap().pinned_bytes(), 2000);

    // Pass 3: LRU unpinned live body dropped before newer unpinned site.
    let freed3 = pool.evict_for(200_000 - (used - u_cache.len() as u64 - 2000) + 2000, None);
    assert_eq!(freed3, 2000);
    assert_eq!(old_shared.get().unwrap().pinned_bytes(), 0);
    assert_eq!(old_shared.get().unwrap().files().len(), 1, "index remains in RAM");
    assert_eq!(new_shared.get().unwrap().pinned_bytes(), 2000, "newer unpinned site stays resident");

    // Huge pressure drains new.test live body (pass 3) and pinned app_cache (pass 4), NEVER pinned static body.
    let _ = pool.evict_for(200_000, None);
    assert_eq!(new_shared.get().unwrap().pinned_bytes(), 0);
    assert_eq!(pinned_shared.app_cache.size().0, 0, "pass 4 evicts pinned app_cache as last resort");
    assert_eq!(pinned_shared.get().unwrap().pinned_bytes(), 2000, "pinned static body is never evicted");
    assert!(pool.evictions() >= 4);
}

#[test]
fn app_cache_budget_reserve_evicts_and_does_not_deadlock() {
    let dir = TempDir::new("azproxy-budget-lock");
    let proxy = proxy_store(&dir);
    let (_, site_a) = make_site_with_body(&proxy, "a.test", 1, 500);
    let shared_a = Arc::new(Shared::new(Some(site_a)));
    let (idx, bodies) = shared_a.memory_usage();
    let entry = html_response(200);
    let pool = Arc::new(MemoryPool::from_bytes(idx + bodies + entry.len() as u64, 0));
    let budget: Arc<dyn Budget> = pool.clone();
    shared_a.app_cache.set_budget("a.test", budget);
    pool.register("a.test", false, &shared_a);
    assert!(pool.reserve("a.test", entry.len() as u64));
    pool.release("a.test", entry.len() as u64);
    assert!(shared_a.app_cache.store(&cache_rule(), &cache_key("a.test", "/1"), entry.clone(), 1));
    // Storing a second entry evicts /1 in pass 1 (unpinned app_cache) without deadlocking or touching the static body.
    assert!(shared_a.app_cache.store(&cache_rule(), &cache_key("a.test", "/2"), entry, 2));
    assert_eq!(shared_a.app_cache.size().0, 1);
    assert_eq!(shared_a.get().unwrap().pinned_bytes(), 500);
    let snap = pool.snapshot(42);
    assert_eq!(snap.checked, 42);
    assert_eq!(snap.sites.len(), 1);
}

#[test]
fn a_small_pinned_site_takes_only_what_it_holds_and_an_app_page_never_takes_the_files_of_a_site() {
    let dir = TempDir::new("azproxy-evict-little");
    let proxy = proxy_store(&dir);
    let sites: Vec<Arc<Shared>> = (0..4).map(|n| Arc::new(Shared::new(Some(make_site_with_body(&proxy, &format!("s{n}.test"), 1, 40_000).1)))).collect();
    let pool = Arc::new(MemoryPool::from_bytes(200_000, 20_000));
    for (n, shared) in sites.iter().enumerate() {
        pool.register(&format!("s{n}.test"), false, shared);
    }
    let limits = Limits { memory_mb: 1, surge_headroom_mb: 0, sites: 1, ..Limits::default() };
    let budget = pool.budget_for_site("pin.test", true, (1_000, 5_000), &limits);
    assert!(budget >= 5_000);
    assert_eq!(pool.evictions(), 0, "160 of 200 KB are used and the site needs 6");
    // There is no room for a page of 100 KB, and no file of a site goes for it.
    assert!(!pool.reserve("s0.test", 100_000));
    assert!(sites.iter().all(|shared| shared.get().unwrap().pinned_bytes() == 40_000));
}

#[test]
fn a_site_that_was_removed_gets_no_account_from_a_late_request() {
    let pool = MemoryPool::from_bytes(100_000, 0);
    assert!(!pool.reserve("gone.test", 10));
    pool.touch("gone.test", 5);
    assert_eq!((pool.used_bytes(), pool.snapshot(1).sites.len()), (0, 0));
}

#[test]
fn the_versions_of_a_rollout_give_their_bodies_back_together() {
    let dir = TempDir::new("azproxy-evict-share");
    let proxy = proxy_store(&dir);
    let live = Arc::new(make_site_with_body(&proxy, "a.test", 1, 3_000).1);
    let next = Arc::new(make_site_with_body(&proxy, "a.test", 2, 4_000).1);
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&live));
    shared.set_picture(crate::rollout::Picture { split: Some(crate::rollout::Split { new: next, old: live, percent: 10 }), ..crate::rollout::Picture::default() });
    assert_eq!(shared.memory_usage().1, 7_000, "the live version is one of the two and counts once");
    assert_eq!(shared.unpin_bodies(), 7_000);
    assert_eq!(shared.memory_usage().1, 0);
    let split = shared.picture().split.clone().unwrap();
    assert_eq!((split.old.pinned_bytes(), split.new.pinned_bytes(), split.old.files().len()), (0, 0, 1));
}

#[test]
fn a_pinned_site_keeps_the_bodies_of_one_version() {
    let dir = TempDir::new("azproxy-pinned-one");
    let proxy = proxy_store(&dir);
    let shared = Shared::new(Some(make_site_with_body(&proxy, "a.test", 1, 3_000).1));
    shared.set_pinned(true);
    shared.set(make_site_with_body(&proxy, "a.test", 2, 4_000).1);
    assert_eq!(shared.memory_usage().1, 4_000);
    assert_eq!(shared.older(shared.get().as_deref()).len(), 1, "the version before is there still, from the disk");
}
