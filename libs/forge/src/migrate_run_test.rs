//! Tests of the move: the whole of a made-up repository of 300 issues and 40 releases, killed at many
//! points and started again, with limits, broken answers, a cap, a deleted and a replaced file.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::filelinks::copy_link_id;
use crate::forgejo::ForgejoProvider;
use crate::hasher::CryptoHasher;
use crate::http::Session;
use crate::proof::{prove, Depth, Difference};
use crate::provider::{ItemFilter, RepoPath, StateFilter};
use crate::standin_forgejo::{answer, uuid, ForgejoStandIn, Quota, World, FORGEJO_HOST};
use crate::store::{CommitId, FileEntry};
use crate::testkit::MemRepo;
use crate::transport::ApiRoot;

const NOW: i64 = 1_790_000_000_000;

fn ctx() -> DrainContext {
    DrainContext::new(ForgeKind::Forgejo, FORGEJO_HOST, RepoPath::new("mia", "shop"))
}

struct Account(Arc<ForgejoStandIn>, usize);

impl Source for Account {
    fn open(&mut self) -> Result<Box<dyn Provider + Send>, ForgeError> {
        self.1 += 1;
        let session = Session::new(Box::new(self.0.api()), ApiRoot::forgejo(FORGEJO_HOST)?);
        Ok(Box::new(ForgejoProvider::new(session, FORGEJO_HOST)))
    }
    fn file_door(&mut self, host: &str, signed: bool) -> Result<Box<dyn ApiTransport>, ForgeError> {
        assert_eq!(host, FORGEJO_HOST, "no other host is ever asked");
        Ok(Box::new(self.0.web(signed)))
    }
}

/// A clock that moves only when the run waits.
#[derive(Default)]
struct Page {
    now: AtomicI64,
    slept: AtomicU64,
    stop: AtomicBool,
    events: Mutex<Vec<Event>>,
    /// Called on every wait: the server's window may open.
    on_sleep: Option<Box<dyn Fn(i64)>>,
}

impl Page {
    fn new() -> Self {
        let page = Page::default();
        page.now.store(NOW, Ordering::SeqCst);
        page
    }
    fn events(&self) -> Vec<Event> {
        self.events.lock().expect("lock").clone()
    }
}

impl Watch for Page {
    fn now_ms(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }
    fn sleep(&self, secs: u64) -> bool {
        self.slept.fetch_add(secs, Ordering::SeqCst);
        let now = self.now.fetch_add(secs as i64 * 1000, Ordering::SeqCst) + secs as i64 * 1000;
        if let Some(f) = &self.on_sleep {
            f(now);
        }
        true
    }
    fn go_on(&self) -> bool {
        !self.stop.load(Ordering::SeqCst)
    }
    fn tell(&self, event: &Event) {
        self.events.lock().expect("lock").push(event.clone());
    }
}

/// A repository whose process dies at the `left`th write: before it, or right after it.
struct Dying {
    inner: MemRepo,
    left: usize,
    after: bool,
    writes: usize,
}

impl Dying {
    fn never(inner: MemRepo) -> Self {
        Dying {
            inner,
            left: usize::MAX,
            after: false,
            writes: 0,
        }
    }
}

impl ShardRepo for Dying {
    fn ref_tip(&self, name: &str) -> Result<Option<CommitId>, StoreError> {
        self.inner.ref_tip(name)
    }
    fn list_refs(&self, prefix: &str) -> Result<Vec<(String, CommitId)>, StoreError> {
        self.inner.list_refs(prefix)
    }
    fn list(&self, commit: &CommitId) -> Result<Vec<FileEntry>, StoreError> {
        self.inner.list(commit)
    }
    fn read_blobs(&self, blobs: &[String]) -> Result<Vec<Vec<u8>>, StoreError> {
        self.inner.read_blobs(blobs)
    }
    fn is_ancestor(&self, ancestor: &CommitId, of: &CommitId) -> Result<bool, StoreError> {
        self.inner.is_ancestor(ancestor, of)
    }
    fn commit_add(
        &mut self,
        name: &str,
        expect: Option<&CommitId>,
        extra_parents: &[CommitId],
        add: &[(String, Vec<u8>)],
        message: &str,
    ) -> Result<CommitId, StoreError> {
        self.writes += 1;
        let dies = self.writes >= self.left;
        if dies && !self.after {
            return Err(StoreError::Backend(String::from("killed")));
        }
        let done = self.inner.commit_add(name, expect, extra_parents, add, message)?;
        if dies {
            return Err(StoreError::Backend(String::from("killed")));
        }
        Ok(done)
    }
    fn set_ref(&mut self, name: &str, expect: Option<&CommitId>, to: &CommitId) -> Result<(), StoreError> {
        self.inner.set_ref(name, expect, to)
    }
    fn fetch(&mut self, remote: &str) -> Result<Vec<(String, CommitId)>, StoreError> {
        self.inner.fetch(remote)
    }
    fn push(&mut self, remote: &str, refs: &[String]) -> Result<Vec<String>, StoreError> {
        self.inner.push(remote, refs)
    }
}

/// Everything the repository holds, by ref and path. Every path is made from the hash of its bytes,
/// so equal lists are equal contents. The places of the runs carry the clock and are left out, and
/// the notes of half-read files are this computer's own.
fn contents(repo: &MemRepo) -> BTreeMap<String, Vec<String>> {
    repo.list_refs("refs/azlin/")
        .expect("refs")
        .into_iter()
        .filter(|(name, _)| !name.starts_with("refs/azlin/sources/") && !name.starts_with("refs/azlin/partial"))
        .map(|(name, _)| (name.clone(), repo.paths(&name)))
        .collect()
}

fn run_on(
    server: &Arc<ForgejoStandIn>,
    repo: Dying,
    options: &MigrateOptions,
    page: &Page,
) -> (Result<Migrated, StoreError>, Dying) {
    let mut store = ShardStore::new(repo);
    let done = migrate(&mut Account(Arc::clone(server), 0), &ctx(), &mut store, &CryptoHasher, options, page);
    (done, store.repo)
}

fn small() -> Arc<ForgejoStandIn> {
    ForgejoStandIn::new(World::big(NOW, 24, 6, 5))
}

