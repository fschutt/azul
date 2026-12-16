//! The shared cache as a store, against a server on this machine that answers like the Worker: normal, slow, and closed.

use std::{
    collections::HashMap,
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use super::*;
use crate::{
    cache::{blob_id, id_of, ChainStore, LocalStore, Meta, Output, Producer, POOL_SCOPE},
    cache_trust::{make_pool_list, sign_entry, Pool, Signing, Trust},
};
use azul_crypto::hash::HashRole;

const PART: usize = 1 << 20;

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-http-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// What the server holds and how it behaves.
#[derive(Default)]
struct Content {
    entries: HashMap<String, Vec<String>>,
    blobs: HashMap<String, Vec<u8>>,
    pool_list: Option<(String, Vec<u8>)>,
    fill: Option<u64>,
    delay: Duration,
    status: Option<u16>,
}

struct Server {
    url: String,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    paths: Arc<Mutex<Vec<String>>>,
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
                r.fetch_add(1, Ordering::SeqCst);
                let path = text.split_whitespace().nth(1).unwrap_or("").to_string();
                p.lock().unwrap().push(path.clone());
                thread::sleep(content.delay);
                let mut headers: Vec<(&str, String)> = Vec::new();
                if let Some(fill) = content.fill {
                    headers.push(("x-azci-cache-fill", fill.to_string()));
                }
                if let Some(status) = content.status {
                    return answer(&mut stream, status, &headers, b"no\n");
                }
                if let Some(key) = path.strip_prefix("/v2/entries/pool/") {
                    match content.entries.get(key) {
                        Some(docs) => answer(&mut stream, 200, &headers, format!("[{}]", docs.join(",")).as_bytes()),
                        None => answer(&mut stream, 404, &headers, b"no\n"),
                    }
                } else if let Some(rest) = path.strip_prefix("/v2/blobs/") {
                    let (id, seq) = rest.split_once('/').unwrap_or((rest, "0"));
                    match content.blobs.get(id) {
                        Some(data) => {
                            let seq: usize = seq.parse().unwrap_or(0);
                            let parts = data.chunks(PART).count().max(1);
                            headers.push(("x-azci-parts", parts.to_string()));
                            match data.chunks(PART).nth(seq) {
                                Some(part) => answer(&mut stream, 200, &headers, part),
                                None => answer(&mut stream, 404, &headers, b"no\n"),
                            }
                        }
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
    Server { url, requests, stop, paths }
}

/// An address that nothing listens on.
fn closed_address() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

struct World {
    key: String,
    data: Vec<u8>,
    release: Signing,
    writer: Signing,
}

fn world(name: &str, size: usize) -> World {
    World {
        key: id_of(HashRole::Id, &[name.as_bytes()]),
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
            compile_ms: 1500,
            verified: 1,
            bad: false,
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

    fn chain(&self, name: &str, store: HttpStore) -> ChainStore {
        let local = LocalStore::open(&folder(&format!("{name}-here")), 1 << 30).unwrap();
        ChainStore::new(local, vec![Box::new(store)], false).with_trust(Trust::new(1, None, Ok(self.pool())))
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
    assert_eq!(paths, [format!("/v2/entries/pool/{}", w.key), format!("/v2/blobs/{}/0", blob_id(&w.data)), format!("/v2/blobs/{}/1", blob_id(&w.data)), format!("/v2/blobs/{}/2", blob_id(&w.data))]);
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
    assert!(marker > cache::now_s() && marker <= cache::now_s() + BACK_OFF_S);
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
    assert!((900..3000).contains(&first_ms), "the timeout is 1 s: {first_ms} ms");
    let started = Instant::now();
    for n in 0..10 {
        let chain = w.chain(&format!("slow-{n}"), store(&server.url, &dir, 1));
        assert!(chain.find(&w.key, POOL_SCOPE).unwrap().is_none());
    }
    let rest_ms = started.elapsed().as_millis();
    eprintln!("slow (server answers after 6 s, timeout 1 s): the first lookup took {first_ms} ms; 10 more lookups took {rest_ms} ms; the server saw {} request", server.requests.load(Ordering::SeqCst));
    assert!(rest_ms < 500, "{rest_ms} ms");
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);
    // a minute later the host is asked again
    let later = store(&server.url, &dir, 1).with_clock(Box::new(|| cache::now_s() + BACK_OFF_S + 1));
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
    let local = LocalStore::open(&folder("flipped-here"), 1 << 30).unwrap();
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
    let own = HttpStore::new(Remote { url: server.url.clone(), seconds: 4 }, &folder("pool-list-own"), false, Some(w.release.verify_keys()), false);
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
    let third = store(&server.url, &folder("pressure-low"), 4);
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
    assert_eq!((seconds_from(None), seconds_from(Some("0")), seconds_from(Some("500")), seconds_from(Some("soon")), seconds_from(Some("9"))), (4, 1, 30, 4, 9));
    assert_eq!(host_of("https://cache.azlin.io/x"), "cache.azlin.io");
}
