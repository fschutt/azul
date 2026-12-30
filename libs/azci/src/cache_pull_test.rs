//! `azci cache pull`: the pages of the list, the plan, the pace, the stops, the removal of entries of signers that left the pool, and the
//! requests of the store in the mode of the pull. The shared cache is a store in this process that is not trusted, so every entry it answers
//! is judged as a build judges it; no request leaves the process.

use std::fs;

use azul_crypto::hash::HashRole;

use super::*;
use crate::scratch::Scratch;
use crate::{
    cache::{blob_id, id_of, Meta, Output, Place, Producer, Signer},
    cache_trust::{sign_entry, Pool, Signing},
};

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-pull-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

fn key_of(text: &str) -> String {
    id_of(HashRole::Id, &[text.as_bytes()])
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|a| a.to_string()).collect()
}

fn unsigned(name: &str, key: &str, data: &[u8], compile_ms: u64) -> Entry {
    Entry {
        key: key.to_string(),
        crate_name: name.to_string(),
        version: "1.2.3".to_string(),
        target: "x86_64-unknown-linux-gnu".to_string(),
        toolchain: String::new(),
        meta: Meta::default(),
        signer: None,
        scope: POOL_SCOPE.to_string(),
        producer: Producer { azci: "test".to_string(), rustc: "rustc 1.100.1".to_string(), os: "linux".to_string(), arch: "x86_64".to_string(), node: "local".to_string(), at_s: 7 },
        outputs: vec![Output { name: format!("lib{name}.rlib"), blob: blob_id(data), size: data.len() as u64 }],
        stderr: String::new(),
        compile_ms,
        verified: 0,
        bad: false,
        ecosystem: crate::cache::RUST.to_string(),
        action: String::new(),
        lane: String::new(),
    }
}

/// The shared cache of the tests: the entries and files it holds, the keys that were asked for, and switches for a 429 and for failures.
#[derive(Default)]
struct Net {
    entries: Mutex<BTreeMap<String, Vec<Entry>>>,
    blobs: Mutex<BTreeMap<String, Vec<u8>>>,
    asked: Mutex<Vec<String>>,
    /// The ids of the files that were asked for.
    blobs_asked: Mutex<Vec<String>>,
    /// From this request on (counting from 1) the host answers 429: no entry, and the flag the sender sets.
    limit_at: Mutex<Option<usize>>,
    limited: AtomicBool,
    fail: AtomicBool,
    /// The ecosystems the pull made a chain for, in the order it asked.
    chains: Mutex<Vec<String>>,
}

struct Handle(Arc<Net>);

impl CacheStore for Handle {
    fn label(&self) -> String {
        "cache.test".to_string()
    }

    fn place(&self) -> Place {
        Place::Internet
    }

    fn entry(&self, key: &str) -> Result<Option<Entry>, String> {
        Ok(self.entries(key)?.into_iter().next())
    }

    fn entries(&self, key: &str) -> Result<Vec<Entry>, String> {
        let nth = {
            let mut asked = self.0.asked.lock().unwrap();
            asked.push(key.to_string());
            asked.len()
        };
        if self.0.fail.load(Ordering::SeqCst) {
            return Err("status 500".to_string());
        }
        if self.0.limit_at.lock().unwrap().is_some_and(|at| nth >= at) {
            self.0.limited.store(true, Ordering::SeqCst);
            return Ok(Vec::new());
        }
        Ok(self.0.entries.lock().unwrap().get(key).cloned().unwrap_or_default())
    }

    fn blob(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        self.0.blobs_asked.lock().unwrap().push(id.to_string());
        Ok(self.0.blobs.lock().unwrap().get(id).cloned())
    }
}

struct World {
    writer: Signing,
    outsider: Signing,
    net: Arc<Net>,
    rows: Vec<IndexRow>,
    dir: Scratch,
}

fn data_of(name: &str) -> Vec<u8> {
    format!("the bytes of {name}").into_bytes()
}

fn world(name: &str, crates: usize) -> World {
    let mut w = World { writer: Signing::generate().unwrap(), outsider: Signing::generate().unwrap(), net: Arc::new(Net::default()), rows: Vec::new(), dir: folder(name) };
    for i in 0..crates {
        w.add_crate(i);
    }
    w
}

impl World {
    fn writer_id(&self) -> String {
        self.writer.key_id().to_string()
    }

    fn pool_ids(&self) -> BTreeSet<String> {
        BTreeSet::from([self.writer_id()])
    }

    /// `crateN` signed by the writer, held by the shared cache and named by a row; the larger N, the longer its compile.
    fn add_crate(&mut self, i: usize) {
        let name = format!("crate{i}");
        self.add_entry(&name, 1000 + 100 * i as u64, true);
    }

    fn add_entry(&mut self, name: &str, compile_ms: u64, by_writer: bool) {
        let (key, data) = (key_of(name), data_of(name));
        let who = if by_writer { &self.writer } else { &self.outsider };
        let entry = sign_entry(who, &key, &unsigned(name, &key, &data, compile_ms)).unwrap();
        self.net.blobs.lock().unwrap().insert(blob_id(&data), data);
        self.net.entries.lock().unwrap().entry(key.clone()).or_default().push(entry);
        self.rows.push(IndexRow { key, signer: who.key_id().to_string(), ecosystem: "rust".to_string(), crate_name: name.to_string(), version: "1.2.3".to_string(), bytes: 1 << 20, compile_ms, added: 1 });
    }

    /// An entry of the ecosystem `go`, signed by the writer.
    fn add_go(&mut self, name: &str, compile_ms: u64) {
        let (key, data) = (key_of(name), data_of(name));
        let mut entry = unsigned(name, &key, &data, compile_ms);
        entry.ecosystem = "go".to_string();
        let entry = sign_entry(&self.writer, &key, &entry).unwrap();
        self.net.blobs.lock().unwrap().insert(blob_id(&data), data);
        self.net.entries.lock().unwrap().entry(key.clone()).or_default().push(entry);
        self.rows.push(IndexRow { key, signer: self.writer_id(), ecosystem: "go".to_string(), crate_name: name.to_string(), version: "1.2.3".to_string(), bytes: 1 << 20, compile_ms, added: 1 });
    }