#[test]
fn a_whole_repository_goes_in_and_comes_out_equal() {
    let server = ForgejoStandIn::new(World::big(NOW, 300, 20, 40));
    let page = Page::new();
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &page);
    let done = done.expect("the repository took it");
    assert_eq!(done.stopped, None);
    assert_eq!((done.issues.items, done.changes.items, done.releases), (300, 20, 40));
    assert_eq!((done.issues.failed.len(), done.changes.failed.len()), (0, 0));
    // 40 releases with 1, 2 or 3 files, 50 uploads in texts, 12 that hang on comments, two pictures.
    let release_files: usize = (1..=40).map(|r| 1 + r % 3).sum();
    let hanging = (1..=300u64).filter(|n| n % 25 == 1 && n % 4 != 0).count();
    let quoted = 1;
    assert_eq!(done.files_copied, release_files + 50 + hanging + 2, "a quoted link to upload {quoted} is gone");
    // One issue in six links an upload that was deleted, the one in the code blocks is another, and the
    // account that is gone has no picture.
    assert_eq!(done.links.iter().filter(|l| l.reason == LinkReason::Gone).count(), 50 + 1 + 1);
    assert_eq!(done.links.len(), 52, "nothing else is a link: {:?}", done.links.first());

    // The source, read again, is what the copy holds.
    let mut store = ShardStore::new(repo.inner);
    let report = prove(&mut Account(Arc::clone(&server), 0), &ctx(), &store, &CryptoHasher, Depth::Full, &Page::new())
        .expect("store")
        .expect("source");
    assert!(report.proves_the_copy(), "{:#?}", report.findings.iter().take(3).collect::<Vec<_>>());
    assert_eq!((report.issues.source, report.issues.equal), (300, 300));
    assert_eq!((report.changes.source, report.changes.equal), (20, 20));
    assert_eq!((report.releases.source, report.releases.equal), (40, 40));
    assert!(report.texts.source > 450 && report.texts.source == report.texts.equal);
    assert_eq!(report.files.equal, done.files_copied as u64);
    assert_eq!(report.source_digest, report.copy_digest);
    assert_eq!(report.links.len(), 52);
    let json = String::from_utf8(report.to_json().expect("json")).expect("utf-8");
    assert!(!json.contains("private.example"), "no address of a person");

    // A changed title, a changed comment and a damaged file are found.
    server.change(|w| {
        w.items[7]["title"] = serde_json::json!("changed since");
        w.comments.get_mut(&9).expect("comments")[0]["body"] = serde_json::json!("other words");
    });
    let index = store.file_index(&CryptoHasher).expect("index");
    let victim = index.files.values().find(|r| r.name == "shop-3.tar.gz").expect("file").clone();
    let mut broken = victim.clone();
    broken.seq += 1;
    if let Ok(c) = &mut broken.state {
        c.size += 1;
    }
    store.save_files(&[broken], &CryptoHasher).expect("save");
    let report = prove(&mut Account(server, 0), &ctx(), &store, &CryptoHasher, Depth::Full, &Page::new())
        .expect("store")
        .expect("source");
    assert!(!report.proves_the_copy());
    let found: Vec<(&str, Vec<&str>)> = report
        .findings
        .iter()
        .map(|f| (f.what.as_str(), f.parts.iter().map(String::as_str).collect()))
        .collect();
    assert_eq!(
        found,
        [
            ("mia/shop#8", vec!["title"]),
            ("mia/shop#9", vec!["comments"]),
            (victim.url.as_str(), vec!["bytes"]),
        ]
    );
    assert!(report.findings.iter().all(|f| f.difference == Difference::Differs));
    assert_ne!(report.source_digest, report.copy_digest);
}

#[test]
fn a_run_that_is_killed_anywhere_ends_like_one_nobody_disturbed() {
    let options = MigrateOptions {
        save_every: 5,
        ..MigrateOptions::default()
    };
    let (done, whole) = run_on(&small(), Dying::never(MemRepo::new()), &options, &Page::new());
    assert_eq!(done.expect("whole").stopped, None);
    let writes = whole.writes;
    let expected = contents(&whole.inner);
    assert!(writes > 40, "{writes} writes are enough places to die at");
    let mut seed = 0x5EED_u64;
    for round in 0..40 {
        let mut repo = Dying::never(MemRepo::new());
        let server = small();
        let mut deaths = 0;
        // Killed again and again, each time after a few more writes, before or after the write.
        loop {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let dies_at = 1 + (seed >> 33) as usize % writes;
            repo.left = if deaths < 4 { dies_at } else { usize::MAX };
            repo.after = (seed >> 40) & 1 == 1;
            repo.writes = 0;
            let (done, after) = run_on(&server, repo, &options, &Page::new());
            repo = after;
            match done {
                Err(e) => {
                    assert_eq!(e, StoreError::Backend(String::from("killed")));
                    deaths += 1;
                }
                Ok(done) => {
                    assert_eq!(done.stopped, None);
                    break;
                }
            }
        }
        assert_eq!(contents(&repo.inner), expected, "round {round} after {deaths} deaths");
    }
}

#[test]
fn a_second_run_asks_for_what_is_new_and_copies_no_file_again() {
    let server = small();
    let (_, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    let before = contents(&repo.inner);
    let asked = server.asked().len();
    let (done, repo) = run_on(&server, repo, &MigrateOptions::default(), &Page::new());
    let done = done.expect("again");
    assert_eq!((done.files_copied, done.issues.items, done.changes.items), (0, 0, 0));
    assert_eq!(contents(&repo.inner), before);
    let again: Vec<String> = server.asked().split_off(asked);
    assert!(again.iter().all(|p| !p.starts_with('/')), "no file was asked for: {again:?}");

    // A release file is replaced and an issue gets an upload.
    server.change(|w| {
        w.files.insert(String::from("mia/shop/releases/download/v0.1/shop-1.tar.gz"), vec![7; 5000]);
        w.releases[0]["assets"][0]["size"] = serde_json::json!(5000);
        w.files.insert(format!("attachments/{}", uuid(77)), vec![1, 2, 3]);
        w.items[0]["body"] = serde_json::json!(format!("now ![x](/attachments/{})", uuid(77)));
        w.items[0]["updated_at"] = serde_json::json!("2026-09-20T00:00:00Z");
    });
    let (done, repo) = run_on(&server, repo, &MigrateOptions::default(), &Page::new());
    let done = done.expect("third");
    assert_eq!((done.files_copied, done.issues.items), (2, 1));
    let store = ShardStore::new(repo.inner);
    let index = store.file_index(&CryptoHasher).expect("index");
    let url = "https://git.example/mia/shop/releases/download/v0.1/shop-1.tar.gz";
    let record = index.get(url).expect("record");
    assert_eq!(record.seq, 2, "the replaced file is a new version");
    let mut bytes = Vec::new();
    store
        .read_file(record.state.as_ref().expect("copied"), &CryptoHasher, &mut |b| {
            bytes.extend_from_slice(b);
            Ok(())
        })
        .expect("read");
    assert_eq!(bytes, vec![7; 5000]);
}

#[test]
fn the_texts_of_the_copy_name_its_own_files_and_the_source_is_as_it_was() {
    let server = small();
    let (_, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    let store = ShardStore::new(repo.inner);
    let mut copy = crate::offline::OfflineProvider::load(&store, &CryptoHasher, &ctx()).expect("load");
    let item = copy.item(&ctx().repo, ItemKind::Issue, 6).expect("issue 6");
    let id = item
        .body
        .split(['(', ')'])
        .find_map(copy_link_id)
        .expect("a link into the copy")
        .to_string();
    assert_eq!(item.body.matches(&id).count(), 2, "both ways to write the link: {}", item.body);
    assert!(!item.body.contains("/attachments/"), "{}", item.body);
    assert_eq!(copy.files().by_id(&id).map(|r| r.name.as_str()), Some("shot 6.png"));
    // The deleted upload stays the link it was.
    let gone = copy.item(&ctx().repo, ItemKind::Issue, 7).expect("issue 7");
    assert!(gone.body.contains("https://git.example/attachments/"), "{}", gone.body);
    // The releases come out of the copy, newest first, and the packs hold the text of the forge.
    let releases = copy.releases(&ctx().repo, 1).expect("releases");
    assert_eq!(releases.items.len(), 5);
    assert_eq!(releases.items[0].tag, "v0.5");
    assert!(copy_link_id(&releases.items[0].assets[0].url).is_some());
    let set = store.load(&CryptoHasher, &[ShardKind::Issues]).expect("set").set;
    let raw = entities_in_order(&set).into_iter().find(|(n, _)| *n == 6).expect("entity").1.body;
    assert!(raw.contains("(/attachments/"), "the pack keeps the text: {raw}");
}

#[test]
fn a_used_up_limit_is_waited_for_with_its_time_and_nothing_is_read_twice() {
    let server = small();
    let reset = NOW + 1_260_000;
    server.change(|w| {
        w.quota = Some(Quota {
            left: 40,
            each: 40,
            reset_ms: reset,
        });
    });
    let mut page = Page::new();
    let s = Arc::clone(&server);
    page.on_sleep = Some(Box::new(move |now| {
        s.change(|w| {
            if let Some(q) = w.quota.as_mut().filter(|q| now >= q.reset_ms) {
                q.left = 1000;
                q.reset_ms = now + 3_600_000;
            }
        });
    }));
    let options = MigrateOptions {
        save_every: 5,
        ..MigrateOptions::default()
    };
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &options, &page);
    assert_eq!(done.expect("run").stopped, None);
    let waits: Vec<i64> = page
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::Waiting { until_ms, limit, secondary } => {
                assert!(*limit && !*secondary);
                Some(*until_ms)
            }
            _ => None,
        })
        .collect();
    assert_eq!(waits, [reset + 1000], "one wait, to the reset");
    assert_eq!(crate::time::clock_text(waits[0], 60), crate::time::clock_text(reset + 1000, 60));
    let (_, whole) = run_on(&small(), Dying::never(MemRepo::new()), &options, &Page::new());
    assert_eq!(contents(&repo.inner), contents(&whole.inner));
    // An item is asked for its comments once, but for the one the limit met.
    let asked = server.asked();
    let mut again: BTreeMap<&String, usize> = BTreeMap::new();
    for path in asked.iter().filter(|p| p.contains("/comments?page=1")) {
        *again.entry(path).or_default() += 1;
    }
    assert!(again.values().filter(|n| **n > 1).count() <= 1, "{again:?}");
}

