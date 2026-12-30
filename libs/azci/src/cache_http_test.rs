//! The shared cache as a store, against a server on this machine that answers like the Worker: normal, slow, and closed.

use std::{
    collections::HashMap,
    io::{Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use super::*;
use crate::scratch::{Held, Scratch};
use crate::{
    cache::{blob_id, id_of, ChainStore, LocalStore, Meta, Output, Producer, POOL_SCOPE},
    cache_trust::{make_pool_list, sign_entry, Pool, Signing, Trust},
};
use azul_crypto::hash::HashRole;

const PART: usize = 1 << 20;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-http-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

/// One part of a file as the Worker serves it: the bytes as stored, the encoding and the plain size it names.
#[derive(Clone)]
struct Served {
    encoding: String,
    plain: usize,
    bytes: Vec<u8>,
}

/// What the server holds and how it behaves.
#[derive(Default)]
struct Content {
    entries: HashMap<String, Vec<String>>,
    /// Files served in parts of 1 MiB as they are, with no encoding header (a Worker of before the encodings).
    blobs: HashMap<String, Vec<u8>>,
    /// Files served in the parts given, with the headers of the Worker (`x-azci-encoding`, `x-azci-plain-size`).
    parts: HashMap<String, Vec<Served>>,
    pool_list: Option<(String, Vec<u8>)>,
    fill: Option<u64>,
    delay: Duration,
    /// Added to the answer of the first request only (a host that was idle).
    first_delay: Duration,
    /// The first this many requests are answered with status 503, the others as usual.
    failing_first: usize,
    /// Added to every answer for a part of a file.
    part_delay: Duration,
    /// The answers for the parts 1 to this number wait until all of those requests have arrived: the test counts the overlap and
    /// reads a count where it read a clock. A client that asks for fewer at a time ends the wait after a minute and the count shows it.
    part_gate: usize,
    gated: AtomicUsize,
    /// The answers for entries wait until this many requests for entries have arrived (at most `entry_gate_wait`): the same count instead of a clock
    /// for the lookup of the keys of one crate.
    entry_gate: usize,
    entry_gate_wait: Duration,
    entry_gated: AtomicUsize,
    status: Option<u16>,
    /// The page of the list of entries that every request for `/v2/index` gets (404 when there is none).
    index: Option<String>,
    /// The Worker's `x-azci-stored` header on the entries: the bytes stored for each entry.
    send_stored: bool,
    /// After this many answers for parts the server answers 429 for every part.
    limit_parts_after: Option<usize>,
    parts_answered: AtomicUsize,
    in_flight: AtomicUsize,
    most_in_flight: AtomicUsize,
}

struct Server {
    url: String,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    paths: Arc<Mutex<Vec<String>>>,
    content: Arc<Content>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn answer(stream: &mut std::net::TcpStream, status: u16, headers: &[(&str, String)], body: &[u8]) {
    let mut head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
}

fn serve(content: Content) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (requests, stop, paths) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::new())));
    let content = Arc::new(content);
    let seen = content.clone();
    let (r, s, p) = (requests.clone(), stop.clone(), paths.clone());
    thread::spawn(move || {
        while !s.load(Ordering::SeqCst) {
            let Ok((mut stream, _)) = listener.accept() else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            let (content, r, p) = (content.clone(), r.clone(), p.clone());
            thread::spawn(move || {
                stream.set_nonblocking(false).unwrap();
                let mut text = String::new();
                while !text.contains("\r\n\r\n") {
                    let mut buffer = [0u8; 4096];
                    let n = stream.read(&mut buffer).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    text.push_str(&String::from_utf8_lossy(&buffer[..n]));
                }
                let nth = r.fetch_add(1, Ordering::SeqCst);
                let path = text.split_whitespace().nth(1).unwrap_or("").to_string();
                p.lock().unwrap().push(path.clone());
                thread::sleep(content.delay);
                if nth == 0 {
                    thread::sleep(content.first_delay);
                }
                let mut headers: Vec<(&str, String)> = Vec::new();
                if let Some(fill) = content.fill {
                    headers.push(("x-azci-cache-fill", fill.to_string()));
                }
                if let Some(status) = content.status {
                    return answer(&mut stream, status, &headers, b"no\n");
                }
                if nth < content.failing_first {
                    return answer(&mut stream, 503, &headers, b"no\n");
                }
                if let Some(key) = path.strip_prefix("/v2/entries/pool/") {
                    let now = content.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    content.most_in_flight.fetch_max(now, Ordering::SeqCst);
                    if content.entry_gate > 0 {
                        content.entry_gated.fetch_add(1, Ordering::SeqCst);
                        let give_up = Instant::now() + content.entry_gate_wait;
                        while content.entry_gated.load(Ordering::SeqCst) < content.entry_gate && Instant::now() < give_up {
                            thread::sleep(Duration::from_millis(1));
                        }
                    }
                    content.in_flight.fetch_sub(1, Ordering::SeqCst);
                    match content.entries.get(key) {
                        Some(docs) => {
                            if content.send_stored {
                                let stored: Vec<String> = docs.iter().map(|doc| content.stored_of(doc).to_string()).collect();
                                headers.push(("x-azci-stored", stored.join(",")));
                            }
                            answer(&mut stream, 200, &headers, format!("[{}]", docs.join(",")).as_bytes())
                        }
                        None => answer(&mut stream, 404, &headers, b"no\n"),
                    }
                } else if let Some(rest) = path.strip_prefix("/v2/blobs/") {
                    let (id, seq) = rest.split_once('/').unwrap_or((rest, "0"));
                    let seq: usize = seq.parse().unwrap_or(0);
                    let now = content.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    content.most_in_flight.fetch_max(now, Ordering::SeqCst);
                    if (1..=content.part_gate).contains(&seq) {
                        content.gated.fetch_add(1, Ordering::SeqCst);
                        let give_up = Instant::now() + Duration::from_secs(60);
                        while content.gated.load(Ordering::SeqCst) < content.part_gate && Instant::now() < give_up {
                            thread::sleep(Duration::from_millis(1));
                        }
                    }
                    thread::sleep(content.part_delay);
                    let answered = content.parts_answered.fetch_add(1, Ordering::SeqCst);
                    let (status, body): (u16, Vec<u8>) = if content.limit_parts_after.is_some_and(|after| answered >= after) {
                        (429, b"too many requests\n".to_vec())
                    } else if let Some(parts) = content.parts.get(id) {
                        headers.push(("x-azci-parts", parts.len().to_string()));
                        match parts.get(seq) {
                            Some(part) => {
                                headers.push(("x-azci-encoding", part.encoding.clone()));
                                headers.push(("x-azci-plain-size", part.plain.to_string()));
                                (200, part.bytes.clone())
                            }
                            None => (404, b"no\n".to_vec()),
                        }
                    } else {
                        match content.blobs.get(id) {
                            Some(data) => {
                                let parts = data.chunks(PART).count().max(1);
                                headers.push(("x-azci-parts", parts.to_string()));
                                match data.chunks(PART).nth(seq) {
                                    Some(part) => (200, part.to_vec()),
                                    None => (404, b"no\n".to_vec()),
                                }
                            }
                            None => (404, b"no\n".to_vec()),
                        }
                    };
                    // the request has left the count when the client reads the answer, so a client that keeps to its limit is counted at that limit
                    content.in_flight.fetch_sub(1, Ordering::SeqCst);
                    answer(&mut stream, status, &headers, &body)
                } else if path.starts_with("/v2/index") {
                    match &content.index {
                        Some(body) => answer(&mut stream, 200, &headers, body.as_bytes()),
                        None => answer(&mut stream, 404, &headers, b"no\n"),
                    }
                } else if path == "/v2/pool-list" || path == "/v2/pool-list.sig" {
                    match &content.pool_list {
                        Some((text, sig)) => answer(&mut stream, 200, &headers, if path.ends_with(".sig") { sig } else { text.as_bytes() }),
                        None => answer(&mut stream, 404, &headers, b"no\n"),
                    }
                } else {
                    answer(&mut stream, 404, &headers, b"no\n");
                }
            });
        }
    });
    Server { url, requests, stop, paths, content: seen }
}