    fn index(&self, limit: usize) -> FakeIndex {
        FakeIndex { rows: self.rows.clone(), limit, asked: Mutex::new(Vec::new()) }
    }

    fn requested(&self) -> Vec<String> {
        self.net.asked.lock().unwrap().clone()
    }

    fn local(&self) -> LocalStore {
        LocalStore::open(&self.dir, 1 << 30).unwrap()
    }

    fn pull(&self, settings: &Settings, index: &dyn IndexSource, own: Option<&str>, free: u64) -> Report {
        let lines = Mutex::new(Vec::<String>::new());
        let free_bytes = move || Some(free);
        let say = |line: &str| lines.lock().unwrap().push(line.to_string());
        let machine = Machine { pool: self.pool_ids(), own: own.map(str::to_string), free_bytes: &free_bytes, limited: &self.net.limited, say: &say };
        let (net, dir, keys) = (self.net.clone(), self.dir.clone(), self.writer.verify_keys());
        let make_chain = |ecosystem: &str| -> Result<ChainStore, String> {
            net.chains.lock().unwrap().push(ecosystem.to_string());
            let local = LocalStore::open(&dir, 1 << 30)?;
            let peer: Box<dyn CacheStore> = Box::new(Handle(net.clone()));
            Ok(ChainStore::new(local, vec![peer], true).with_trust(Trust::new(1, None, Ok(Pool::new(1, 100, &[keys.clone()])))))
        };
        pull(settings, &machine, index, &self.local(), &make_chain).unwrap()
    }
}

fn settings() -> Settings {
    Settings { wanted: Wanted::All, max_stored: None, keep_free: 0, folder_limit: 1 << 40, dry: false, workers: 1, only: None }
}

/// A list that serves its rows in pages of `limit` rows, ordered by key and signer as the host orders them.
struct FakeIndex {
    rows: Vec<IndexRow>,
    limit: usize,
    asked: Mutex<Vec<Option<String>>>,
}

impl IndexSource for FakeIndex {
    fn page(&self, after: Option<&str>) -> Result<IndexPage, String> {
        self.asked.lock().unwrap().push(after.map(str::to_string));
        let mut rows = self.rows.clone();
        rows.sort_by(|a, b| (a.key.as_str(), a.signer.as_str()).cmp(&(b.key.as_str(), b.signer.as_str())));
        let rest: Vec<IndexRow> = rows.into_iter().filter(|r| after.is_none_or(|a| format!("{}:{}", r.key, r.signer).as_str() > a)).collect();
        let page: Vec<IndexRow> = rest.iter().take(self.limit).cloned().collect();
        let next = (rest.len() > self.limit).then(|| format!("{}:{}", page[page.len() - 1].key, page[page.len() - 1].signer));
        Ok(IndexPage { rows: page, next })
    }
}