#[test]
fn a_secondary_limit_a_dropped_line_and_a_server_error_are_waited_out() {
    let server = small();
    server.change(|w| {
        w.broken = vec![
            (
                String::from("issues/9/comments"),
                answer(403, &[("Retry-After", "30")], &serde_json::json!({"message": "You have exceeded a secondary rate limit"})),
            ),
            (String::from("type=issues&state=all&limit=50"), answer(502, &[], &serde_json::json!({}))),
            (String::from("releases/download/v0.2"), answer(503, &[], &serde_json::json!({}))),
            (String::from("pulls/26"), answer(500, &[], &serde_json::json!({}))),
        ];
    });
    let page = Page::new();
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &page);
    let done = done.expect("run");
    assert_eq!((done.stopped, done.changes.failed.len()), (None, 0));
    let secondary = page
        .events()
        .iter()
        .filter(|e| matches!(e, Event::Waiting { limit: true, secondary: true, .. }))
        .count();
    assert_eq!(secondary, 1);
    assert!((30..120).contains(&page.slept.load(Ordering::SeqCst)));
    let (_, whole) = run_on(&small(), Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    assert_eq!(contents(&repo.inner), contents(&whole.inner));
}

#[test]
fn a_token_that_runs_out_in_the_middle_is_renewed_and_a_rejected_one_ends_the_run() {
    let server = small();
    let refused = || answer(401, &[], &serde_json::json!({"message": "invalid"}));
    server.change(|w| w.broken = vec![(String::from("issues/9/comments"), refused())]);
    let mut account = Account(Arc::clone(&server), 0);
    let mut store = ShardStore::new(MemRepo::new());
    let options = MigrateOptions::default();
    let done = migrate(&mut account, &ctx(), &mut store, &CryptoHasher, &options, &Page::new()).expect("run");
    assert_eq!((done.stopped, account.1), (None, 2), "the account was opened a second time");

    server.change(|w| w.broken = vec![(String::from("type=issues"), refused()), (String::from("type=issues"), refused())]);
    let mut store = ShardStore::new(MemRepo::new());
    let done = migrate(&mut account, &ctx(), &mut store, &CryptoHasher, &options, &Page::new()).expect("run");
    assert_eq!(done.stopped, Some(ForgeError::Unauthorized));
}

#[test]
fn a_stop_keeps_what_was_copied() {
    let page = Page::new();
    page.stop.store(true, Ordering::SeqCst);
    let server = small();
    let (done, _) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &page);
    assert_eq!(done.expect("run").stopped, Some(ForgeError::Cancelled));
    assert!(server.asked().is_empty());
}

#[test]
fn a_big_file_is_asked_for_and_the_cap_leaves_the_old_releases_as_links() {
    let server = small();
    let mut options = MigrateOptions::default();
    options.files.ask_over = 2040;
    options.files.avatars = false;
    let mut provider = Account(Arc::clone(&server), 0).open().expect("open");
    let plan = plan_files(provider.as_mut(), &ctx(), 10, &options.files).expect("plan");
    assert_eq!(plan.releases, 5);
    assert_eq!(plan.ask.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["shop-5.tar.gz"]);
    assert!(!plan.over_cap);

    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &options, &Page::new());
    let done = done.expect("run");
    let ask: Vec<&str> = done.links.iter().filter(|l| l.reason == LinkReason::Ask).map(|l| l.name.as_str()).collect();
    assert_eq!(ask, ["shop-5.tar.gz"]);
    // The person agrees to it, and to no more than what is there already: it is over the cap now.
    options.files.approved = plan.ask.iter().map(|f| f.url.clone()).collect();
    options.files.cap = done.bytes_copied;
    let (capped, repo) = run_on(&server, repo, &options, &Page::new());
    let capped = capped.expect("run");
    assert_eq!(capped.files_copied, 0);
    assert!(capped.links.iter().any(|l| l.reason == LinkReason::OverCap && l.name == "shop-5.tar.gz"));
    options.files.cap = DEFAULT_CAP;
    let (all, repo) = run_on(&server, repo, &options, &Page::new());
    let all = all.expect("run");
    assert_eq!((all.files_copied, all.bytes_copied), (1, 2050));
    let index = ShardStore::new(repo.inner).file_index(&CryptoHasher).expect("index");
    assert!(index.files.values().all(|r| !matches!(r.state, Err(LinkReason::Ask | LinkReason::OverCap))));
}