impl Content {
    /// The bytes the Worker would say it stores for an entry: its files as served, and the document.
    fn stored_of(&self, doc: &str) -> u64 {
        let files: u64 = Entry::parse(doc)
            .map(|e| {
                e.outputs
                    .iter()
                    .map(|o| match self.parts.get(&o.blob) {
                        Some(parts) => parts.iter().map(|p| p.bytes.len() as u64).sum(),
                        None => self.blobs.get(&o.blob).map_or(0, |b| b.len() as u64),
                    })
                    .sum()
            })
            .unwrap_or(0);
        files + doc.len() as u64
    }
}

/// An address that nothing listens on.
fn closed_address() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

struct World {
    key: String,
    compile_ms: u64,
    data: Vec<u8>,
    release: Signing,
    writer: Signing,
}

fn world(name: &str, size: usize) -> World {
    World {
        key: id_of(HashRole::Id, &[name.as_bytes()]),
        compile_ms: 1500,
        data: (0..size).map(|i| (i * 31 % 251) as u8).collect(),
        release: Signing::generate().unwrap(),
        writer: Signing::generate().unwrap(),
    }
}

impl World {
    fn entry(&self) -> Entry {
        let unsigned = Entry {
            key: self.key.clone(),
            crate_name: "dep".to_string(),
            version: "1.2.3".to_string(),
            target: "x86_64-unknown-linux-gnu".to_string(),
            toolchain: String::new(),
            meta: Meta::default(),
            signer: None,
            scope: POOL_SCOPE.to_string(),
            producer: Producer { azci: "test".to_string(), rustc: "rustc 1.100.1".to_string(), os: "linux".to_string(), arch: "x86_64".to_string(), node: String::new(), at_s: 7 },
            outputs: vec![Output { name: "libdep.rlib".to_string(), blob: blob_id(&self.data), size: self.data.len() as u64 }],
            stderr: String::new(),
            compile_ms: self.compile_ms,
            verified: 1,
            bad: false,
            ecosystem: crate::cache::RUST.to_string(),
            action: String::new(),
            lane: String::new(),
        };
        sign_entry(&self.writer, &self.key, &unsigned).unwrap()
    }

    fn content(&self) -> Content {
        let mut content = Content::default();
        content.entries.insert(self.key.clone(), vec![self.entry().to_json()]);
        content.blobs.insert(blob_id(&self.data), self.data.clone());
        content
    }

    fn pool(&self) -> Pool {
        Pool::new(1, 100, &[self.writer.verify_keys()])
    }

    fn chain(&self, name: &str, store: HttpStore) -> Held<ChainStore> {
        let keep1 = folder(&format!("{name}-here"));
        let local = LocalStore::open(&keep1, 1 << 30).unwrap();
        Held::new(ChainStore::new(local, vec![Box::new(store)], false).with_trust(Trust::new(1, None, Ok(self.pool()))), keep1)
    }
}

fn store(url: &str, dir: &Path, seconds: u64) -> HttpStore {
    HttpStore::new(Remote { url: url.to_string(), seconds }, dir, false, None, false)
}

#[test]
fn a_file_of_three_parts_is_read_part_by_part_judged_and_kept() {
    let w = world("three-parts", 2 * PART + PART / 2);
    let server = serve(w.content());
    let dir = folder("three-parts");
    let chain = w.chain("three-parts", store(&server.url, &dir, 4));
    let found = chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!((found.class, found.blobs[0].len()), ("pool", w.data.len()));
    assert_eq!(found.blobs[0], w.data);
    let paths = server.paths.lock().unwrap().clone();
    // the entries, then the first part (it says how many there are), then the others side by side in no fixed order
    assert_eq!(paths[..2], [format!("/v2/entries/pool/{}", w.key), format!("/v2/blobs/{}/0", blob_id(&w.data))]);
    let mut rest = paths[2..].to_vec();
    rest.sort();
    assert_eq!(rest, [format!("/v2/blobs/{}/1", blob_id(&w.data)), format!("/v2/blobs/{}/2", blob_id(&w.data))]);
    // the second lookup is a hit on this machine: no request goes out
    chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!(server.requests.load(Ordering::SeqCst), 4);
    // a key the host does not know is a miss, and no marker is written for it
    assert!(chain.find(&id_of(HashRole::Id, &[b"other"]), POOL_SCOPE).unwrap().is_none());
    assert!(!dir.join("remote-down").exists());
}

#[test]
fn a_closed_host_costs_one_line_and_no_wait_for_the_crates_after() {
    let w = world("closed", 1000);
    let url = closed_address();
    let dir = folder("closed");
    let started = Instant::now();
    let first = store(&url, &dir, 4);
    let chain = w.chain("closed", first);
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_none(), "the crate is compiled: a miss, not an error");
    let first_ms = started.elapsed().as_millis();
    // the next crates, each in a process of its own (a store of its own): they never ask
    let started = Instant::now();
    for n in 0..20 {
        let next = store(&url, &dir, 4);
        let chain = w.chain(&format!("closed-{n}"), next);
        assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_none());
    }
    let rest_ms = started.elapsed().as_millis();
    eprintln!("closed: the first lookup took {first_ms} ms and said one line; 20 more lookups took {rest_ms} ms and said none");
    assert!(first_ms < 3000 && rest_ms < 1000, "{first_ms} ms and {rest_ms} ms");
    let marker: u64 = fs::read_to_string(dir.join("remote-down")).unwrap().trim().parse().unwrap();
    assert!(marker > crate::clock::now_s() && marker <= crate::clock::now_s() + BACK_OFF_S);
    // one line only: the store that found the failure said it, the others did not
    let a = store(&url, &dir, 4);
    let _ = a.entries("0-abcdef12");
    assert_eq!(a.lines_said(), 0);
}