#[test]
fn a_page_of_the_list_is_read_as_the_host_sends_it() {
    let good = key_of("a");
    let text = format!(
        r#"{{"format":1,"count":2,"next":"{good}:{signer}","entries":[
            {{"key":"{good}","signer":"{signer}","ecosystem":"go","crate":"serde","version":"1.0.1","bytes":5000,"compile_ms":900,"added":3}},
            {{"key":"{older}","signer":"{signer}","crate":"x","version":"1","bytes":1,"compile_ms":1,"added":1}},
            {{"key":"{odd}","signer":"{signer}","ecosystem":"Go!","crate":"y","version":"1","bytes":1,"compile_ms":1,"added":1}},
            {{"key":"not a key","signer":"{signer}","crate":"x","version":"1","bytes":1,"compile_ms":1,"added":1}}]}}"#,
        signer = "ab".repeat(16),
        older = key_of("older"),
        odd = key_of("odd")
    );
    let page = parse_page(text.as_bytes()).unwrap();
    assert_eq!(page.rows.len(), 3, "a row whose key is no key is left out");
    assert_eq!(page.rows[0], IndexRow { key: good.clone(), signer: "ab".repeat(16), ecosystem: "go".to_string(), crate_name: "serde".to_string(), version: "1.0.1".to_string(), bytes: 5000, compile_ms: 900, added: 3 });
    assert_eq!(page.rows[1].ecosystem, "rust", "a host that names no ecosystem lists rust entries");
    assert_eq!(page.rows[2].ecosystem, "rust", "a name that is no ecosystem reads as rust");
    assert_eq!(page.next, Some(format!("{good}:{}", "ab".repeat(16))));
    assert!(parse_page(br#"{"format":2,"entries":[]}"#).unwrap_err().contains("format"));
    assert!(parse_page(b"<html>").unwrap_err().contains("no JSON"));
    assert_eq!(parse_page(br#"{"format":1,"next":null,"entries":[]}"#).unwrap().next, None);
}

#[test]
fn the_list_is_read_page_after_page_until_the_host_names_no_next_page() {
    let w = world("pages", 5);
    let index = w.index(2);
    let rows = read_index(&index).unwrap();
    assert_eq!(rows.len(), 5);
    let asked = index.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 3, "five rows in pages of two");
    assert_eq!(asked[0], None);
    assert!(asked[1].is_some() && asked[2].is_some());
    struct Loop;
    impl IndexSource for Loop {
        fn page(&self, _after: Option<&str>) -> Result<IndexPage, String> {
            Ok(IndexPage { rows: Vec::new(), next: Some("same".to_string()) })
        }
    }
    assert!(read_index(&Loop).unwrap_err().contains("repeats"));
}

#[test]
fn the_plan_puts_the_longest_compile_first_and_counts_what_it_skips() {
    let (signer, outsider) = ("a".repeat(32), "b".repeat(32));
    let row = |name: &str, signer: &str, compile_ms: u64| IndexRow { key: key_of(name), signer: signer.to_string(), ecosystem: "rust".to_string(), crate_name: name.to_string(), version: "1.0.0".to_string(), bytes: 10, compile_ms, added: 1 };
    let rows = vec![row("fast", &signer, 100), row("slow", &signer, 9000), row("mid", &signer, 500), row("kept", &signer, 700), row("alien", &outsider, 800), row("both", &outsider, 50), row("both", &signer, 60)];
    let pool = BTreeSet::from([signer.clone()]);
    let kept = key_of("kept");
    let plan = plan(&rows, &pool, &Wanted::All, &|key| key == kept);
    let order: Vec<&str> = plan.fetch.iter().map(|i| i.crate_name.as_str()).collect();
    assert_eq!(order, ["slow", "mid", "fast", "both"]);
    assert_eq!((plan.here, plan.left_out, plan.not_wanted), (1, 1, 0));
    let wanted = Wanted::Pairs(BTreeSet::from([("fast".to_string(), "1.0.0".to_string()), ("slow".to_string(), "1.0.0".to_string())]));
    let plan = super::plan(&rows, &pool, &wanted, &|_| false);
    assert_eq!(plan.fetch.iter().map(|i| i.crate_name.as_str()).collect::<Vec<_>>(), ["slow", "fast"]);
    assert_eq!((plan.left_out, plan.not_wanted), (1, 3));
}

#[test]
fn a_pull_copies_every_entry_the_folder_lacks_and_the_next_pull_asks_for_none() {
    let w = world("all", 5);
    let index = w.index(2);
    let report = w.pull(&settings(), &index, None, u64::MAX);
    assert_eq!((report.rows, report.fetched, report.here, report.missing, report.refused, report.failed), (5, 5, 0, 0, 0, 0));
    assert_eq!(report.stopped, None);
    assert_eq!(report.stored_bytes, 5 << 20);
    assert_eq!(report.plain_bytes, (0..5).map(|i| data_of(&format!("crate{i}")).len() as u64).sum::<u64>());
    let local = w.local();
    assert_eq!((local.usage().entries, local.usage().blobs), (5, 5));
    assert!(local.holds(&key_of("crate3")));
    assert_eq!(w.requested().len(), 5);
    assert_eq!(index.asked.lock().unwrap().len(), 3);
    let again = w.pull(&settings(), &w.index(2), None, u64::MAX);
    assert_eq!((again.fetched, again.here), (0, 5));
    assert_eq!(w.requested().len(), 5, "the entries of the folder are not asked for again");
}

#[test]
fn a_pull_that_stopped_at_max_mb_goes_on_where_it_ended() {
    let w = world("max", 5);
    let mut limited = settings();
    limited.max_stored = Some(2 << 20);
    let first = w.pull(&limited, &w.index(10), None, u64::MAX);
    assert_eq!(first.fetched, 2);
    assert!(first.stopped.as_deref().is_some_and(|why| why.contains("--max-mb")), "{:?}", first.stopped);
    let second = w.pull(&settings(), &w.index(10), None, u64::MAX);
    assert_eq!((second.fetched, second.here), (3, 2));
    assert_eq!(w.requested().len(), 5);
}

#[test]
fn an_entry_that_came_to_the_host_after_the_first_pull_is_the_only_one_fetched() {
    let mut w = world("delta", 4);
    assert_eq!(w.pull(&settings(), &w.index(3), None, u64::MAX).fetched, 4);
    w.add_crate(9);
    let report = w.pull(&settings(), &w.index(3), None, u64::MAX);
    assert_eq!((report.fetched, report.here), (1, 4));
    assert_eq!(w.requested().len(), 5);
}

#[test]
fn entries_of_signers_outside_the_pool_are_left_out_and_a_key_with_a_signer_of_the_pool_is_fetched() {
    let mut w = world("outside", 2);
    w.add_entry("alien", 5000, false);
    w.add_entry("both", 400, false);
    w.add_entry("both", 400, true);
    let report = w.pull(&settings(), &w.index(4), None, u64::MAX);
    assert_eq!((report.fetched, report.left_out), (3, 1));
    assert!(!w.requested().contains(&key_of("alien")));
    assert!(w.local().holds(&key_of("both")) && !w.local().holds(&key_of("alien")));
}

#[test]
fn three_workers_fetch_each_entry_once() {
    let w = world("workers", 12);
    let mut three = settings();
    three.workers = 3;
    let report = w.pull(&three, &w.index(5), None, u64::MAX);
    assert_eq!(report.fetched, 12);
    let asked = w.requested();
    assert_eq!(asked.len(), 12);
    assert_eq!(asked.iter().collect::<BTreeSet<_>>().len(), 12, "no entry twice");
    assert_eq!(w.local().usage().entries, 12);
}

#[test]
fn an_entry_of_another_target_or_rustc_is_left_alone_before_any_file_is_asked_for() {
    let mut w = world("hosts", 3);
    for (name, target, rustc) in [("mac", "aarch64-apple-darwin", "rustc 1.100.1"), ("old", "x86_64-unknown-linux-gnu", "rustc 1.99.0")] {
        let (key, data) = (key_of(name), data_of(name));
        let mut entry = unsigned(name, &key, &data, 500);
        entry.target = target.to_string();
        entry.producer.rustc = rustc.to_string();
        let entry = sign_entry(&w.writer, &key, &entry).unwrap();
        w.net.blobs.lock().unwrap().insert(blob_id(&data), data);
        w.net.entries.lock().unwrap().entry(key.clone()).or_default().push(entry);
        w.rows.push(IndexRow { key, signer: w.writer_id(), ecosystem: "rust".to_string(), crate_name: name.to_string(), version: "1.2.3".to_string(), bytes: 1 << 20, compile_ms: 500, added: 1 });
    }
    let mut here = settings();
    here.only = Some(("x86_64-unknown-linux-gnu".to_string(), "rustc 1.100.1".to_string()));
    let report = w.pull(&here, &w.index(10), None, u64::MAX);
    assert_eq!((report.fetched, report.other_host, report.failed, report.missing), (3, 2, 0, 0));
    assert!(w.local().holds(&key_of("crate0")) && !w.local().holds(&key_of("mac")) && !w.local().holds(&key_of("old")));
    let files = w.net.blobs_asked.lock().unwrap().clone();
    assert_eq!(files.len(), 3, "one file for each entry that is taken");
    assert!(!files.contains(&blob_id(&data_of("mac"))) && !files.contains(&blob_id(&data_of("old"))), "{files:?}");
    // without the filter the rest comes too
    let all = w.pull(&settings(), &w.index(10), None, u64::MAX);
    assert_eq!((all.fetched, all.here, all.other_host), (2, 3, 0));
    assert!(w.local().holds(&key_of("mac")) && w.local().holds(&key_of("old")));
}

#[test]
fn an_entry_of_go_is_left_alone_for_its_machine_and_never_for_a_rustc() {
    let mut w = world("other-go", 0);
    for (name, target) in [("here", crate::cache_goprog::this_machine()), ("there", "plan9-mips".to_string())] {
        let (key, data) = (key_of(name), data_of(name));
        let mut entry = unsigned(name, &key, &data, 500);
        entry.ecosystem = "go".to_string();
        entry.target = target;
        entry.producer.rustc = String::new();
        let entry = sign_entry(&w.writer, &key, &entry).unwrap();
        w.net.blobs.lock().unwrap().insert(blob_id(&data), data);
        w.net.entries.lock().unwrap().entry(key.clone()).or_default().push(entry);
        w.rows.push(IndexRow { key, signer: w.writer_id(), ecosystem: "go".to_string(), crate_name: name.to_string(), version: String::new(), bytes: 1 << 20, compile_ms: 500, added: 1 });
    }
    let mut here = settings();
    here.only = Some(("x86_64-unknown-linux-gnu".to_string(), "rustc 1.100.1".to_string()));
    let report = w.pull(&here, &w.index(10), None, u64::MAX);
    assert_eq!((report.fetched, report.other_host, report.failed, report.missing), (1, 1, 0, 0));
    assert!(w.local().holds(&key_of("here")) && !w.local().holds(&key_of("there")));
}

#[test]
fn a_lock_file_and_a_dependency_graph_name_the_entries_that_are_wanted() {
    let w = world("lock", 4);
    let lock = "[[package]]\nname = \"crate1\"\nversion = \"1.2.3\"\n\n[[package]]\nname = \"crate-2\"\nversion = \"1.2.3\"\n\n[[package]]\nname = \"crate3\"\nversion = \"9.9.9\"\n";
    let pairs = pairs_of_lock(lock).unwrap();
    assert_eq!(pairs, BTreeSet::from([("crate1".to_string(), "1.2.3".to_string()), ("crate_2".to_string(), "1.2.3".to_string()), ("crate3".to_string(), "9.9.9".to_string())]));
    assert!(pairs_of_lock("name = 1").unwrap_err().contains("no package"));
    let mut only = settings();
    only.wanted = Wanted::Pairs(pairs);
    let report = w.pull(&only, &w.index(10), None, u64::MAX);
    assert_eq!((report.fetched, report.not_wanted), (1, 3), "crate1 has the version that is named; crate3 has another version");
    assert!(w.local().holds(&key_of("crate1")));
}

#[test]
fn a_target_takes_the_pairs_of_rust_and_the_whole_of_the_other_ecosystems_and_each_entry_goes_by_its_own_route() {
    let mut w = world("ecosystems", 2);
    w.add_go("github.com/google/uuid", 5000);
    let (go_key, rust_key, other_key) = (key_of("github.com/google/uuid"), key_of("crate1"), key_of("crate0"));
    let rust_pair = ("crate1".to_string(), "1.2.3".to_string());
    // a pair of rust never names an entry of go, whatever the name and the version are
    let rows = w.rows.clone();
    let pool = w.pool_ids();
    let only_pairs = Wanted::Pairs(BTreeSet::from([rust_pair.clone(), ("github.com/google/uuid".to_string(), "1.2.3".to_string())]));
    assert_eq!(plan(&rows, &pool, &only_pairs, &|_| false).fetch.iter().map(|i| i.key.clone()).collect::<Vec<_>>(), [rust_key.clone()]);
    let mut target = settings();
    target.wanted = Wanted::Targets { pairs: BTreeSet::from([rust_pair]), whole: BTreeSet::from(["go".to_string()]) };
    let planned = plan(&rows, &pool, &target.wanted, &|_| false);
    assert_eq!(planned.fetch.iter().map(|i| (i.ecosystem.as_str(), i.key.clone())).collect::<Vec<_>>(), [("go", go_key.clone()), ("rust", rust_key.clone())]);
    assert_eq!(planned.not_wanted, 1, "crate0 is in no lock file");
    let report = w.pull(&target, &w.index(10), None, u64::MAX);
    assert_eq!((report.fetched, report.not_wanted, report.refused, report.failed), (2, 1, 0, 0));
    assert!(w.local().holds(&go_key) && w.local().holds(&rust_key) && !w.local().holds(&other_key));
    let mut made = w.net.chains.lock().unwrap().clone();
    made.sort();
    assert_eq!(made, ["go", "rust"], "one chain for each ecosystem, made when its first entry is fetched");
    // the rust entries alone make one chain
    let w = world("ecosystems-rust", 2);
    w.pull(&settings(), &w.index(10), None, u64::MAX);
    assert_eq!(*w.net.chains.lock().unwrap(), ["rust"]);
}

#[test]
fn cargo_metadata_gives_the_package_and_what_it_depends_on() {
    let metadata = r#"{"packages":[
        {"id":"a 1.0.0","name":"app","version":"1.0.0"},{"id":"b 2.0.0","name":"left-pad","version":"2.0.0"},
        {"id":"c 3.0.0","name":"deep","version":"3.0.0"},{"id":"d 4.0.0","name":"other","version":"4.0.0"}],
        "resolve":{"nodes":[
        {"id":"a 1.0.0","deps":[{"pkg":"b 2.0.0"}]},{"id":"b 2.0.0","deps":[{"pkg":"c 3.0.0"}]},
        {"id":"c 3.0.0","deps":[]},{"id":"d 4.0.0","deps":[{"pkg":"c 3.0.0"}]}]}}"#;
    let pairs = pairs_of_metadata(metadata, "app").unwrap();
    assert_eq!(pairs, BTreeSet::from([("app".to_string(), "1.0.0".to_string()), ("left_pad".to_string(), "2.0.0".to_string()), ("deep".to_string(), "3.0.0".to_string())]));
    assert!(pairs_of_metadata(metadata, "missing").unwrap_err().contains("no such package"));
    assert!(pairs_of_metadata("{", "app").unwrap_err().contains("no JSON"));
}