#[test]
fn a_big_file_goes_on_at_the_block_where_the_run_was_killed() {
    let path = "mia/shop/releases/download/v0.1/shop-1.tar.gz";
    let big: Vec<u8> = (0..BLOCK * 9 + 123).map(|i| (i % 251) as u8 ^ (i / BLOCK) as u8).collect();
    let world = || {
        let mut w = World::big(NOW, 1, 0, 1);
        w.releases[0]["assets"][0]["size"] = serde_json::json!(big.len());
        w.files.insert(String::from(path), big.clone());
        ForgejoStandIn::new(w)
    };
    let (_, whole) = run_on(&world(), Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    let server = world();
    // The answer for the last part never comes: the line is dead.
    server.change(|w| w.broken = Vec::new());
    let mut dying = Dying::never(MemRepo::new());
    // Die after the second group of blocks is remembered.
    let probe = run_on(&world(), Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new()).1.writes;
    dying.left = probe - 3;
    let (dead, mut repo) = run_on(&server, dying, &MigrateOptions::default(), &Page::new());
    assert!(dead.is_err());
    let parts = |list: &[String]| list.iter().filter(|p| p.starts_with(&format!("/{path}"))).count();
    let first = parts(&server.asked());
    assert!(first >= 8, "{first} parts were read");
    repo.left = usize::MAX;
    let (done, repo) = run_on(&server, repo, &MigrateOptions::default(), &Page::new());
    // The big one, the other release file, two pictures and a log.
    assert_eq!(done.expect("run").files_copied, 5);
    let second = parts(&server.asked()) - first;
    assert!(second <= 6, "the first blocks were not read again: {second} parts");
    assert_eq!(contents(&repo.inner), contents(&whole.inner));

    // The file behind the address is another one now: the blocks of the old one do not count.
    let server = world();
    let mut dying = Dying::never(MemRepo::new());
    dying.left = probe - 3;
    let (_, mut repo) = run_on(&server, dying, &MigrateOptions::default(), &Page::new());
    let other: Vec<u8> = big.iter().map(|b| b ^ 0x55).collect();
    server.change(|w| {
        w.files.insert(String::from(path), other.clone());
    });
    repo.left = usize::MAX;
    let (_, repo) = run_on(&server, repo, &MigrateOptions::default(), &Page::new());
    let store = ShardStore::new(repo.inner);
    let index = store.file_index(&CryptoHasher).expect("index");
    let record = index.get(&format!("https://git.example/{path}")).expect("record");
    let mut bytes = Vec::new();
    store
        .read_file(record.state.as_ref().expect("copied"), &CryptoHasher, &mut |b| {
            bytes.extend_from_slice(b);
            Ok(())
        })
        .expect("read");
    assert!(bytes == other, "all of it is the new file");
}

#[test]
fn a_page_that_asks_for_a_sign_in_is_no_file() {
    let server = small();
    server.change(|w| {
        w.broken = vec![(
            format!("attachments/{}", uuid(6)),
            ApiReply {
                status: 200,
                headers: vec![(String::from("Content-Type"), String::from("text/html; charset=utf-8"))],
                body: b"<html>Sign in</html>".to_vec(),
            },
        )];
    });
    let (done, _) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    let done = done.expect("run");
    let refused: Vec<&str> = done.links.iter().filter(|l| l.reason == LinkReason::Refused).map(|l| l.name.as_str()).collect();
    assert_eq!(refused, ["shot 6.png"]);
}

#[test]
fn a_server_that_cannot_sort_loses_no_item() {
    let mut world = World::big(NOW, 120, 4, 1);
    world.sorts = false;
    let server = ForgejoStandIn::new(world);
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    assert_eq!(done.expect("run").issues.items, 120);
    // The oldest issue changes: it is last in the list the server gives.
    server.change(|w| {
        w.items[0]["title"] = serde_json::json!("new title");
        w.items[0]["updated_at"] = serde_json::json!("2026-09-20T00:00:00Z");
    });
    let (done, repo) = run_on(&server, repo, &MigrateOptions::default(), &Page::new());
    assert_eq!(done.expect("run").issues.items, 1);
    let mut copy = crate::offline::OfflineProvider::load(&ShardStore::new(repo.inner), &CryptoHasher, &ctx()).expect("load");
    assert_eq!(copy.item(&ctx().repo, ItemKind::Issue, 1).expect("item").title, "new title");
    let all = ItemFilter {
        state: StateFilter::All,
        ..ItemFilter::default()
    };
    assert!(copy.items(&ctx().repo, ItemKind::Issue, &all, 4).expect("page").items.len() == 30);
}

#[test]
fn issues_that_are_switched_off_do_not_end_the_run() {
    let server = small();
    server.change(|w| {
        let gone = || answer(410, &[], &serde_json::json!({"message": "Issues are disabled for this repo"}));
        w.broken = vec![(String::from("type=issues"), gone())];
    });
    let (done, _) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    let done = done.expect("run");
    assert!(done.issues.off && !done.changes.off);
    assert_eq!((done.stopped, done.changes.items), (None, 6));
}

/// GitHub as far as a private upload needs it: the file's own address says 404, and the text as HTML
/// has a signed one.
struct PrivateGithub {
    asked: Arc<Mutex<Vec<String>>>,
}

const UPLOAD: &str = "859c89be-cc27-4d61-ad9b-d222e1a165bc";
const IN_NOTES: &str = "11111111-cc27-4d61-ad9b-d222e1a165bc";

impl ApiTransport for PrivateGithub {
    fn kind(&self) -> crate::transport::TransportKind {
        crate::transport::TransportKind::Http
    }
    fn send(&self, request: &crate::transport::ApiRequest) -> Result<ApiReply, ForgeError> {
        self.asked.lock().expect("lock").push(request.path.clone());
        let html = request.headers.iter().any(|(_, v)| v.contains("html+json"));
        let own = format!("https://github.com/user-attachments/assets/{UPLOAD}");
        let issue = serde_json::json!({
            "number": 1, "title": "T", "state": "open", "body": format!("![x]({own}) and [a](https://github.com/user-attachments/files/9/a.zip)"),
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z", "comments": 0,
            "user": {"login": "mia", "id": 1},
            "body_html": html.then(|| format!("<img src=\"https://private-user-images.githubusercontent.com/1/2-{UPLOAD}.png?jwt=SECRET&amp;x=1\">")),
        });
        let notes = format!("![y](https://github.com/user-attachments/assets/{IN_NOTES})");
        let release = serde_json::json!({
            "tag_name": "v1", "name": "One", "body": notes, "assets": [],
            "body_html": html.then(|| format!("<img src='https://private-user-images.githubusercontent.com/1/3-{IN_NOTES}.png?jwt=SECRET'>")),
        });
        let path = request.path.as_str();
        let png = |path: &str| {
            path == format!("1/2-{UPLOAD}.png?jwt=SECRET&x=1") || path == format!("1/3-{IN_NOTES}.png?jwt=SECRET")
        };
        Ok(if path == "repos/a/b" {
            answer(200, &[], &serde_json::json!({"name": "b", "full_name": "a/b", "private": true}))
        } else if path.starts_with("repos/a/b/releases?") {
            answer(200, &[], &serde_json::json!([release]))
        } else if path == "repos/a/b/releases/tags/v1" {
            answer(200, &[], &release)
        } else if path.starts_with("repos/a/b/issues?") {
            answer(200, &[], &serde_json::json!([issue]))
        } else if path == "repos/a/b/issues/1" {
            answer(200, &[], &issue)
        } else if path.starts_with("repos/a/b/pulls?") || path.contains("/comments?") {
            answer(200, &[], &serde_json::json!([]))
        } else if png(path) {
            ApiReply {
                status: 200,
                headers: vec![(String::from("Content-Type"), String::from("image/png"))],
                body: b"PNG".to_vec(),
            }
        } else {
            answer(404, &[], &serde_json::json!({"message": "Not Found"}))
        })
    }
}

impl Source for PrivateGithub {
    fn open(&mut self) -> Result<Box<dyn Provider + Send>, ForgeError> {
        let door = PrivateGithub { asked: Arc::clone(&self.asked) };
        let session = Session::new(Box::new(door), ApiRoot::github_com());
        Ok(Box::new(crate::github::GithubProvider::new(session, "github.com")))
    }
    fn file_door(&mut self, host: &str, signed: bool) -> Result<Box<dyn ApiTransport>, ForgeError> {
        assert!(!signed, "GitHub's token goes to its API only");
        assert!(["github.com", "private-user-images.githubusercontent.com"].contains(&host), "{host}");
        Ok(Box::new(PrivateGithub { asked: Arc::clone(&self.asked) }))
    }
}

#[test]
fn an_upload_of_a_private_github_repository_is_read_at_its_signed_address_which_is_not_kept() {
    let ctx = DrainContext::new(ForgeKind::Github, "github.com", RepoPath::new("a", "b"));
    let mut store = ShardStore::new(MemRepo::new());
    let mut source = PrivateGithub { asked: Arc::default() };
    let done = migrate(&mut source, &ctx, &mut store, &CryptoHasher, &MigrateOptions::default(), &Page::new()).expect("run");
    assert_eq!((done.stopped.clone(), done.files_copied), (None, 2), "the picture of the issue and that of the notes");
    // Nobody can say from here whether the zip is still there: that is no "gone".
    assert_eq!(done.links.iter().map(|l| (l.name.as_str(), l.reason)).collect::<Vec<_>>(), [("a.zip", LinkReason::Hidden)]);
    let report = prove(&mut source, &ctx, &store, &CryptoHasher, Depth::Full, &Page::new())
        .expect("store")
        .expect("source");
    assert!(report.items_agree() && !report.proves_the_copy(), "the source still has a file nobody copied");
    assert!(!String::from_utf8(report.to_json().expect("json")).expect("text").contains("SECRET"));
    let index = store.file_index(&CryptoHasher).expect("index");
    let url = format!("https://github.com/user-attachments/assets/{UPLOAD}");
    assert_eq!(index.get(&url).and_then(|r| r.state.as_ref().ok()).map(|c| c.size), Some(3));
    // The key in the signed address is in nothing that is kept or shown.
    let kept: Vec<u8> = store
        .repo
        .list_refs("refs/")
        .expect("refs")
        .iter()
        .flat_map(|(_, tip)| store.repo.list(tip).expect("list"))
        .flat_map(|f| store.repo.read_blobs(&[f.blob]).expect("blob"))
        .flatten()
        .collect();
    assert!(!String::from_utf8_lossy(&kept).contains("SECRET"));
    assert!(!format!("{index:?} {done:?}").contains("SECRET"));
}

fn prove_it(server: &Arc<ForgejoStandIn>, store: &ShardStore<MemRepo>, depth: Depth) -> Result<crate::proof::Report, ForgeError> {
    prove(&mut Account(Arc::clone(server), 0), &ctx(), store, &CryptoHasher, depth, &Page::new()).expect("store")
}

#[test]
fn a_change_between_two_broken_runs_is_not_lost() {
    // The first run dies in the middle of the list; then two items change; the second run meets a
    // dead line at the newest of them; the third finds both.
    let options = MigrateOptions {
        save_every: 3,
        ..MigrateOptions::default()
    };
    for kills in [1usize, 2, 3] {
        let server = small();
        let mut repo = Dying::never(MemRepo::new());
        repo.left = 18;
        let (dead, mut repo) = run_on(&server, repo, &options, &Page::new());
        assert!(dead.is_err());
        repo.left = usize::MAX;
        server.change(|w| {
            for (i, n) in [20usize, 21, 22, 23, 8].into_iter().enumerate() {
                w.items[n - 1]["title"] = serde_json::json!(format!("changed {n}"));
                w.items[n - 1]["updated_at"] = serde_json::json!(format!("2026-09-20T00:00:0{i}Z"));
            }
        });
        for _ in 0..kills {
            server.change(|w| {
                let refused = answer(401, &[], &serde_json::json!({}));
                // Issue 22 has comments; it comes after 23 and 8.
                w.broken = vec![(String::from("issues/22/comments"), refused.clone()), (String::from("issues/22/comments"), refused)];
            });
            let (stopped, after) = run_on(&server, repo, &options, &Page::new());
            assert_eq!(stopped.expect("store").stopped, Some(ForgeError::Unauthorized));
            repo = after;
        }
        server.change(|w| w.broken.clear());
        let (done, repo) = run_on(&server, repo, &options, &Page::new());
        assert_eq!(done.expect("run").stopped, None);
        let report = prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source");
        assert!(report.proves_the_copy(), "{:?}", report.findings);
    }
}

#[test]
fn an_item_that_a_delete_pushed_over_the_edge_of_a_page_is_found() {
    let server = ForgejoStandIn::new(World::big(NOW, 120, 0, 0));
    let mut page = Page::new();
    // While page 1 is read an item of it is deleted: item 51 of the list moves to page 1.
    let s = Arc::clone(&server);
    server.change(|w| w.broken = vec![(String::from("issues/75/comments"), answer(502, &[], &serde_json::json!({})))]);
    page.on_sleep = Some(Box::new(move |_| {
        s.change(|w| w.items.retain(|v| v["number"] != 100));
    }));
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &page);
    assert_eq!(done.expect("run").stopped, None);
    let report = prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source");
    assert_eq!((report.issues.source, report.issues.equal), (119, 119), "{:?}", report.findings);
}