#[test]
fn a_slow_host_is_given_up_at_the_timeout_and_the_next_crates_do_not_wait() {
    let w = world("slow", 1000);
    let mut content = w.content();
    content.delay = Duration::from_secs(6);
    let server = serve(content);
    let dir = folder("slow");
    let first = store(&server.url, &dir, 1);
    let started = Instant::now();
    let chain = w.chain("slow", first);
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_none());
    let first_ms = started.elapsed().as_millis();
    assert!((2900..5000).contains(&first_ms), "the wait is 1 s, the first request of a process waits three times that: {first_ms} ms");
    let started = Instant::now();
    for n in 0..10 {
        let chain = w.chain(&format!("slow-{n}"), store(&server.url, &dir, 1));
        assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_none());
    }
    let rest_ms = started.elapsed().as_millis();
    eprintln!("slow (server answers after 6 s, timeout 1 s, first request 3 s): the first lookup took {first_ms} ms; 10 more lookups took {rest_ms} ms; the server saw {} request", server.requests.load(Ordering::SeqCst));
    assert!(rest_ms < 500, "{rest_ms} ms");
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);
    // a minute later the host is asked again
    let later = store(&server.url, &dir, 1).with_clock(Box::new(|| crate::clock::now_s() + BACK_OFF_S + 1));
    assert!(!later.marked_down());
}

#[test]
fn the_first_request_of_a_process_waits_three_times_as_long_so_a_host_that_was_idle_gives_a_hit() {
    let w = world("late-first", 1000);
    let mut content = w.content();
    content.first_delay = Duration::from_secs(2);
    let server = serve(content);
    let dir = folder("late-first");
    // the wait is 1 s; the first answer comes after 2 s and is taken, the files come at once
    let chain = w.chain("late-first", store(&server.url, &dir, 1));
    let started = Instant::now();
    let found = chain.find(&w.key, POOL_SCOPE).unwrap().expect("the late answer is a hit");
    let took = started.elapsed().as_millis();
    assert_eq!(found.blobs[0], w.data);
    assert!((1900..3500).contains(&took), "{took} ms");
    assert_eq!(server.requests.load(Ordering::SeqCst), 2, "the entries once, the file once: no second try was needed");
    assert!(!dir.join("remote-down").exists());
}

#[test]
fn a_request_that_got_an_error_is_made_once_more_and_a_host_that_is_down_is_asked_twice_and_then_left_alone() {
    let w = world("once-more", 1000);
    // the first answer is an error, the second is the entry: a hit, no marker, no line
    let mut content = w.content();
    content.failing_first = 1;
    let server = serve(content);
    let dir = folder("once-more");
    let flaky = store(&server.url, &dir, 2);
    assert_eq!(flaky.entries(&w.key).unwrap().len(), 1);
    assert_eq!((server.requests.load(Ordering::SeqCst), flaky.lines_said()), (1 + 1, 0));
    assert!(!dir.join("remote-down").exists());
    // a host that answers errors every time: two requests, one line, the marker, and the next processes do not ask
    let mut down = w.content();
    down.failing_first = usize::MAX;
    let down = serve(down);
    let dir = folder("once-more-down");
    assert!(store(&down.url, &dir, 2).entries(&w.key).unwrap().is_empty());
    assert_eq!(down.requests.load(Ordering::SeqCst), 2);
    for _ in 0..5 {
        assert!(store(&down.url, &dir, 2).entries(&w.key).unwrap().is_empty());
    }
    assert_eq!(down.requests.load(Ordering::SeqCst), 2, "the marker of the minute keeps the other processes from asking");
    // a minute later it is asked again
    let later = store(&down.url, &dir, 2).with_clock(Box::new(|| crate::clock::now_s() + BACK_OFF_S + 1));
    assert!(!later.marked_down());
}

#[test]
fn a_host_that_answers_with_an_error_is_marked_down_and_a_strict_build_gets_the_error() {
    let w = world("status", 1000);
    let mut content = w.content();
    content.status = Some(503);
    let server = serve(content);
    let dir = folder("status");
    let soft = store(&server.url, &dir, 2);
    assert!(soft.entries(&w.key).unwrap().is_empty());
    assert_eq!(soft.lines_said(), 1);
    assert_eq!(server.requests.load(Ordering::SeqCst), 2, "the request is made once more before the host is marked down");
    assert!(dir.join("remote-down").exists());
    // strict: an error of the lookup, and no marker
    let strict_dir = folder("status-strict");
    let strict = HttpStore::new(Remote { url: server.url.clone(), seconds: 2 }, &strict_dir, true, None, false);
    assert!(strict.entries(&w.key).unwrap_err().contains("503"));
    assert!(!strict_dir.join("remote-down").exists());
    let closed = HttpStore::new(Remote { url: closed_address(), seconds: 2 }, &strict_dir, true, None, false);
    assert!(closed.blob("0-abcdef12").is_err());
}

#[test]
fn a_file_with_a_wrong_digest_from_the_host_is_refused_before_it_is_kept() {
    let w = world("flipped", 500);
    let mut content = w.content();
    let id = blob_id(&w.data);
    content.blobs.get_mut(&id).unwrap()[0] ^= 1;
    let server = serve(content);
    let dir = folder("flipped");
    let keep2 = folder("flipped-here");
    let local = LocalStore::open(&keep2, 1 << 30).unwrap();
    let chain = ChainStore::new(local, vec![Box::new(store(&server.url, &dir, 4))], true).with_trust(Trust::new(1, None, Ok(w.pool())));
    let why = chain.find(&w.key, POOL_SCOPE).unwrap_err();
    assert!(why.contains("check blob digest"), "{why}");
    assert_eq!(chain.local.keys(), Vec::<String>::new());
}

#[test]
fn the_pool_list_of_the_host_is_kept_when_the_release_key_signed_it_and_not_when_another_did() {
    let w = world("pool-list", 100);
    let keys = vec![w.writer.verify_keys()];
    let (text, sig) = make_pool_list(&w.release.signing_keys(), 2, 50, &keys).unwrap();
    let mut content = w.content();
    content.pool_list = Some((text.clone(), sig.clone()));
    let server = serve(content);
    // signed by the release key of the build: kept, as two files that `pool_from_files` reads
    let dir = folder("pool-list-good");
    let good = HttpStore::new(Remote { url: server.url.clone(), seconds: 4 }, &dir, false, Some(w.release.verify_keys()), true);
    let _ = good.entries(&w.key).unwrap();
    let pool = cache_trust::pool_from_files(&cache_trust::default_pool_path(&dir), &dir.join("pool-epoch"), &w.release.verify_keys()).unwrap();
    assert_eq!((pool.epoch, pool.ids().len()), (2, 1));
    // asked again in the same hour, it does not fetch the list again
    let before = server.requests.load(Ordering::SeqCst);
    let again = HttpStore::new(Remote { url: server.url.clone(), seconds: 4 }, &dir, false, Some(w.release.verify_keys()), true);
    let _ = again.entries(&w.key).unwrap();
    assert_eq!(server.requests.load(Ordering::SeqCst), before + 1, "one request for the entries, none for the list");
    // another key made the signature: refused, said once, no file kept
    let other = Signing::generate().unwrap();
    let dir = folder("pool-list-bad");
    let bad = HttpStore::new(Remote { url: server.url.clone(), seconds: 4 }, &dir, false, Some(other.verify_keys()), true);
    let _ = bad.entries(&w.key).unwrap();
    assert_eq!(bad.lines_said(), 1);
    assert!(!cache_trust::default_pool_path(&dir).exists());
    // a file of the owner is never replaced
    let keep3 = folder("pool-list-own");
    let own = HttpStore::new(Remote { url: server.url.clone(), seconds: 4 }, &keep3, false, Some(w.release.verify_keys()), false);
    let before = server.requests.load(Ordering::SeqCst);
    let _ = own.entries(&w.key).unwrap();
    assert_eq!(server.requests.load(Ordering::SeqCst), before + 1);
}