#[test]
fn a_graph_cargo_fails_to_read_names_the_crate_and_the_two_ways_out() {
    let words = graph_failure("cargo", "error: failed to download `accesskit_macos v0.27.2`\n\nCaused by:\n  attempting to make an HTTP request, but --offline was specified\n");
    assert!(words.contains("cargo could not download `accesskit_macos v0.27.2`"), "{words}");
    assert!(words.contains("`cargo fetch` in the workspace") && words.contains("`azci cache pull --lock FILE`"), "{words}");
    let other = graph_failure("/opt/rust/bin/cargo", "\nerror: could not find `Cargo.toml` in `/x` or any parent directory\n");
    assert!(other.contains("cargo metadata stopped: error: could not find `Cargo.toml`"), "{other}");
    assert!(!other.contains("/opt/rust"), "the program is named by its file name: {other}");
}

#[cfg(unix)]
#[test]
fn graph_asks_the_cargo_program_and_a_failure_of_it_is_named() {
    let dir = folder("graph");
    let script = |name: &str, body: &str| {
        let path = dir.join(name);
        crate::scratch::write_exe(&path, &format!("#!/bin/sh\n{body}\n")).unwrap();
        path.display().to_string()
    };
    let asked = Asked { all: false, locks: Vec::new(), graph: Some("app".to_string()), target: None, manifests: Vec::new(), max_mb: None, keep_free_mb: 0, dry: false, workers: 4, all_hosts: false };
    fs::write(dir.join("Cargo.toml"), "").unwrap();
    let rust = |cargo: &str| Rust::of(&|name| (name == "CARGO").then(|| cargo.to_string()), &dir).unwrap();
    let failing = script("failing", "echo 'error: failed to download `bit-set v0.11.1`' >&2; exit 101");
    let words = wanted_of(&asked, &rust(&failing)).unwrap_err();
    assert!(words.contains("`bit-set v0.11.1`") && words.contains("failing could not download"), "{words}");
    let metadata = r#"{"packages":[{"id":"a","name":"app","version":"1.0.0"}],"resolve":{"nodes":[{"id":"a","deps":[]}]}}"#;
    let working = script("working", &format!("echo '{metadata}'"));
    assert_eq!(wanted_of(&asked, &rust(&working)).unwrap(), Wanted::Pairs(BTreeSet::from([("app".to_string(), "1.0.0".to_string())])));
    let absent = dir.join("absent").display().to_string();
    let words = wanted_of(&asked, &rust(&absent)).unwrap_err();
    assert!(words.contains("did not start") && words.contains("--lock FILE"), "{words}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_signer_that_left_the_pool_loses_its_entries_here_and_the_own_key_and_unsigned_entries_stay() {
    let w = world("left", 0);
    let local = w.local();
    let (gone, own) = ("aa".repeat(16), "bb".repeat(16));
    for (name, signer) in [("gone", Some(gone.clone())), ("own", Some(own.clone())), ("member", Some(w.writer_id())), ("plain", None)] {
        let data = data_of(name);
        local.put_blob(&blob_id(&data), &data).unwrap();
        let mut entry = unsigned(name, &key_of(name), &data, 100);
        entry.signer = signer.map(|key_id| Signer { suite: 3, key_id, sig: "00".to_string() });
        local.put_entry(&key_of(name), &entry).unwrap();
    }
    let mut dry = settings();
    dry.dry = true;
    let seen = w.pull(&dry, &w.index(2), Some(own.as_str()), u64::MAX);
    assert_eq!((seen.would_remove, seen.removed), (1, 0));
    assert!(local.holds(&key_of("gone")), "a dry pull removes none");
    let report = w.pull(&settings(), &w.index(2), Some(own.as_str()), u64::MAX);
    assert_eq!(report.removed, 1);
    assert!(!local.holds(&key_of("gone")) && local.holds(&key_of("own")) && local.holds(&key_of("member")) && local.holds(&key_of("plain")));
    assert_eq!(local.blob(&blob_id(&data_of("gone"))).unwrap(), None, "the file of the removed entry goes with it");
    assert!(local.blob(&blob_id(&data_of("own"))).unwrap().is_some());
}

#[test]
fn a_dry_pull_lists_the_work_and_sends_no_entry_request() {
    let w = world("dry", 3);
    let mut dry = settings();
    dry.dry = true;
    let report = w.pull(&dry, &w.index(2), None, u64::MAX);
    assert_eq!((report.would_fetch, report.would_fetch_bytes, report.fetched), (3, 3 << 20, 0));
    assert!(w.requested().is_empty());
    assert_eq!(w.local().usage().entries, 0);
    let lines = summary_lines(&report, &dry, 0, None);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with("pull (dry): 3 entries to copy (3 MiB stored)"), "{}", lines[0]);
}