#[test]
fn an_edited_comment_and_the_files_past_the_first_page_are_copied() {
    let mut world = World::big(NOW, 120, 2, 1);
    // A server that gives twenty entries a page, whatever it is asked for.
    world.most_a_page = 20;
    let server = ForgejoStandIn::new(world);
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    let done = done.expect("run");
    // Files hang on the comments of the issues 1, 26, 51 and 101; the last is far past page one.
    let store = ShardStore::new(repo.inner);
    let logs = store.file_index(&CryptoHasher).expect("index").files.values().filter(|r| r.name == "log.txt" && r.state.is_ok()).count();
    assert_eq!((logs, done.stopped), (4, None));

    // The edit of a comment does not move the issue.
    server.change(|w| {
        let c = &mut w.comments.get_mut(&3).expect("comments")[1];
        c["body"] = serde_json::json!("said better");
        c["updated_at"] = serde_json::json!("2026-09-20T00:00:00Z");
    });
    let (done, repo) = run_on(&server, Dying::never(store.repo), &MigrateOptions::default(), &Page::new());
    assert_eq!(done.expect("run").issues.items, 1);
    assert!(prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source").proves_the_copy());
}

#[test]
fn a_token_renewed_among_the_release_files_loses_none() {
    let server = small();
    server.change(|w| {
        w.broken = vec![(String::from("releases/download/v0.3"), answer(401, &[], &serde_json::json!({})))];
    });
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    let done = done.expect("run");
    assert_eq!(done.stopped, None);
    assert!(done.links.iter().all(|l| !matches!(l.owner, Owner::Release(_))), "{:?}", done.links);
    let index = ShardStore::new(repo.inner).file_index(&CryptoHasher).expect("index");
    let without = index.files.values().filter(|r| matches!(r.owner, Owner::Release(_)) && r.version.is_none()).count();
    assert_eq!(without, 0, "every release file has the version of the list that was read again");
}

#[test]
fn a_release_file_of_the_same_size_that_was_replaced_is_copied_again_and_the_proof_sees_the_old_one() {
    let server = small();
    let (_, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    server.change(|w| {
        let path = String::from("mia/shop/releases/download/v0.1/sums.txt");
        let new: Vec<u8> = w.files[&path].iter().map(|b| b ^ 1).collect();
        w.files.insert(path, new);
        w.releases[0]["assets"][1]["uuid"] = serde_json::json!(uuid(4242));
    });
    let store = ShardStore::new(repo.inner);
    let report = prove_it(&server, &store, Depth::Full).expect("source");
    assert!(!report.proves_the_copy());
    assert_eq!(report.findings[0].parts, ["version"]);
    assert_ne!(report.source_digest, report.copy_digest);
    let (done, repo) = run_on(&server, Dying::never(store.repo), &MigrateOptions::default(), &Page::new());
    assert_eq!(done.expect("run").files_copied, 1);
    let report = prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source");
    assert!(report.proves_the_copy(), "{:?}", report.findings);
}

#[test]
fn the_proof_never_says_complete_for_a_source_it_did_not_see_or_files_nobody_copied() {
    let server = small();
    let mut options = MigrateOptions::default();
    options.files.copy = false;
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &options, &Page::new());
    let done = done.expect("run");
    assert!(done.files_copied == 0 && done.links.len() > 10);
    assert!(done.links.iter().all(|l| l.reason == LinkReason::NotYet));
    let store = ShardStore::new(repo.inner);
    let report = prove_it(&server, &store, Depth::Full).expect("source");
    assert!(report.items_agree() && !report.proves_the_copy(), "the items are there, the files are not");
    assert!(report.links.iter().any(|l| l.is_a_loss() && l.of.starts_with("release ")));

    let (_, repo) = run_on(&server, Dying::never(store.repo), &MigrateOptions::default(), &Page::new());
    let store = ShardStore::new(repo.inner);
    assert!(prove_it(&server, &store, Depth::Full).expect("source").proves_the_copy());
    let lists = prove_it(&server, &store, Depth::Lists).expect("source");
    assert!(lists.items_agree() && !lists.proves_the_copy(), "nobody read the comments");
    // The repository is gone, or the account lost it: that is no proof.
    server.change(|w| *w = World::default());
    server.change(|w| w.broken = vec![(String::from("repos/mia/shop"), answer(404, &[], &serde_json::json!({})))]);
    assert_eq!(prove_it(&server, &store, Depth::Full).expect_err("no source"), ForgeError::NotFound);
}

#[test]
fn a_comment_deleted_on_the_source_stays_in_the_copy_and_does_not_break_the_proof() {
    let server = small();
    let (_, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    server.change(|w| {
        let _ = w.comments.get_mut(&3).and_then(Vec::pop);
    });
    let report = prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source");
    assert!(report.proves_the_copy());
    assert_eq!((report.findings.len(), report.findings[0].difference), (1, Difference::OnlyInCopy));
}

#[test]
fn a_repository_of_releases_only_gives_its_files_and_a_cut_list_is_never_complete() {
    let mut world = World::big(NOW, 0, 0, 4);
    world.no_items = true;
    let server = ForgejoStandIn::new(world);
    let mut provider = Account(Arc::clone(&server), 0).open().expect("open");
    assert_eq!(plan_files(provider.as_mut(), &ctx(), 10, &FileOptions::default()).expect("plan").releases, 4);
    let (done, _) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    let done = done.expect("run");
    assert_eq!((done.stopped, done.issues.off, done.changes.off), (None, true, true));
    assert_eq!(done.files_copied, (1..=4).map(|r| 1 + r % 3).sum::<usize>());

    let options = MigrateOptions {
        max_pages: 2,
        ..MigrateOptions::default()
    };
    let server = ForgejoStandIn::new(World::big(NOW, 120, 0, 0));
    let (done, _) = run_on(&server, Dying::never(MemRepo::new()), &options, &Page::new());
    assert!(matches!(done.expect("run").stopped, Some(ForgeError::Limit(_))));
}

#[test]
fn a_release_under_a_tag_with_a_slash_gives_its_files() {
    let mut world = World::big(NOW, 1, 0, 2);
    for (from, to) in [("v0.1", "release/1.0"), ("v0.2", "%40scope%2Fpkg%401.0")] {
        let text = serde_json::to_string(&world.releases).expect("text").replace(from, to);
        world.releases = serde_json::from_str(&text).expect("releases");
        world.files = world.files.into_iter().map(|(k, v)| (k.replace(from, to), v)).collect();
    }
    let server = ForgejoStandIn::new(world);
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    let done = done.expect("run");
    assert!(done.links.iter().all(|l| !matches!(l.owner, Owner::Release(_))), "{:?}", done.links);
    assert!(prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source").proves_the_copy());
}

#[test]
fn a_file_on_the_own_host_that_this_version_cannot_get_is_a_loss() {
    let mut world = World::big(NOW, 1, 0, 1);
    world.releases[0]["assets"][0]["browser_download_url"] = serde_json::json!("https://git.example/api/packages/mia/x.bin");
    let server = ForgejoStandIn::new(world);
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    assert!(done.expect("run").links.iter().any(|l| l.reason == LinkReason::Refused));
    assert!(!prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source").proves_the_copy());
}

#[test]
fn a_run_without_access_keeps_the_items_that_are_to_be_tried_again() {
    let server = small();
    let five_times = |status: u16, path: &str| vec![(String::from(path), answer(status, &[], &serde_json::json!({}))); 5];
    // Issue 9 cannot be read in any pass of the first run.
    server.change(|w| w.broken = five_times(422, "issues/9/comments"));
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    assert_eq!(done.expect("run").issues.failed.len(), 1);
    // The account loses the repository for a day.
    let world = {
        let mut kept = World::default();
        server.change(|w| kept = std::mem::replace(w, World { no_items: true, ..World::default() }));
        kept
    };
    server.change(|w| w.broken = vec![(String::from("repos/mia/shop"), answer(404, &[], &serde_json::json!({}))); 40]);
    let (done, repo) = run_on(&server, repo, &MigrateOptions::default(), &Page::new());
    assert_eq!(done.expect("run").stopped, Some(ForgeError::NotFound));
    server.change(|w| *w = World { broken: Vec::new(), ..world });
    let (done, repo) = run_on(&server, repo, &MigrateOptions::default(), &Page::new());
    assert_eq!(done.expect("run").issues.failed.len(), 0);
    assert!(prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source").proves_the_copy());
}

#[test]
fn a_comment_edited_while_the_run_waits_is_found_by_the_next_one() {
    let server = small();
    let (_, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    // The second run waits at an issue. In that hour a comment of pull request 26 is edited, and then
    // pull request 28 is updated.
    let stamp = |ms: i64| serde_json::json!(crate::time::format_iso8601_ms(ms));
    server.change(|w| {
        w.items[8]["updated_at"] = stamp(NOW - 5000);
        w.broken = vec![(String::from("issues/9/comments"), answer(502, &[], &serde_json::json!({})))];
    });
    let mut page = Page::new();
    let (s, edited) = (Arc::clone(&server), AtomicBool::new(false));
    page.on_sleep = Some(Box::new(move |now| {
        if !edited.swap(true, Ordering::SeqCst) {
            s.change(|w| {
                let c = &mut w.comments.get_mut(&26).expect("comments")[0];
                c["body"] = serde_json::json!("edited meanwhile");
                c["updated_at"] = serde_json::json!(crate::time::format_iso8601_ms(now));
                w.items[27]["updated_at"] = serde_json::json!(crate::time::format_iso8601_ms(now + 1000));
            });
        }
    }));
    let (done, repo) = run_on(&server, repo, &MigrateOptions::default(), &page);
    assert_eq!(done.expect("run").stopped, None);
    let later = Page::new();
    later.now.store(NOW + 3_600_000, Ordering::SeqCst);
    let (done, repo) = run_on(&server, repo, &MigrateOptions::default(), &later);
    assert_eq!(done.expect("run").stopped, None);
    let report = prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source");
    assert!(report.proves_the_copy(), "{:?}", report.findings);
}

#[test]
fn a_reply_deleted_in_a_discussion_does_not_break_the_proof() {
    let server = small();
    let (_, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    server.change(|w| {
        // The second review of pull request 26 holds one reply.
        let reviews = w.reviews.get_mut(&26).expect("reviews");
        reviews[1].1.clear();
        reviews[1].0["comments_count"] = serde_json::json!(0);
    });
    let report = prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source");
    assert!(report.proves_the_copy(), "{:?}", report.findings);
    assert_eq!(report.findings.len(), 1);
}

#[test]
fn access_that_ends_while_the_files_are_read_makes_no_file_gone() {
    let server = small();
    // From the third release file on the server says 404, to the repository as well.
    let lost = |path: &str| (String::from(path), answer(404, &[], &serde_json::json!({})));
    server.change(|w| w.broken = vec![lost("releases/download/v0.4/shop-4.tar.gz"), lost("nothing")]);
    let s = Arc::clone(&server);
    struct Ends(Arc<ForgejoStandIn>, Account);
    impl Source for Ends {
        fn open(&mut self) -> Result<Box<dyn Provider + Send>, ForgeError> {
            self.1.open()
        }
        fn file_door(&mut self, _host: &str, _signed: bool) -> Result<Box<dyn ApiTransport>, ForgeError> {
            struct Closed(Arc<ForgejoStandIn>, std::sync::atomic::AtomicUsize);
            impl ApiTransport for Closed {
                fn kind(&self) -> crate::transport::TransportKind {
                    crate::transport::TransportKind::Http
                }
                fn send(&self, request: &crate::transport::ApiRequest) -> Result<ApiReply, ForgeError> {
                    if self.1.fetch_add(1, Ordering::SeqCst) < 5 {
                        return self.0.web(true).send(request);
                    }
                    self.0.change(|w| w.broken = vec![(String::from("repos/mia/shop"), answer(404, &[], &serde_json::json!({}))); 9]);
                    Ok(answer(404, &[], &serde_json::json!({})))
                }
            }
            Ok(Box::new(Closed(Arc::clone(&self.0), std::sync::atomic::AtomicUsize::new(0))))
        }
    }
    let mut store = ShardStore::new(MemRepo::new());
    let mut source = Ends(s, Account(Arc::clone(&server), 0));
    let done = migrate(&mut source, &ctx(), &mut store, &CryptoHasher, &MigrateOptions::default(), &Page::new()).expect("run");
    assert_eq!(done.stopped, Some(ForgeError::NotFound));
    server.change(|w| w.broken.clear());
    let report = prove_it(&server, &store, Depth::Full).expect("source");
    assert!(!report.proves_the_copy());
    let (done, repo) = run_on(&server, Dying::never(store.repo), &MigrateOptions::default(), &Page::new());
    assert_eq!(done.expect("run").stopped, None);
    assert!(prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source").proves_the_copy());
}

#[test]
fn a_file_the_list_still_names_is_a_loss_and_is_asked_for_again() {
    let server = small();
    let path = String::from("mia/shop/releases/download/v0.1/shop-1.tar.gz");
    let mut bytes = Vec::new();
    server.change(|w| bytes = w.files.remove(&path).expect("file"));
    let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
    assert_eq!(done.expect("run").stopped, None);
    let store = ShardStore::new(repo.inner);
    assert!(!prove_it(&server, &store, Depth::Full).expect("source").proves_the_copy());
    server.change(|w| {
        w.files.insert(path, bytes);
    });
    let (done, repo) = run_on(&server, Dying::never(store.repo), &MigrateOptions::default(), &Page::new());
    assert_eq!(done.expect("run").files_copied, 1);
    assert!(prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source").proves_the_copy());
}

#[test]
fn a_server_that_writes_another_name_into_its_addresses_gives_its_files() {
    for name in ["http://localhost:3000", "http://git.example", "https://git.example:443", "https://old.example"] {
        let mut world = World::big(NOW, 26, 0, 3);
        let swap = |v: &serde_json::Value| -> serde_json::Value {
            let text = v.to_string().replace("\"browser_download_url\":\"https://git.example", &format!("\"browser_download_url\":\"{name}"));
            serde_json::from_str(&text).expect("json")
        };
        world.releases = world.releases.iter().map(swap).collect();
        world.items = world.items.iter().map(swap).collect();
        for list in world.comments.values_mut() {
            *list = list.iter().map(swap).collect();
        }
        let server = ForgejoStandIn::new(world);
        let (done, repo) = run_on(&server, Dying::never(MemRepo::new()), &MigrateOptions::default(), &Page::new());
        let done = done.expect("run");
        assert!(done.links.iter().all(|l| l.reason == LinkReason::Gone), "{name}: {:?}", done.links);
        assert!(prove_it(&server, &ShardStore::new(repo.inner), Depth::Full).expect("source").proves_the_copy(), "{name}");
    }
}

/// A public GitHub whose upload host never answers and whose avatars want a sign-in.
struct DeadUploads(Arc<AtomicU64>);

impl ApiTransport for DeadUploads {
    fn kind(&self) -> crate::transport::TransportKind {
        crate::transport::TransportKind::Http
    }
    fn send(&self, request: &crate::transport::ApiRequest) -> Result<ApiReply, ForgeError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let links: String = (0..30).map(|n| format!("https://github.com/user-attachments/assets/{} ", uuid(n))).collect();
        let user = |n: u64| serde_json::json!({"login": format!("u{n}"), "id": n, "avatar_url": format!("https://avatars.githubusercontent.com/u/{n}?v=4")});
        let issue = |n: u64| serde_json::json!({
            "number": n, "title": "T", "state": "open", "body": links, "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z", "comments": 0, "user": user(n),
        });
        let asset = |n: u64| serde_json::json!({"id": n, "name": format!("a{n}"), "size": 3, "browser_download_url": format!("https://github.com/a/b/releases/download/v1/a{n}")});
        let path = request.path.as_str();
        Ok(match path {
            "repos/a/b" => answer(200, &[], &serde_json::json!({"name": "b", "full_name": "a/b", "private": false})),
            p if p.starts_with("repos/a/b/issues?") => answer(200, &[], &serde_json::json!([issue(1), issue(2), issue(3)])),
            p if p.starts_with("repos/a/b/releases?") => {
                answer(200, &[], &serde_json::json!([{"tag_name": "v1", "assets": [asset(1), asset(2)]}]))
            }
            p if p.starts_with("repos/a/b/releases/assets/") => ApiReply { status: 200, headers: Vec::new(), body: b"abc".to_vec() },
            p if p.starts_with("user-attachments/") => return Err(ForgeError::Transport(String::from("refused group"))),
            p if p.starts_with("u/") => answer(401, &[], &serde_json::json!({})),
            _ => answer(200, &[], &serde_json::json!([])),
        })
    }
}

impl Source for DeadUploads {
    fn open(&mut self) -> Result<Box<dyn Provider + Send>, ForgeError> {
        let session = Session::new(Box::new(DeadUploads(Arc::clone(&self.0))), ApiRoot::github_com());
        Ok(Box::new(crate::github::GithubProvider::new(session, "github.com")))
    }
    fn file_door(&mut self, _host: &str, _signed: bool) -> Result<Box<dyn ApiTransport>, ForgeError> {
        Ok(Box::new(DeadUploads(Arc::clone(&self.0))))
    }
}

#[test]
fn uploads_and_pictures_that_do_not_come_hold_up_no_release_file_and_cost_little() {
    let ctx = DrainContext::new(ForgeKind::Github, "github.com", RepoPath::new("a", "b"));
    let mut store = ShardStore::new(MemRepo::new());
    let mut source = DeadUploads(Arc::default());
    let page = Page::new();
    let done = migrate(&mut source, &ctx, &mut store, &CryptoHasher, &MigrateOptions::default(), &page).expect("run");
    assert_eq!(done.stopped, None, "a picture that wants a sign-in is no reason to sign in again");
    let index = store.file_index(&CryptoHasher).expect("index");
    let copied = index.files.values().filter(|r| matches!(r.owner, Owner::Release(_)) && r.state.is_ok()).count();
    assert_eq!(copied, 2);
    assert_eq!(done.links.iter().filter(|l| l.reason == LinkReason::Refused).count(), 30 + 3);
    let asked = source.0.load(Ordering::SeqCst);
    assert!(asked < 60, "{asked} calls: no signed address is asked for in a public repository");
}

#[test]
fn blocks_of_a_file_that_never_gets_complete_count_against_the_cap() {
    let big = BLOCK * 5;
    let mut world = World::big(NOW, 0, 0, 0);
    let asset = |n: u64| crate::standin_forgejo::asset(n, &format!("f{n}"), big, &format!("https://git.example/mia/shop/releases/download/v1/f{n}"));
    world.releases = vec![serde_json::json!({"tag_name": "v1", "name": "", "body": "", "created_at": "2026-01-01T00:00:00Z", "assets": [asset(1), asset(2), asset(3)]})];
    for n in 1..=3 {
        world.files.insert(format!("mia/shop/releases/download/v1/f{n}"), vec![n as u8; big]);
    }
    let server = ForgejoStandIn::new(world);
    /// Gives the first four blocks of every file and then a page.
    struct Stops(Arc<ForgejoStandIn>);
    impl ApiTransport for Stops {
        fn kind(&self) -> crate::transport::TransportKind {
            crate::transport::TransportKind::Http
        }
        fn send(&self, request: &crate::transport::ApiRequest) -> Result<ApiReply, ForgeError> {
            let last = format!("bytes={}-", BLOCK * 4);
            if request.headers.iter().any(|(_, v)| v.starts_with(&last)) {
                return Ok(answer(403, &[], &serde_json::json!({})));
            }
            self.0.web(true).send(request)
        }
    }
    struct Hostile(Account);
    impl Source for Hostile {
        fn open(&mut self) -> Result<Box<dyn Provider + Send>, ForgeError> {
            self.0.open()
        }
        fn file_door(&mut self, _host: &str, _signed: bool) -> Result<Box<dyn ApiTransport>, ForgeError> {
            Ok(Box::new(Stops(Arc::clone(&self.0 .0))))
        }
    }
    let mut options = MigrateOptions::default();
    options.files.cap = (BLOCK * 6) as u64;
    let mut store = ShardStore::new(MemRepo::new());
    let done = migrate(&mut Hostile(Account(server, 0)), &ctx(), &mut store, &CryptoHasher, &options, &Page::new()).expect("run");
    let reasons: Vec<LinkReason> = done.links.iter().map(|l| l.reason).collect();
    assert_eq!(reasons, [LinkReason::Refused, LinkReason::OverCap, LinkReason::OverCap]);
}

#[test]
fn a_file_of_the_copy_that_is_not_the_one_github_names_is_found_by_its_bytes() {
    // Somebody who may write the refs put another file under the record.
    let ctx = DrainContext::new(ForgeKind::Github, "github.com", RepoPath::new("a", "b"));
    let mut store = ShardStore::new(MemRepo::new());
    let mut source = Hashed;
    let done = migrate(&mut source, &ctx, &mut store, &CryptoHasher, &MigrateOptions::default(), &Page::new()).expect("run");
    assert_eq!(done.files_copied, 1);
    let proof = |store: &ShardStore<MemRepo>| {
        prove(&mut Hashed, &ctx, store, &CryptoHasher, Depth::Full, &Page::new()).expect("store").expect("source")
    };
    assert!(proof(&store).proves_the_copy());
    let mut record = store.file_index(&CryptoHasher).expect("index").files.into_values().next().expect("record");
    let blocks = store.put_blocks(&[b"abd"], &CryptoHasher).expect("put");
    record.seq += 1;
    record.state = Ok(Content { id: blocks[0].clone(), size: 3, blocks });
    store.save_files(&[record], &CryptoHasher).expect("save");
    let report = proof(&store);
    assert!(!report.proves_the_copy());
    assert_eq!(report.findings[0].parts, ["bytes"]);
}

/// A GitHub with one release file and its hash.
struct Hashed;

impl ApiTransport for Hashed {
    fn kind(&self) -> crate::transport::TransportKind {
        crate::transport::TransportKind::Http
    }
    fn send(&self, request: &crate::transport::ApiRequest) -> Result<ApiReply, ForgeError> {
        // SHA-256 of "abc" (FIPS 180-4).
        let digest = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        Ok(match request.path.as_str() {
            "repos/a/b" => answer(200, &[], &serde_json::json!({"name": "b", "full_name": "a/b", "private": false})),
            // The repository is called b2 now: the old name still gives the lists.
            "repos/a/b2/releases/assets/1" => ApiReply { status: 200, headers: Vec::new(), body: b"abc".to_vec() },
            p if p.starts_with("repos/a/b/releases?") => answer(200, &[], &serde_json::json!([{"tag_name": "v1", "assets": [
                {"id": 1, "name": "a", "size": 3, "digest": digest, "url": "https://api.github.com/repos/a/b2/releases/assets/1", "browser_download_url": "https://github.com/a/b/releases/download/v1/a"}]}])),
            _ => answer(200, &[], &serde_json::json!([])),
        })
    }
}

impl Source for Hashed {
    fn open(&mut self) -> Result<Box<dyn Provider + Send>, ForgeError> {
        Ok(Box::new(crate::github::GithubProvider::new(Session::new(Box::new(Hashed), ApiRoot::github_com()), "github.com")))
    }
    fn file_door(&mut self, _host: &str, _signed: bool) -> Result<Box<dyn ApiTransport>, ForgeError> {
        Ok(Box::new(Hashed))
    }
}

#[test]
fn a_file_bigger_than_half_of_the_room_that_is_left_is_copied() {
    let big = BLOCK * 5;
    let mut world = World::big(NOW, 0, 0, 0);
    let url = "https://git.example/mia/shop/releases/download/v1/f";
    world.releases = vec![serde_json::json!({"tag_name": "v1", "name": "", "body": "", "created_at": "2026-01-01T00:00:00Z",
        "assets": [crate::standin_forgejo::asset(1, "f", big, url)]})];
    world.files.insert(String::from("mia/shop/releases/download/v1/f"), vec![1; big]);
    let mut options = MigrateOptions::default();
    options.files.cap = (BLOCK * 6) as u64;
    let (done, _) = run_on(&ForgejoStandIn::new(world), Dying::never(MemRepo::new()), &options, &Page::new());
    let done = done.expect("run");
    assert_eq!((done.files_copied, done.links.len()), (1, 0));
}

#[test]
fn a_big_file_that_came_damaged_begins_anew_in_the_next_run() {
    let big: Vec<u8> = (0..BLOCK * 5).map(|i| (i % 249) as u8).collect();
    let digest = format!("sha256:{}", hex(&azul_crypto::hash::hash(azul_crypto::hash::HashAlg::Sha256, &big).bytes));
    /// Gives a wrong first block while `wrong` is set.
    struct Hub(Arc<Vec<u8>>, String, Arc<AtomicBool>);
    impl Hub {
        fn again(&self) -> Hub {
            Hub(Arc::clone(&self.0), self.1.clone(), Arc::clone(&self.2))
        }
    }
    impl ApiTransport for Hub {
        fn kind(&self) -> crate::transport::TransportKind {
            crate::transport::TransportKind::Http
        }
        fn send(&self, request: &crate::transport::ApiRequest) -> Result<ApiReply, ForgeError> {
            let path = request.path.as_str();
            if path == "repos/a/b/releases/assets/1" {
                let range = request.headers.iter().find(|(n, _)| n == "Range").map(|(_, v)| v.clone()).expect("range");
                let from: usize = range.trim_start_matches("bytes=").split('-').next().and_then(|n| n.parse().ok()).expect("from");
                let end = (from + BLOCK).min(self.0.len());
                let mut body = self.0[from..end].to_vec();
                if from == 0 && self.2.load(Ordering::SeqCst) {
                    body[0] ^= 1;
                }
                return Ok(ApiReply {
                    status: 206,
                    headers: vec![
                        (String::from("ETag"), String::from("\"same\"")),
                        (String::from("Content-Range"), format!("bytes {from}-{}/{}", end - 1, self.0.len())),
                    ],
                    body,
                });
            }
            Ok(match path {
                "repos/a/b" => answer(200, &[], &serde_json::json!({"name": "b", "full_name": "a/b"})),
                p if p.starts_with("repos/a/b/releases?") => answer(200, &[], &serde_json::json!([{"tag_name": "v1", "assets": [
                    {"id": 1, "name": "a", "size": self.0.len(), "digest": self.1, "browser_download_url": "https://github.com/a/b/releases/download/v1/a"}]}])),
                _ => answer(200, &[], &serde_json::json!([])),
            })
        }
    }
    impl Source for Hub {
        fn open(&mut self) -> Result<Box<dyn Provider + Send>, ForgeError> {
            Ok(Box::new(crate::github::GithubProvider::new(Session::new(Box::new(self.again()), ApiRoot::github_com()), "github.com")))
        }
        fn file_door(&mut self, _host: &str, _signed: bool) -> Result<Box<dyn ApiTransport>, ForgeError> {
            Ok(Box::new(self.again()))
        }
    }
    let ctx = DrainContext::new(ForgeKind::Github, "github.com", RepoPath::new("a", "b"));
    let mut store = ShardStore::new(MemRepo::new());
    let mut source = Hub(Arc::new(big), digest, Arc::new(AtomicBool::new(true)));
    let mut run = |source: &mut Hub| migrate(source, &ctx, &mut store, &CryptoHasher, &MigrateOptions::default(), &Page::new()).expect("run");
    let first = run(&mut source);
    assert_eq!(first.links.iter().map(|l| l.reason).collect::<Vec<_>>(), [LinkReason::Damaged]);
    source.2.store(false, Ordering::SeqCst);
    assert_eq!(run(&mut source).files_copied, 1);
}