#[test]
fn a_host_over_eighty_percent_full_is_said_once_for_ten_minutes() {
    let w = world("pressure", 100);
    let mut content = w.content();
    content.fill = Some(91);
    let server = serve(content);
    let dir = folder("pressure");
    let first = store(&server.url, &dir, 4);
    let _ = first.entries(&w.key).unwrap();
    let _ = first.entries(&w.key).unwrap();
    assert_eq!(first.lines_said(), 1);
    let second = store(&server.url, &dir, 4);
    let _ = second.entries(&w.key).unwrap();
    assert_eq!(second.lines_said(), 0);
    // the line names the percent and, when uploads were refused, how many
    let host = host_of(&server.url);
    assert_eq!(pressure_line("cache.azlin.io", 91, 0), "AzCI: cache.azlin.io is 91 percent full; entries that saved little time are evicted");
    assert_eq!(
        pressure_line(&host, 91, 3),
        format!("AzCI: {host} is 91 percent full; entries that saved little time are evicted, 3 of your uploads were refused (azci cache stats lists them)")
    );
    // under 80 percent: no line
    let mut quiet = w.content();
    quiet.fill = Some(79);
    let server = serve(quiet);
    let keep4 = folder("pressure-low");
    let third = store(&server.url, &keep4, 4);
    let _ = third.entries(&w.key).unwrap();
    assert_eq!(third.lines_said(), 0);
}

#[test]
fn the_remote_and_the_timeout_come_from_the_environment_inside_their_limits() {
    let none = |_: &str| None;
    assert_eq!(remote_from(&none, true).unwrap().url, DEFAULT_URL);
    assert!(remote_from(&none, false).is_none(), "a build without the release key does not ask on its own");
    let off = |name: &str| (name == "AZCI_CACHE_REMOTE").then(|| "off".to_string());
    assert!(remote_from(&off, true).is_none());
    let named = |name: &str| match name {
        "AZCI_CACHE_REMOTE" => Some("http://127.0.0.1:9/".to_string()),
        "AZCI_CACHE_TIMEOUT_S" => Some("2".to_string()),
        _ => None,
    };
    assert_eq!(remote_from(&named, false), Some(Remote { url: "http://127.0.0.1:9".to_string(), seconds: 2 }));
    let plain = |name: &str| (name == "AZCI_CACHE_REMOTE").then(|| "http://example.com".to_string());
    assert!(remote_from(&plain, true).is_none(), "a plain http address on the internet is refused");
    let waits = |asker| [None, Some(" "), Some("0"), Some("500"), Some("soon"), Some("9")].map(|named| seconds_from(named, asker));
    assert_eq!(waits(Asker::Compile), [4, 4, 1, 30, 4, 9]);
    assert_eq!(waits(Asker::Pull), [30, 30, 1, 30, 30, 9], "a pull waits longer, unless a person names the time");
    assert_eq!(remote_for(Asker::Pull, &none, true).unwrap().seconds, 30);
    assert_eq!(host_of("https://cache.azlin.io/x"), "cache.azlin.io");
}

/// The parts of a file as the Worker serves them: each part zstd when that is shorter, else as it is.
fn encoded(data: &[u8]) -> Vec<Served> {
    data.chunks(PART)
        .map(|chunk| {
            let part = cache_encoding::encode(chunk, cache_encoding::LEVEL).unwrap();
            Served { encoding: part.encoding.to_string(), plain: part.plain, bytes: part.bytes }
        })
        .collect()
}

/// A world whose file is served from `parts`.
fn served_content(w: &World, parts: Vec<Served>) -> Content {
    let mut content = w.content();
    content.blobs.clear();
    content.parts.insert(blob_id(&w.data), parts);
    content
}

#[test]
fn parts_stored_as_zstd_are_decoded_one_by_one_and_the_file_is_judged_on_its_plain_bytes() {
    let w = world("zstd-parts", 2 * PART + PART / 2);
    let parts = encoded(&w.data);
    let stored: usize = parts.iter().map(|p| p.bytes.len()).sum();
    assert!(parts.iter().all(|p| p.encoding == "zstd") && stored < w.data.len() / 50, "{stored} stored for {} plain", w.data.len());
    let server = serve(served_content(&w, parts));
    let keep5 = folder("zstd-parts");
    let chain = w.chain("zstd-parts", store(&server.url, &keep5, 4));
    let found = chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!(found.blobs[0], w.data);
    assert_eq!(server.requests.load(Ordering::SeqCst), 4);
    eprintln!("zstd parts: {} plain bytes arrived as {stored} stored bytes in 3 parts and were kept as the plain file", w.data.len());
}

#[test]
fn a_part_of_a_few_kilobytes_that_decodes_to_far_more_is_refused_with_one_line_and_no_file_is_kept() {
    let w = world("bomb", 5000);
    let bomb = zstd::bulk::compress(&vec![0u8; 64 << 20], 3).unwrap();
    eprintln!("the part on the wire: {} bytes; its frame decodes to {} bytes; the file is {} bytes", bomb.len(), 64 << 20, w.data.len());
    assert!(bomb.len() < 10_000);
    let server = serve(served_content(&w, vec![Served { encoding: "zstd".to_string(), plain: w.data.len(), bytes: bomb.clone() }]));
    let dir = folder("bomb");
    let soft = store(&server.url, &dir, 4);
    let _ = soft.entries(&w.key).unwrap();
    assert_eq!(soft.blob(&blob_id(&w.data)).unwrap(), None, "the crate is compiled");
    assert_eq!(soft.lines_said(), 1);
    let keep6 = folder("bomb-strict");
    let strict = HttpStore::new(Remote { url: server.url.clone(), seconds: 4 }, &keep6, true, None, false);
    let _ = strict.entries(&w.key).unwrap();
    let why = strict.blob(&blob_id(&w.data)).unwrap_err();
    eprintln!("{why}");
    assert!(why.contains("is refused") && why.contains("holds more"), "{why}");
    // the whole lookup: no file is kept
    let keep7 = folder("bomb-here");
    let local = LocalStore::open(&keep7, 1 << 30).unwrap();
    let keep8 = folder("bomb-chain");
    let chain = ChainStore::new(local, vec![Box::new(store(&server.url, &keep8, 4))], false).with_trust(Trust::new(1, None, Ok(w.pool())));
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_none());
    assert_eq!(chain.local.keys(), Vec::<String>::new());
    // a part that names a size over a part is refused before it is decoded
    let lying = serve(served_content(&w, vec![Served { encoding: "zstd".to_string(), plain: 2 << 30, bytes: bomb }]));
    let keep9 = folder("bomb-lie");
    let strict = HttpStore::new(Remote { url: lying.url.clone(), seconds: 4 }, &keep9, true, None, false);
    let _ = strict.entries(&w.key).unwrap();
    let why = strict.blob(&blob_id(&w.data)).unwrap_err();
    assert!(why.contains("is refused") && why.contains("needs 5000"), "{why}");
}