#[test]
fn the_pull_stops_before_the_disk_has_less_free_than_keep_free_mb() {
    let w = world("disk", 3);
    let mut keep = settings();
    keep.keep_free = 6144 << 20;
    let report = w.pull(&keep, &w.index(5), None, 100 << 20);
    assert_eq!(report.fetched, 0);
    assert_eq!(report.stopped.as_deref(), Some("the disk has 100 MiB free, --keep-free-mb asks for 6144 MiB"));
    let lines = summary_lines(&report, &keep, 0, Some(100 << 20));
    assert_eq!(lines.last().map(String::as_str), Some("pull: stopped after 0 new entries: the disk has 100 MiB free, --keep-free-mb asks for 6144 MiB"), "{lines:?}");
    assert!(w.requested().is_empty());
}

#[test]
fn the_pull_stops_before_the_folder_passes_90_percent_of_its_limit() {
    let w = world("folder", 6);
    let mut small = settings();
    small.folder_limit = 5000;
    let report = w.pull(&small, &w.index(5), None, u64::MAX);
    assert_eq!(report.fetched, 3, "two entries of about 2 KB stay under 4500 bytes, the third crosses it");
    assert!(report.stopped.as_deref().is_some_and(|why| why.contains("90 percent")), "{:?}", report.stopped);
}