#[test]
fn a_part_with_a_size_the_file_does_not_have_or_an_encoding_nobody_knows_is_refused() {
    let w = world("sizes", 5000);
    let strict = |server: &Server, name: &str| {
        let keep10 = folder(name);
        let store = HttpStore::new(Remote { url: server.url.clone(), seconds: 4 }, &keep10, true, None, false);
        let _ = store.entries(&w.key).unwrap();
        store.blob(&blob_id(&w.data)).unwrap_err()
    };
    let short = serve(served_content(&w, vec![Served { encoding: "identity".to_string(), plain: 4000, bytes: w.data[..4000].to_vec() }]));
    let why = strict(&short, "sizes-short");
    assert!(why.contains("the part says it holds 4000 bytes, the file needs 5000 here"), "{why}");
    let unknown = serve(served_content(&w, vec![Served { encoding: "brotli".to_string(), plain: 5000, bytes: w.data.clone() }]));
    let why = strict(&unknown, "sizes-unknown");
    assert!(why.contains("identity, zstd"), "{why}");
}

#[test]
fn parts_are_fetched_side_by_side_but_never_more_than_eight_at_a_time() {
    let w = world("parallel", 20 * PART);
    let mut content = served_content(&w, encoded(&w.data));
    content.part_gate = 8;
    let server = serve(content);
    let keep11 = folder("parallel");
    let chain = w.chain("parallel", store(&server.url, &keep11, 10));
    let found = chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!(found.blobs[0], w.data);
    // the server holds the parts 1 to 8 until all eight have arrived, so the count reaches eight; a ninth at a time would show too
    assert_eq!(server.content.most_in_flight.load(Ordering::SeqCst), 8);
    assert_eq!(server.requests.load(Ordering::SeqCst), 21);
}

#[test]
fn the_three_keys_of_a_crate_are_asked_for_at_the_same_time_and_not_one_after_the_other() {
    let w = world("look-ahead", 1000);
    // three keys the host lacks: the lookup of a crate that a miss ends
    let keys: Vec<String> = (0..3).map(|n| id_of(HashRole::Id, &[format!("a key of a miss {n}").as_bytes()])).collect();
    let names: Vec<&str> = keys.iter().map(String::as_str).collect();
    // the host holds each answer for the entries until all three requests have arrived, so the count of requests in flight reads the overlap
    let mut content = w.content();
    content.entry_gate = 3;
    content.entry_gate_wait = Duration::from_secs(60);
    let server = serve(content);
    let together = w.chain("look-ahead-b", store(&server.url, &folder("look-ahead-b"), 4));
    together.look_ahead(&names);
    for key in &names {
        assert!(together.find(key, POOL_SCOPE).unwrap().is_none());
    }
    assert_eq!(server.content.most_in_flight.load(Ordering::SeqCst), 3);
    assert_eq!(server.requests.load(Ordering::SeqCst), 3, "one request for each key, the lookups took their answers from the look-ahead");
    // the same lookups with the look-ahead left out come one at a time: the host ends its hold after a moment and the count shows one
    let mut content = w.content();
    content.entry_gate = 3;
    content.entry_gate_wait = Duration::from_millis(200);
    let in_a_row_server = serve(content);
    let in_a_row = w.chain("look-ahead-a", store(&in_a_row_server.url, &folder("look-ahead-a"), 4));
    for key in &names {
        assert!(in_a_row.find(key, POOL_SCOPE).unwrap().is_none());
    }
    assert_eq!(in_a_row_server.content.most_in_flight.load(Ordering::SeqCst), 1);
    assert_eq!(in_a_row_server.requests.load(Ordering::SeqCst), 3);
}

#[test]
fn an_entry_that_one_of_the_keys_names_is_found_after_the_look_ahead_with_the_answers_of_the_others_dropped() {
    let w = world("look-ahead-hit", 1000);
    let server = serve(w.content());
    let other: Vec<String> = (0..2).map(|n| id_of(HashRole::Id, &[format!("a key of a miss {n}").as_bytes()])).collect();
    let names = [other[0].as_str(), w.key.as_str(), other[1].as_str()];
    let chain = w.chain("look-ahead-hit", store(&server.url, &folder("look-ahead-hit"), 4));
    chain.look_ahead(&names);
    assert!(chain.find(names[0], POOL_SCOPE).unwrap().is_none());
    let found = chain.find(names[1], POOL_SCOPE).unwrap().unwrap();
    assert_eq!((found.class, found.blobs[0].clone()), ("pool", w.data.clone()));
    // the key that this machine holds now ends the lookup: zero requests go out, for the look-ahead and for the lookup
    let before = server.requests.load(Ordering::SeqCst);
    chain.look_ahead(&names);
    chain.find(names[1], POOL_SCOPE).unwrap().unwrap();
    assert_eq!(server.requests.load(Ordering::SeqCst), before, "a key held here makes zero requests");
}

#[test]
fn an_entry_that_takes_longer_to_fetch_than_it_took_to_compile_is_skipped_with_a_note_and_no_file_is_asked_for() {
    // 3 MiB stored at the default speed (8 MB a second) is about 0.4 s on a quick line; the compile took 0.1 s
    let mut w = world("slow-entry", 3 * PART);
    w.compile_ms = 100;
    let mut content = w.content();
    content.send_stored = true;
    let server = serve(content);
    let keep12 = folder("slow-entry");
    let chain = w.chain("slow-entry", store(&server.url, &keep12, 4));
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_none(), "the crate is compiled");
    let notes = chain.take_notes();
    eprintln!("{}", notes.join("\n"));
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with("dep 1.2.3: 3.") && notes[0].contains(" MiB stored, about 0.4 s to fetch at 7.6 MiB/s, the compile took 0.1 s"), "{notes:?}");
    assert_eq!(server.paths.lock().unwrap().clone(), [format!("/v2/entries/pool/{}", w.key)], "no part was asked for");
    // the same file for a compile that took 10 s is fetched
    let mut long = world("slow-entry", 3 * PART);
    long.compile_ms = 10_000;
    let mut content = long.content();
    content.send_stored = true;
    let server = serve(content);
    let keep13 = folder("slow-entry-long");
    let chain = long.chain("slow-entry-long", store(&server.url, &keep13, 4));
    assert!(chain.find(&long.key, POOL_SCOPE).unwrap().is_some());
    assert!(chain.take_notes().is_empty());
}

#[test]
fn a_small_entry_is_left_out_when_the_measured_round_time_makes_its_fetch_dearer_than_its_compile() {
    // 20 kB stored, the compile took 233 ms. On a quick line (a round of a few milliseconds) the files cost about 2 + 3 + 10 ms and the entry
    // is fetched; at a round time of 400 ms in the marker (the answer of this lookup moves it to about 300 ms) they cost about 315 ms and
    // the crate is compiled.
    let mut w = world("round-small", 20_000);
    w.compile_ms = 233;
    let mut content = w.content();
    content.send_stored = true;
    let server = serve(content);
    let first = folder("round-first");
    let chain = w.chain("round-first", store(&server.url, &first, 4));
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_some(), "a quick line (a measured round of a few milliseconds) fetches the entry");
    assert!(chain.take_notes().is_empty());
    let measured = folder("round-measured");
    fs::write(measured.join("remote-round-ms"), "400").unwrap();
    let before = server.paths.lock().unwrap().len();
    let chain = w.chain("round-measured", store(&server.url, &measured, 4));
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_none(), "the crate is compiled");
    let notes = chain.take_notes();
    eprintln!("{}", notes.join("\n"));
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with("dep 1.2.3: 0.0 MiB stored, about 0.3 s to fetch at 7.6 MiB/s") && notes[0].ends_with("the compile took 0.2 s"), "{notes:?}");
    assert_eq!(server.paths.lock().unwrap()[before..], [format!("/v2/entries/pool/{}", w.key)], "no file was asked for");
}

#[test]
fn an_entry_that_saved_more_than_the_measured_fetch_costs_is_fetched() {
    let mut w = world("round-large", 20_000);
    w.compile_ms = 2439;
    let mut content = w.content();
    content.send_stored = true;
    let server = serve(content);
    let measured = folder("round-large");
    fs::write(measured.join("remote-round-ms"), "250").unwrap();
    let chain = w.chain("round-large", store(&server.url, &measured, 4));
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_some());
    assert!(chain.take_notes().is_empty());
}

#[test]
fn the_round_time_starts_at_the_value_of_the_first_run_and_each_measure_moves_it_a_quarter_of_the_way() {
    let dir = folder("round-marker");
    let s = store("http://127.0.0.1:1", &dir, 1);
    assert_eq!(s.round_ms(), ROUND_MS);
    s.note_round(120);
    assert_eq!(s.round_ms(), 120, "the first measure is the value");
    fs::write(dir.join("remote-round-ms"), "400").unwrap();
    s.note_round(100);
    assert_eq!(s.round_ms(), 325, "(3 * 400 + 100) / 4, rounded up");
    s.note_round(0);
    assert_eq!(s.round_ms(), 244, "a measure of 0 ms counts as 1 ms: (3 * 325 + 1) / 4, rounded up");
    fs::write(dir.join("remote-round-ms"), "999999").unwrap();
    assert_eq!(s.round_ms(), MOST_ROUND_MS, "a marker that was written by hand stays inside the limit");
    assert_eq!(fetch_estimate_ms(2_000_000, 9, 8_000_000, 100), 250 + 200 + CHECKS_MS, "bytes at the speed of the line, two rounds for nine parts, the checks");
}

#[test]
fn the_wait_for_an_answer_of_entries_is_kept_as_the_round_time_of_this_machine() {
    let w = world("round-measure", 1000);
    let mut content = w.content();
    content.delay = Duration::from_millis(120);
    let server = serve(content);
    let dir = folder("round-measure");
    let chain = w.chain("round-measure", store(&server.url, &dir, 4));
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_some());
    let kept = store(&server.url, &dir, 4).round_ms();
    eprintln!("round time kept after one lookup against a server that waits 120 ms before each answer: {kept} ms");
    assert!(kept >= 120, "{kept}");
}

#[test]
fn a_slow_server_is_measured_on_the_first_file_and_the_next_big_entry_is_skipped_by_that_speed() {
    let mut first = world("measured-a", 3 * PART);
    first.compile_ms = 5000;
    let mut second = world("measured-b", 3 * PART + 1000);
    second.compile_ms = 700;
    let mut content = first.content();
    content.entries.insert(second.key.clone(), vec![second.entry().to_json()]);
    content.blobs.insert(blob_id(&second.data), second.data.clone());
    content.send_stored = true;
    content.part_delay = Duration::from_millis(700);
    let server = serve(content);
    let dir = folder("measured");
    // at the default speed the second entry (about 0.5 s to fetch, compile 0.7 s) would be fetched
    let found = first.chain("measured-1", store(&server.url, &dir, 10)).find(&first.key, POOL_SCOPE).unwrap();
    assert!(found.is_some());
    let rate: u64 = fs::read_to_string(dir.join("remote-throughput")).unwrap().trim().parse().unwrap();
    eprintln!("measured on the first file: {:.1} MiB/s (3 parts of 1 MiB, the server takes 700 ms for each request)", rate as f64 / 1_048_576.0);
    assert!(rate < 6_000_000, "{rate}");
    let chain = first.chain("measured-2", store(&server.url, &dir, 10));
    assert!(chain.find(&second.key, POOL_SCOPE).unwrap().is_none());
    let notes = chain.take_notes();
    eprintln!("{}", notes.join("\n"));
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with("dep 1.2.3: 3.") && notes[0].contains(" MiB stored, about ") && notes[0].ends_with("the compile took 0.7 s"), "{notes:?}");
    assert!(!notes[0].contains("at 7.6 MiB/s"), "the measured speed is used: {notes:?}");
}

#[test]
fn a_429_on_a_part_ends_the_fetch_of_the_file_with_one_line_and_no_error_and_no_request_goes_out_for_half_a_minute() {
    let w = world("limited", 6 * PART);
    let mut content = w.content();
    content.limit_parts_after = Some(3);
    let server = serve(content);
    let dir = folder("limited");
    let first = store(&server.url, &dir, 4);
    let keep14 = folder("limited-here");
    let local = LocalStore::open(&keep14, 1 << 30).unwrap();
    let chain = ChainStore::new(local, vec![Box::new(first)], true).with_trust(Trust::new(1, None, Ok(w.pool())));
    // a strict build too: the answer is a miss, not an error
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_none());
    assert_eq!(chain.local.keys(), Vec::<String>::new());
    assert!(dir.join("remote-limited").exists());
    assert!(!dir.join("remote-down").exists(), "a limit is no failure of the host");
    let asked = server.requests.load(Ordering::SeqCst);
    eprintln!("the server answered 429 after 3 parts: the file was not fetched ({asked} requests), the crate is compiled");
    // the next crates (each its own process and store) send no request and say no line
    for n in 0..5 {
        let next = store(&server.url, &dir, 4);
        let chain = w.chain(&format!("limited-{n}"), next);
        assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_none());
    }
    assert_eq!(server.requests.load(Ordering::SeqCst), asked);
    // half a minute later it is asked again
    let later = store(&server.url, &dir, 4).with_clock(Box::new(|| crate::clock::now_s() + LIMITED_BACK_OFF_S + 1));
    let _ = later.entries(&w.key).unwrap();
    assert_eq!(server.requests.load(Ordering::SeqCst), asked + 1);
}

#[test]
fn a_429_on_the_entries_is_one_line_and_a_miss_in_every_build() {
    let w = world("limited-entries", 100);
    let mut content = w.content();
    content.status = Some(429);
    let server = serve(content);
    let keep15 = folder("limited-entries");
    let soft = store(&server.url, &keep15, 4);
    assert!(soft.entries(&w.key).unwrap().is_empty());
    assert_eq!(soft.lines_said(), 1);
    let keep16 = folder("limited-entries-strict");
    let strict = HttpStore::new(Remote { url: server.url.clone(), seconds: 4 }, &keep16, true, None, false);
    assert!(strict.entries(&w.key).unwrap().is_empty());
}