#[test]
fn a_429_ends_the_pull_and_the_next_call_goes_on() {
    let w = world("limited", 6);
    *w.net.limit_at.lock().unwrap() = Some(3);
    let report = w.pull(&settings(), &w.index(10), None, u64::MAX);
    assert_eq!((report.fetched, report.missing), (2, 0), "the request that got the 429 is no entry that is gone");
    assert!(report.stopped.as_deref().is_some_and(|why| why.contains("429")), "{:?}", report.stopped);
    *w.net.limit_at.lock().unwrap() = None;
    w.net.limited.store(false, Ordering::SeqCst);
    let next = w.pull(&settings(), &w.index(10), None, u64::MAX);
    assert_eq!((next.fetched, next.here), (4, 2));
}

#[test]
fn three_failed_requests_in_a_row_end_the_pull() {
    let w = world("down", 6);
    w.net.fail.store(true, Ordering::SeqCst);
    let report = w.pull(&settings(), &w.index(10), None, u64::MAX);
    assert_eq!((report.fetched, report.failed), (0, 3));
    assert!(report.stopped.as_deref().is_some_and(|why| why.contains("three times")), "{:?}", report.stopped);
    assert_eq!(w.requested().len(), 3);
}

#[test]
fn an_entry_the_judgement_refuses_is_counted_with_its_line_and_no_file_of_it_is_kept() {
    let mut w = world("refused", 1);
    // the list names the writer; the host sends an entry that the outsider signed
    let key = key_of("forged");
    let entry = sign_entry(&w.outsider, &key, &unsigned("forged", &key, &data_of("forged"), 99_999)).unwrap();
    w.net.blobs.lock().unwrap().insert(blob_id(&data_of("forged")), data_of("forged"));
    w.net.entries.lock().unwrap().insert(key.clone(), vec![entry]);
    let writer = w.writer_id();
    w.rows.push(IndexRow { key: key.clone(), signer: writer, ecosystem: "rust".to_string(), crate_name: "forged".to_string(), version: "1.2.3".to_string(), bytes: 100, compile_ms: 99_999, added: 1 });
    let report = w.pull(&settings(), &w.index(10), None, u64::MAX);
    assert_eq!((report.fetched, report.refused), (1, 1));
    assert!(report.refusals[0].starts_with("forged 1.2.3: ") && report.refusals[0].contains("entry refused"), "{:?}", report.refusals);
    assert!(!w.local().holds(&key));
    assert_eq!(w.local().usage().blobs, 1, "only the file of the entry that was believed");
}

#[test]
fn the_requests_start_at_most_once_in_a_gap_and_a_gap_that_passed_is_not_owed() {
    let pace = Pace::new(25);
    let gap = Duration::from_millis(40);
    assert_eq!(pace.slot(Duration::ZERO), Duration::ZERO);
    assert_eq!(pace.slot(Duration::ZERO), gap);
    assert_eq!(pace.slot(Duration::ZERO), gap * 2);
    assert_eq!(pace.slot(Duration::from_secs(1)), Duration::ZERO, "a request after a quiet second goes at once");
    assert_eq!(pace.slot(Duration::from_secs(1)), gap);
    // 25 requests of one instant take a second
    let burst = Pace::new(25);
    let last = (0..25).map(|_| burst.slot(Duration::ZERO)).last().unwrap();
    assert_eq!(last, Duration::from_millis(960));
}

#[test]
fn the_pace_of_a_pull_stays_under_what_the_host_allows_and_the_pull_names_it() {
    assert!(PER_SECOND * 60 <= HOST_PER_MINUTE / 4 * 3, "{PER_SECOND} requests a second leave a quarter of {HOST_PER_MINUTE} a minute free");
    // as many requests as the host allows in a minute, all ready at once: the last waits more than a minute
    let pace = Pace::new(PER_SECOND);
    let last = (0..HOST_PER_MINUTE).map(|_| pace.slot(Duration::ZERO)).last().unwrap();
    assert!(last >= Duration::from_secs(60), "{last:?}");
    assert_eq!(WORKERS, 4, "four entries at a time");
    assert_eq!(
        pace_line(PER_SECOND, WORKERS),
        "pull: at most 30 requests a second (1800 a minute) for the whole pull, 4 entries at a time; the host allows 2400 requests a minute for one address"
    );
    assert!(pace_line(15, 3).contains("3 entries at a time"));
    assert!(pace_line(15, 1).contains("1 entry at a time"));
}

struct Canned(u16);

impl Sender for Canned {
    fn send(&self, _call: &Call) -> Result<Reply, String> {
        Ok(Reply { status: self.0, retry_after: None, headers: Vec::new(), body: b"[]".to_vec() })
    }
}

fn get_call(url: &str) -> Call<'_> {
    Call { method: "GET", url, headers: &[], body: None, seconds: 1, most: 1 << 20, redirects: 0 }
}

#[test]
fn the_sender_of_a_pull_counts_its_requests_and_notes_a_429() {
    let (limited, requests) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
    let ok = Paced::new(Box::new(Canned(200)), Arc::new(Pace::new(1000)), Instant::now(), limited.clone(), requests.clone());
    assert_eq!(ok.send(&get_call("https://cache.test/a")).unwrap().status, 200);
    assert_eq!((requests.load(Ordering::SeqCst), limited.load(Ordering::SeqCst)), (1, false));
    let busy = Paced::new(Box::new(Canned(429)), Arc::new(Pace::new(1000)), Instant::now(), limited.clone(), requests.clone());
    assert_eq!(busy.send(&get_call("https://cache.test/b")).unwrap().status, 429);
    assert_eq!((requests.load(Ordering::SeqCst), limited.load(Ordering::SeqCst)), (2, true));
}

/// A sender that gives no answer to the first requests, as many as `silent` says, and 200 to the next ones.
struct Late {
    silent: AtomicUsize,
}

impl Sender for Late {
    fn send(&self, _call: &Call) -> Result<Reply, String> {
        match self.silent.load(Ordering::SeqCst) {
            0 => Ok(Reply { status: 200, retry_after: None, headers: Vec::new(), body: b"[]".to_vec() }),
            left => {
                self.silent.store(left - 1, Ordering::SeqCst);
                Err("timeout: global".to_string())
            }
        }
    }
}

#[test]
fn a_pull_that_copies_nothing_of_what_it_was_asked_for_does_not_end_well() {
    let stopped = Some("the disk is full".to_string());
    for report in [Report { refused: 593, ..Report::default() }, Report { failed: 3, ..Report::default() }, Report { stopped: stopped.clone(), ..Report::default() }] {
        assert_eq!((report.end(), report.end().code()), (End::CameEmpty, 1), "{report:?}");
    }
    for report in [Report::default(), Report { other_host: 7, ..Report::default() }, Report { fetched: 1, refused: 592, ..Report::default() }, Report { here: 4, stopped, ..Report::default() }] {
        assert_eq!((report.end(), report.end().code()), (End::Done, 0), "{report:?}");
    }
    let lines = summary_lines(&Report { refused: 593, ..Report::default() }, &settings(), 0, None);
    assert!(lines.last().is_some_and(|line| line.contains("nothing was copied: 593 entries were refused")), "{lines:?}");
}

#[test]
fn one_late_answer_does_not_end_a_pull() {
    let asked = |silent: usize| {
        let requests = Arc::new(AtomicU64::new(0));
        let late = Box::new(Late { silent: AtomicUsize::new(silent) });
        let mut sender = Paced::new(late, Arc::new(Pace::new(1000)), Instant::now(), Arc::new(AtomicBool::new(false)), requests.clone());
        sender.pause = Duration::ZERO;
        let answered = sender.send(&get_call("https://cache.test/v2/index")).is_ok();
        (answered, requests.load(Ordering::SeqCst))
    };
    assert_eq!(asked(0), (true, 1));
    assert_eq!(asked(TRIES - 1), (true, TRIES as u64));
    assert_eq!(asked(TRIES), (false, TRIES as u64), "a host that is down is not asked for ever");
}

#[test]
fn a_store_of_a_pull_asks_again_after_a_failure() {
    let (held, key) = (folder("again"), key_of("k"));
    let remote = Remote { url: "https://cache.test".to_string(), seconds: 4 };
    let store = |pull: bool| {
        let store = HttpStore::new(remote.clone(), &held, true, None, false).with_sender(Box::new(Late { silent: AtomicUsize::new(1) }));
        if pull { store.for_pull() } else { store }
    };
    let (pulling, compiling) = (store(true), store(false));
    assert!(pulling.entries(&key).is_err() && compiling.entries(&key).is_err());
    assert!(pulling.entries(&key).unwrap().is_empty());
    assert!(compiling.entries(&key).is_err(), "a compile leaves the host alone");
}

#[test]
fn a_pull_waits_longer_than_a_lookup_of_a_compile() {
    let remote = |seconds| Remote { url: "https://cache.test".to_string(), seconds };
    assert_eq!(patient(remote(cache_http::DEFAULT_SECONDS), None), remote(cache_http::MOST_SECONDS));
    assert_eq!(patient(remote(cache_http::DEFAULT_SECONDS), Some(" ")), remote(cache_http::MOST_SECONDS));
    assert_eq!(patient(remote(2), Some("2")), remote(2), "the time that a person names counts");
}

/// A sender that records the addresses it was asked for and answers 200 with a fixed body.
struct Recorder {
    urls: Arc<Mutex<Vec<String>>>,
    body: Vec<u8>,
}

impl Sender for Recorder {
    fn send(&self, call: &Call) -> Result<Reply, String> {
        self.urls.lock().unwrap().push(call.url.to_string());
        Ok(Reply { status: 200, retry_after: None, headers: Vec::new(), body: self.body.clone() })
    }
}