#[test]
fn the_stats_line_of_the_requests_says_how_many_made_a_connection_and_what_each_step_took() {
    let dir = folder("requests-line");
    assert_eq!(requests_line(&dir), None, "no log, no line");
    fs::write(
        dir.join("http.log"),
        "1\t200\tnew\t2.0\t80.0\t400.0\t410.0\tGET\t/v2/pool-list\n2\t404\treused\t0.0\t0.0\t200.0\t201.0\tGET\t/v2/entries/pool/k\n3\t0\tnew\t1.0\t70.0\t0.0\t4000.0\tGET\t/v2/entries/pool/k\n",
    )
    .unwrap();
    let line = requests_line(&dir).unwrap();
    assert!(line.contains("3 (2 made their own connection, 1 reused one, 1 got no answer)"), "{line}");
    assert!(line.contains("1.0 ms to look up the name") && line.contains("50.0 ms to connect") && line.contains("200.0 ms until the answer began (the slowest 400.0 ms)"), "{line}");
    // a store leaves its lines in the folder it works in
    let w = world("requests-log", 1000);
    let server = serve(w.content());
    let chain = w.chain("requests-log", store(&server.url, &dir, 4));
    chain.find(&w.key, POOL_SCOPE).unwrap().unwrap();
    let text = fs::read_to_string(dir.join("http.log")).unwrap();
    assert_eq!(text.lines().count(), 3 + 2, "the entries and the file are two requests: {text}");
}

/// One page of the list as the Worker sends it: the rows are (key, crate, version, bytes, compile_ms), `next` is the cursor of the last row.
fn index_body(rows: &[(&str, &str, &str, u64, u64)], next: Option<&str>) -> String {
    let entries: Vec<String> = rows
        .iter()
        .map(|(key, name, version, bytes, compile_ms)| {
            format!(r#"{{"key":"{key}","signer":"ab","crate":"{name}","version":"{version}","bytes":{bytes},"compile_ms":{compile_ms},"added":1}}"#)
        })
        .collect();
    let next = next.map_or("null".to_string(), |n| format!("\"{n}\""));
    format!(r#"{{"format":1,"count":{},"next":{next},"entries":[{}]}}"#, entries.len(), entries.join(","))
}

fn index_requests(server: &Server) -> usize {
    server.paths.lock().unwrap().iter().filter(|p| p.starts_with("/v2/index")).count()
}

fn entry_requests(server: &Server) -> Vec<String> {
    server.paths.lock().unwrap().iter().filter(|p| p.starts_with("/v2/entries/")).cloned().collect()
}

/// A store whose clock is the number in `now`.
fn clocked(url: &str, dir: &Path, now: &Arc<std::sync::atomic::AtomicU64>) -> HttpStore {
    let now = now.clone();
    store(url, dir, 4).with_index().with_clock(Box::new(move || now.load(Ordering::SeqCst)))
}

#[test]
fn the_list_of_the_host_is_kept_as_a_snapshot_that_the_next_process_reads_until_it_is_old() {
    let w = world("snapshot", 1000);
    let mut content = w.content();
    content.index = Some(index_body(&[(w.key.as_str(), "dep", "1.2.3", 2048, 900)], None));
    let server = serve(content);
    let dir = folder("snapshot");
    let now = Arc::new(std::sync::atomic::AtomicU64::new(1_000_000));
    clocked(&server.url, &dir, &now).ensure_index();
    assert_eq!(index_requests(&server), 1);
    let kept = fs::read_to_string(dir.join("remote-index")).unwrap();
    assert!(kept.starts_with("azci-index 1 1000000 1\n") && kept.contains(&format!("{}\tdep\t1.2.3\t2048\t900\n", w.key)), "{kept}");
    // a process that starts before the refresh time reads the file
    now.store(1_000_000 + INDEX_REFRESH_S - 1, Ordering::SeqCst);
    let second = clocked(&server.url, &dir, &now);
    second.ensure_index();
    assert_eq!(index_requests(&server), 1, "read from the file");
    assert_eq!(second.index.borrow().as_ref().unwrap().rows[&w.key], [IndexRow { crate_name: "dep".into(), version: "1.2.3".into(), bytes: 2048, compile_ms: 900 }]);
    // one that starts at the refresh time fetches the list again
    now.store(1_000_000 + INDEX_REFRESH_S, Ordering::SeqCst);
    clocked(&server.url, &dir, &now).ensure_index();
    assert_eq!(index_requests(&server), 2);
}

#[test]
fn a_host_without_a_list_leaves_no_snapshot_and_is_asked_once_a_minute_for_all_processes() {
    let w = world("no-list", 1000);
    let server = serve(w.content());
    let dir = folder("no-list");
    let now = Arc::new(std::sync::atomic::AtomicU64::new(5_000));
    let first = clocked(&server.url, &dir, &now);
    first.ensure_index();
    assert!(first.index.borrow().is_none());
    assert!(!dir.join("remote-index").exists());
    assert_eq!(index_requests(&server), 1);
    now.store(5_000 + INDEX_RETRY_S - 1, Ordering::SeqCst);
    clocked(&server.url, &dir, &now).ensure_index();
    assert_eq!(index_requests(&server), 1, "the marker of the first attempt holds the others back");
    now.store(5_000 + INDEX_RETRY_S, Ordering::SeqCst);
    clocked(&server.url, &dir, &now).ensure_index();
    assert_eq!(index_requests(&server), 2);
    // every key is asked for as before
    assert!(matches!(first.index_verdict(&w.key), Verdict::Ask));
}

#[test]
fn a_list_of_more_pages_than_the_limit_is_a_partial_snapshot_and_a_key_it_lacks_is_asked_for() {
    let w = world("partial", 1000);
    let lacking = world("partial-lacking", 1000);
    let mut content = w.content();
    content.index = Some(index_body(&[(w.key.as_str(), "dep", "1.2.3", 2048, 900)], Some("33-aa:bb")));
    let server = serve(content);
    let dir = folder("partial");
    let s = store(&server.url, &dir, 4).with_index();
    s.ensure_index();
    assert_eq!(index_requests(&server), MOST_INDEX_PAGES, "one request for each page up to the limit");
    assert!(!s.index.borrow().as_ref().unwrap().complete);
    assert!(fs::read_to_string(dir.join("remote-index")).unwrap().starts_with(&format!("azci-index 1 {} 0\n", s.index.borrow().as_ref().unwrap().fetched_at)));
    assert!(matches!(s.index_verdict(&lacking.key), Verdict::Ask), "a partial snapshot says nothing about a key it lacks");
    assert!(s.entries(&lacking.key).unwrap().is_empty());
    assert_eq!(entry_requests(&server), [format!("/v2/entries/pool/{}", lacking.key)]);
}

#[test]
fn the_snapshot_text_reads_back_and_a_text_of_another_format_or_a_broken_line_is_no_snapshot() {
    let mut index = Index { fetched_at: 77, complete: true, rows: HashMap::new() };
    let page = index_body(&[("33-aa", "x", "1.0.0", 10, 20), ("33-aa", "x", "1.0.0", 11, 21), ("33-bb", "y", "2.0.0", 30, 40)], None);
    // keys that are no ids are left out of the snapshot
    assert_eq!(index.add_page(page.as_bytes()).unwrap(), None);
    assert!(index.rows.is_empty());
    let (a, b) = (id_of(HashRole::Id, &[b"a".as_slice()]), id_of(HashRole::Id, &[b"b".as_slice()]));
    let page = index_body(&[(a.as_str(), "x", "1.0.0", 10, 20), (a.as_str(), "x", "1.0.0", 11, 21), (b.as_str(), "y", "2.0.0", 30, 40)], Some("33-cc:dd"));
    assert_eq!(index.add_page(page.as_bytes()).unwrap().as_deref(), Some("33-cc:dd"));
    assert_eq!(index.rows[&a].len(), 2);
    assert_eq!(Index::from_text(&index.to_text()), Some(index.clone()));
    assert_eq!(Index::from_text("azci-index 2 77 1\n"), None);
    assert_eq!(Index::from_text(&format!("azci-index 1 77 1\n{a}\tx\t1.0.0\tmany\t20\n")), None);
    assert!(index.add_page(b"not json").is_err());
}

#[test]
fn with_the_list_an_absent_key_and_a_cheap_entry_send_no_request_for_entries_and_a_worthwhile_one_is_asked_for() {
    // the entry that is worth its fetch: compile 5000 ms; the cheap one: 40 ms, 2000 bytes; the third key is not in the list
    let mut w = world("decide", 1000);
    w.compile_ms = 5000;
    let cheap = id_of(HashRole::Id, &[b"decide-cheap".as_slice()]);
    let absent = id_of(HashRole::Id, &[b"decide-absent".as_slice()]);
    let mut content = w.content();
    content.index = Some(index_body(&[(cheap.as_str(), "dep", "1.2.3", 2000, 40), (w.key.as_str(), "dep", "1.2.3", 2000, 5000)], None));
    let server = serve(content);
    let dir = folder("decide");
    let chain = w.chain("decide", store(&server.url, &dir, 4).with_index());
    chain.look_ahead(&[cheap.as_str(), w.key.as_str(), absent.as_str()]);
    assert!(chain.find(&cheap, POOL_SCOPE).unwrap().is_none());
    assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_some());
    assert!(chain.find(&absent, POOL_SCOPE).unwrap().is_none());
    assert_eq!(index_requests(&server), 1);
    assert_eq!(entry_requests(&server), [format!("/v2/entries/pool/{}", w.key)], "one request for entries, for the worthwhile key");
    let notes = chain.take_notes();
    eprintln!("{}", notes.join("\n"));
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with("dep 1.2.3: 0.0 MiB stored, about 0.") && notes[0].ends_with("the compile took 0.0 s"), "{notes:?}");
}