#[test]
fn the_entry_requests_of_a_pull_carry_pull_1_and_the_list_is_asked_in_pages() {
    let urls = Arc::new(Mutex::new(Vec::new()));
    let remote = Remote { url: "https://cache.test".to_string(), seconds: 4 };
    let store = |held: &Scratch| HttpStore::new(remote.clone(), held, true, None, false).with_sender(Box::new(Recorder { urls: urls.clone(), body: b"[]".to_vec() }));
    let key = key_of("k");
    let plain_folder = folder("plain");
    assert!(store(&plain_folder).entries(&key).unwrap().is_empty());
    let pulling_folder = folder("pulling");
    let pulling = store(&pulling_folder).for_pull();
    assert!(pulling.entries(&key).unwrap().is_empty());
    assert!(pulling.index_text(None, 500).unwrap().is_some());
    assert!(pulling.index_text(Some("k:s"), 2).unwrap().is_some());
    assert_eq!(
        *urls.lock().unwrap(),
        [
            format!("https://cache.test/v2/entries/pool/{key}"),
            format!("https://cache.test/v2/entries/pool/{key}?pull=1"),
            "https://cache.test/v2/index?limit=500".to_string(),
            "https://cache.test/v2/index?limit=2&after=k:s".to_string(),
        ]
    );
}

#[test]
fn the_arguments_name_one_source_and_numbers_of_mebibytes() {
    let asked = parse_args(&args(&["--all"])).unwrap();
    assert_eq!(asked, Asked { all: true, locks: Vec::new(), graph: None, target: None, manifests: Vec::new(), max_mb: None, keep_free_mb: DEFAULT_KEEP_FREE_MB, dry: false, workers: WORKERS, all_hosts: false });
    let asked = parse_args(&args(&["--lock", "a.lock", "--lock", "b.lock", "--max-mb", "2048", "--keep-free-mb", "100", "--dry"])).unwrap();
    assert_eq!((asked.locks.len(), asked.max_mb, asked.keep_free_mb, asked.dry, asked.all), (2, Some(2048), 100, true, false));
    assert_eq!(parse_args(&args(&["--graph", "azlin-azci"])).unwrap().graph.as_deref(), Some("azlin-azci"));
    let asked = parse_args(&args(&["--all", "--workers", "2", "--all-hosts"])).unwrap();
    assert_eq!((asked.workers, asked.all_hosts), (2, true));
    for bad in ["0", "9", "many"] {
        assert!(parse_args(&args(&["--all", "--workers", bad])).unwrap_err().contains("a number from 1 to 8"), "{bad}");
    }
    assert!(parse_args(&args(&[])).unwrap_err().contains("one of --all"));
    assert!(parse_args(&args(&["--all", "--lock", "x"])).unwrap_err().contains("one of --all"));
    assert!(parse_args(&args(&["--all", "--max-mb", "many"])).unwrap_err().contains("no number"));
    assert!(parse_args(&args(&["--all", "--now"])).unwrap_err().contains("--now"));
    assert!(parse_args(&args(&["--graph", "a", "--graph", "b"])).unwrap_err().contains("one --graph"));
    // a target is the fourth way to say what to copy, and it takes the tool lists of --manifest
    let asked = parse_args(&args(&["ci:push", "--dry"])).unwrap();
    assert_eq!((asked.target.as_deref(), asked.dry, asked.all, asked.manifests.len()), (Some("ci:push"), true, false, 0));
    let asked = parse_args(&args(&["--max-mb", "5", "ci", "--manifest", "a.json", "--manifest", "b.json"])).unwrap();
    assert_eq!((asked.target.as_deref(), asked.manifests.as_slice(), asked.max_mb), (Some("ci"), ["a.json".to_string(), "b.json".to_string()].as_slice(), Some(5)));
    assert_eq!(parse_args(&args(&["ci.yml"])).unwrap().target.as_deref(), Some("ci.yml"));
    assert!(parse_args(&args(&["ci:push", "--all"])).unwrap_err().contains("one of --all"));
    assert!(parse_args(&args(&["ci:push", "--lock", "x"])).unwrap_err().contains("one of --all"));
    assert!(parse_args(&args(&["ci:push", "ci:pr"])).unwrap_err().contains("one target"));
    assert!(parse_args(&args(&["--all", "--manifest", "m.json"])).unwrap_err().contains("--manifest names the tool list"));
}

#[test]
fn the_help_row_of_pull_accepts_its_forms_and_refuses_other_flags() {
    use crate::cache_help::validate;
    assert!(validate("pull", &args(&["--all", "--dry"])).is_ok());
    assert!(validate("pull", &args(&["--lock", "Cargo.lock", "--max-mb", "10", "--dir", "D"])).is_ok());
    assert!(validate("pull", &args(&["ci:push", "--dry", "--manifest", "tools.json"])).is_ok());
    assert!(validate("pull", &args(&["ci:push", "ci:pr"])).is_err());
    assert!(validate("pull", &args(&["--url", "U"])).is_err());
}

#[test]
fn the_lines_that_end_a_pull_give_the_counts_and_the_reason_it_stopped() {
    let report = Report { fetched: 5, here: 2, left_out: 1, refused: 1, missing: 1, failed: 0, stored_bytes: 5 << 29, removed: 3, seconds: 14, refusals: vec!["forged 1.2.3: entry refused".to_string()], stopped: Some("--max-mb: 2048 MiB of stored bytes were fetched".to_string()), ..Report::default() };
    let lines = summary_lines(&report, &settings(), 300 << 20, Some(20 << 30));
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0], "pull: refused: forged 1.2.3: entry refused");
    assert!(lines[1].starts_with("pull: 7 entries in 14 s: 5 new, 2 here already, 1 left out"), "{}", lines[1]);
    assert!(lines[1].contains("1 refused, 1 gone from the host, 0 failed; 2.50 GiB downloaded; removed 3 entries of signers that left the pool"), "{}", lines[1]);
    assert!(lines[1].ends_with("20.0 GiB free"), "{}", lines[1]);
    assert_eq!(lines[2], "pull: stopped after 5 new entries: --max-mb: 2048 MiB of stored bytes were fetched");
    assert!(lines[1].contains("folder 300 MiB of "), "{}", lines[1]);
}