#[test]
fn a_pull_and_a_store_of_another_ecosystem_leave_the_list_alone() {
    let w = world("pull-list", 1000);
    let mut content = w.content();
    content.index = Some(index_body(&[(w.key.as_str(), "dep", "1.2.3", 2000, 1)], None));
    let server = serve(content);
    let dir = folder("pull-list");
    let pulling = store(&server.url, &dir, 4).with_index().for_pull();
    pulling.entries(&w.key).unwrap();
    let other = store(&server.url, &dir, 4).with_index().for_ecosystem("npm");
    other.entries(&w.key).unwrap();
    assert_eq!(index_requests(&server), 0, "neither of them reads the list");
    assert_eq!(entry_requests(&server), [format!("/v2/entries/pool/{}?pull=1", w.key), format!("/v2/entries/npm/{}", w.key)], "both ask for the entry, however cheap the list calls it");
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

/// Every file and folder at and below `dir` with its mode, as `(path relative to dir, mode)`.
#[cfg(unix)]
fn modes_below(dir: &Path) -> Vec<(String, u32)> {
    let mut found = vec![(String::new(), mode_of(dir))];
    let mut todo = vec![dir.to_path_buf()];
    while let Some(folder) = todo.pop() {
        for item in fs::read_dir(&folder).unwrap() {
            let path = item.unwrap().path();
            found.push((path.strip_prefix(dir).unwrap().display().to_string(), mode_of(&path)));
            if path.is_dir() {
                todo.push(path);
            }
        }
    }
    found.sort();
    found
}

#[cfg(unix)]
#[test]
fn the_markers_the_snapshot_and_the_folder_of_the_shared_cache_are_private_when_the_umask_is_002() {
    // three hosts: one that answers like the Worker (list, pool list, a file of 300 kB, a fill of 91 percent), one that answers 429 and
    // one that answers 503; each store starts in a folder that the store makes itself
    let w = world("modes", 300 << 10);
    let keys = vec![w.writer.verify_keys()];
    let (text, sig) = make_pool_list(&w.release.signing_keys(), 2, 50, &keys).unwrap();
    let mut content = w.content();
    content.pool_list = Some((text, sig));
    content.fill = Some(91);
    content.send_stored = true;
    content.index = Some(index_body(&[(w.key.as_str(), "dep", "1.2.3", 300_000, 5000)], None));
    let good = serve(content);
    let mut limited = w.content();
    limited.status = Some(429);
    let limited = serve(limited);
    let mut failing = w.content();
    failing.status = Some(503);
    let failing = serve(failing);
    let base = folder("modes");
    let (dir_good, dir_limited, dir_down) = (base.join("good"), base.join("limited"), base.join("down"));
    // SAFETY: umask sets the mask of this process; the old mask is put back below.
    let saved = unsafe { libc::umask(0o002) };
    let release = Some(w.release.verify_keys());
    let reader = HttpStore::new(Remote { url: good.url.clone(), seconds: 4 }, &dir_good, false, release, true).with_index();
    let entries = reader.entries(&w.key);
    let file = entries.as_ref().ok().and_then(|found| found.first()).map(|entry| reader.blob(&entry.outputs[0].blob));
    let _ = store(&limited.url, &dir_limited, 4).entries(&w.key);
    let _ = store(&failing.url, &dir_down, 2).entries(&w.key);
    // SAFETY: as above.
    unsafe { libc::umask(saved) };
    assert_eq!(entries.unwrap().len(), 1);
    assert!(file.unwrap().unwrap().is_some_and(|data| data.len() == 300 << 10));
    for (dir, markers) in [
        (&dir_good, vec!["remote-index", "remote-index.checked", "remote-round-ms", "remote-throughput", "remote-pressure", "pool-list.checked", "http.log"]),
        (&dir_limited, vec!["remote-limited"]),
        (&dir_down, vec!["remote-down"]),
    ] {
        let found = modes_below(dir);
        let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
        for marker in markers {
            assert!(names.contains(&marker), "{marker} is written in {}: {names:?}", dir.display());
        }
        for (name, mode) in &found {
            let want = if name.is_empty() || dir.join(name).is_dir() { 0o700 } else { 0o600 };
            assert_eq!(*mode, want, "{} below {}: mode {mode:o}", if name.is_empty() { "the folder" } else { name.as_str() }, dir.display());
        }
    }
    assert!(cache_trust::default_pool_path(&dir_good).exists(), "the pool list is kept");
}
