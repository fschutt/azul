//! Two or three proxies in one process, each with a fake runner, on ports of the loopback address.

use std::{
    io::{BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    os::unix::net::UnixListener,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use azlin_sdt::BridgeKey;
use azrun::http as raw;
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::hub::Hub;
use crate::{
    fixtures::{container_with, keyset, open, HOST, PROGRAM, SITE},
    limits::Limits,
    proxylist::{dir, Member, ProxyList},
    server::{Clock, Mode, Server, Shared, Stop},
    site::Site,
    sites::Sites,
    store::Store,
    tls::Certificates,
};

const CACHE: &str = "\n[app_cache]\nttl = \"60s\"\n";

/// The runner of a node: what it says of its state, what it does with a visitor, and what it was asked.
struct FakeRunner {
    seen: Arc<Mutex<Vec<String>>>,
    /// `ready`, `starting` or `failed`: the state of version 1.
    word: Arc<Mutex<String>>,
    /// Whether a visitor is refused though the state says ready.
    refuses: Arc<Mutex<bool>>,
}

fn fake_runner(name: &str, socket: &Path, folders: &str) -> FakeRunner {
    let fake = FakeRunner { seen: Arc::default(), word: Arc::new(Mutex::new("ready".to_string())), refuses: Arc::default() };
    let listener = UnixListener::bind(socket).unwrap();
    let (seen, word, refuses, name, folders) = (Arc::clone(&fake.seen), Arc::clone(&fake.word), Arc::clone(&fake.refuses), name.to_string(), folders.to_string());
    let count = Arc::new(AtomicUsize::new(0));
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (seen, word, refuses, name, folders, count) = (Arc::clone(&seen), Arc::clone(&word), Arc::clone(&refuses), name.clone(), folders.clone(), Arc::clone(&count));
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let Ok(request) = raw::read_request(&mut reader, 65536) else { return };
                let mut body = Vec::new();
                match raw::framing(&request.headers).unwrap() {
                    raw::Framing::None => {}
                    raw::Framing::Fixed(length) => raw::copy_fixed(&mut reader, length, &mut body).unwrap(),
                    raw::Framing::Chunked => drop(raw::read_chunked(&mut reader, u64::MAX, &mut body).unwrap()),
                }
                if request.target.starts_with("/v1/state") {
                    let word = word.lock().unwrap().clone();
                    let live = if word == "ready" { "1" } else { "null" };
                    let json = format!("{{\"version\":\"0.1.0\",\"sites\":{{\"{HOST}\":{{\"live\":{live},\"versions\":[{{\"version\":1,\"state\":\"{word}\"}}],\"folders\":[{folders}],\"gate\":{{\"places\":2,\"free\":2,\"waiting\":0}}}}}}}}");
                    let _ = raw::write_answer(&mut stream, 200, &[], json.as_bytes());
                    return;
                }
                if request.target.starts_with("/v1/") {
                    seen.lock().unwrap().push(format!("{} {}", request.target, String::from_utf8_lossy(&body)));
                    let _ = raw::write_answer(&mut stream, 200, &[], b"{}");
                    return;
                }
                if *refuses.lock().unwrap() {
                    let _ = raw::write_answer(&mut stream, 503, &[("X-Azrun-Refusal", "yes".to_string()), ("Retry-After", "5".to_string())], b"the app is starting\n");
                    return;
                }
                let header = |name: &str| request.header(name).unwrap_or("-").to_string();
                seen.lock().unwrap().push(format!("{} {} for={} proto={} body={} cookie={} forged={}", request.method, request.target, header("X-Forwarded-For"), header("X-Forwarded-Proto"), body.len(), header("Cookie"), header("X-Azproxy-Trust")));
                let number = count.fetch_add(1, Ordering::SeqCst);
                let (status, headers) = match request.path() {
                    "/moved" => (302, vec![("Location", "/there".to_string()), ("Set-Cookie", "a=1".to_string()), ("Set-Cookie", "b=2".to_string())]),
                    _ => (200, vec![("Content-Type", "text/html".to_string())]),
                };
                if request.path() == "/break" {
                    return;
                }
                if request.path() == "/big" {
                    let _ = raw::write_answer(&mut stream, 200, &headers, &vec![b'z'; 300_000]);
                    return;
                }
                let _ = raw::write_answer(&mut stream, status, &headers, format!("{name} {number}").as_bytes());
            });
        }
    });
    fake
}

struct Node {
    store: Store,
    key: BridgeKey,
    sites: Arc<Sites>,
    hub: Option<Arc<Hub>>,
    /// Where visitors ask, and where the other servers do.
    addr: SocketAddr,
    peer_addr: SocketAddr,
    stops: Vec<Stop>,
    runner: Option<FakeRunner>,
}

impl Node {
    fn hub(&self) -> &Arc<Hub> {
        self.hub.as_ref().unwrap()
    }

    fn seen(&self) -> Vec<String> {
        self.runner.as_ref().unwrap().seen.lock().unwrap().clone()
    }

    /// Looks at the lists, the runner and the others, as the thread of the hub does.
    fn look(&self) {
        let hub = self.hub();
        hub.look_at_lists();
        hub.look_at_runner();
        for peer in hub.peers() {
            hub.look_at(&peer);
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.stops.iter().for_each(Stop::stop);
    }
}

fn node(dir: &TempDir, name: &str, runner: bool, folders: &str) -> Node {
    let store = Store::new(dir.path().join(name));
    store.ensure().unwrap();
    let key = BridgeKey::generate(azlin_sdt::Suite::DEFAULT, &mut OsRng).unwrap();
    azdrive_cli::tools::perm::write_file(&store.bridge_key_file(), key.to_text().as_bytes(), 0o600, true).unwrap();
    let text = format!(
        "format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"App\"\nhosts = [\"{HOST}\"]\nkind = \"wasix\"\n\n[routes]\ndeny = [\"/xmlrpc.php\"]\n\n[[routes.static]]\nprefix = \"/static/\"\nfrom = \"tree\"\n\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.2102\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\"]\n\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n{CACHE}",
        "f2".repeat(32)
    );
    let keys = keyset();
    // The same bytes on every node: the version is the same one.
    let bytes = {
        let shared = dir.path().join("site.sdt");
        if !shared.is_file() {
            std::fs::write(&shared, container_with(&keys, &text, SITE, 1, &[("index.php", b"<?php"), ("static/a.css", b"body{}")]).0).unwrap();
        }
        std::fs::read(&shared).unwrap()
    };
    let folder = store.ensure_site(HOST).unwrap().versions_dir().join("1-test");
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    let socket = store.root().join("azrun.sock");
    let fake = runner.then(|| fake_runner(name, &socket, folders));
    let sites = Arc::new(Sites::with_runner(socket));
    sites.add(HOST, Arc::new(Shared::new(Some(Site::load(&folder).unwrap()))));
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let certificates = Arc::new(Certificates::new());
    let plain = Server::bind("127.0.0.1", 0, Arc::clone(&sites), Limits::default(), Arc::clone(&clock)).unwrap();
    let redirect = Server::bind_mode("127.0.0.1", 0, Mode::Redirect { https_port: 443, certificates, acme: None, lists: None }, Arc::clone(&sites), Limits::default(), Arc::clone(&clock)).unwrap();
    let (addr, peer_addr, stops) = (plain.addr(), redirect.addr(), vec![plain.stop_handle(), redirect.stop_handle()]);
    thread::spawn(move || plain.run());
    thread::spawn(move || redirect.run());
    Node { store, key, sites, hub: None, addr, peer_addr, stops, runner: fake }
}

/// Gives every node the list of `members`, as a list that was taken lies in its folder.
fn list(nodes: &[&Node], members: &[&Node], serial: u64) {
    let mut members: Vec<Member> = members
        .iter()
        .map(|node| Member { name: node.store.root().file_name().unwrap().to_string_lossy().to_string(), id: crate::records::fingerprint(&node.key.announced_public().unwrap()), addresses: vec![node.peer_addr.ip()], place: None, port: Some(node.peer_addr.port()) })
        .collect();
    members.sort_by(|a, b| a.name.cmp(&b.name));
    let text = format!("{}sig 00\n", ProxyList { network: "main".to_string(), serial, issued: 1, members }.body());
    for node in nodes {
        std::fs::create_dir_all(dir(node.store.root())).unwrap();
        std::fs::write(dir(node.store.root()).join("main.txt"), &text).unwrap();
    }
}

/// The nodes in one network, each with its hub, after the first looks.
fn start(nodes: &mut [&mut Node]) {
    let all: Vec<&Node> = nodes.iter().map(|node| &**node).collect();
    list(&all, &all, 1);
    let clock: Clock = Arc::new(|| 1_800_000_000);
    for node in nodes.iter_mut() {
        let hub = Arc::new(Hub::new(&node.store, &node.sites, &clock).unwrap());
        node.sites.set_hub(Arc::clone(&hub));
        node.hub = Some(hub);
    }
    for _ in 0..2 {
        nodes.iter().for_each(|node| node.look());
    }
}

fn talk(addr: SocketAddr, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream.write_all(request).unwrap();
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).to_string()
}

fn get(node: &Node, path: &str) -> String {
    talk(node.addr, format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nCookie: login=me\r\nX-Azproxy-Trust: yes\r\nX-Forwarded-For: 6.6.6.6\r\nConnection: close\r\n\r\n").as_bytes())
}

#[test]
fn a_server_without_a_runner_has_the_other_one_answer_and_the_visitor_sees_no_difference() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let page = get(&a, "/hello?x=1");
    assert!(page.starts_with("HTTP/1.1 200 OK\r\n") && page.ends_with("b 0"), "{page}");
    assert_eq!(b.seen(), ["GET /hello?x=1 for=127.0.0.1 proto=http body=0 cookie=login=me forged=-"]);
    let moved = get(&a, "/moved");
    assert!(moved.starts_with("HTTP/1.1 302") && moved.contains("Location: /there\r\n") && moved.contains("Set-Cookie: a=1\r\n") && moved.contains("Set-Cookie: b=2\r\n"), "{moved}");
    let big = get(&a, "/big");
    assert_eq!(big.split_once("\r\n\r\n").unwrap().1.len(), 300_000);
    // The files of the version are answered where the visitor is.
    let before = b.seen().len();
    assert!(get(&a, "/static/a.css").contains("body{}"));
    assert!(get(&a, "/xmlrpc.php").starts_with("HTTP/1.1 403"));
    assert_eq!(b.seen().len(), before);
}

#[test]
fn a_body_reaches_the_other_server_whole_in_either_framing_and_under_its_cap() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let body = vec![b'q'; 200_000];
    let mut fixed = format!("POST /save HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    fixed.extend_from_slice(&body);
    assert!(talk(a.addr, &fixed).starts_with("HTTP/1.1 200"));
    let mut chunked = format!("PUT /save HTTP/1.1\r\nHost: {HOST}\r\nTransfer-Encoding: chunked\r\n\r\n").into_bytes();
    for piece in body.chunks(70_000) {
        chunked.extend_from_slice(format!("{:x}\r\n", piece.len()).as_bytes());
        chunked.extend_from_slice(piece);
        chunked.extend_from_slice(b"\r\n");
    }
    chunked.extend_from_slice(b"0\r\n\r\n");
    assert!(talk(a.addr, &chunked).starts_with("HTTP/1.1 200"));
    assert!(b.seen().iter().all(|line| line.contains("body=200000")) && b.seen().len() == 2, "{:?}", b.seen());
    let asks = format!("POST /save HTTP/1.1\r\nHost: {HOST}\r\nExpect: 100-continue\r\nContent-Length: 3\r\n\r\nabc");
    assert!(talk(a.addr, asks.as_bytes()).starts_with("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200"));
    let huge = format!("POST /save HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 999999999999\r\n\r\n");
    assert!(talk(a.addr, huge.as_bytes()).starts_with("HTTP/1.1 413"));
    assert_eq!(b.seen().len(), 3);
}

#[test]
fn many_requests_use_few_links() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    for n in 0..60 {
        assert!(get(&a, &format!("/n/{n}")).starts_with("HTTP/1.1 200"));
    }
    let status = a.hub().status();
    assert_eq!(status["peers"][0]["passed"], 60, "{status}");
    assert!(status["peers"][0]["links_opened"].as_u64().unwrap() <= 2, "{status}");
    assert_eq!((status["peers"][0]["azrun"].as_str(), status["azrun"].as_str()), (Some("0.1.0"), None));
    assert_eq!(b.hub().status()["taken"], 60);
}

#[test]
fn a_runner_that_refuses_or_is_not_ready_hands_the_request_on() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    assert!(get(&a, "/x").ends_with("a 0"), "it is free, so it stays");
    // The state of a second ago says ready and the runner refuses.
    *a.runner.as_ref().unwrap().refuses.lock().unwrap() = true;
    assert!(get(&a, "/x").ends_with("b 0"));
    for word in ["starting", "failed"] {
        *a.runner.as_ref().unwrap().word.lock().unwrap() = word.to_string();
        a.look();
        let empty_post = format!("POST /do HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 0\r\n\r\n");
        assert!(talk(a.addr, empty_post.as_bytes()).contains("\r\n\r\nb "));
    }
    // Nobody can: one refusal, no circle.
    *b.runner.as_ref().unwrap().refuses.lock().unwrap() = true;
    let nobody = get(&a, "/x");
    assert!(nobody.starts_with("HTTP/1.1 503") && nobody.contains("Retry-After: 5") && nobody.contains("the app is starting"), "{nobody}");
}

#[test]
fn a_request_that_changes_something_never_runs_twice() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    *a.runner.as_ref().unwrap().word.lock().unwrap() = "failed".to_string();
    start(&mut [&mut a, &mut b]);
    let post = format!("POST /break HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 2\r\n\r\nhi");
    assert!(talk(a.addr, post.as_bytes()).starts_with("HTTP/1.1 502"));
    assert_eq!((a.seen().len(), b.seen().len()), (0, 1), "the app of b saw it and broke off");
    // A request that only reads is asked again: the runner of a is, though it was not ready at the last look.
    assert!(get(&a, "/break").starts_with("HTTP/1.1 502"));
    assert_eq!(a.seen().len(), 1);
}

#[test]
fn a_write_on_one_server_drops_the_kept_pages_of_all_before_the_visitor_has_the_answer() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let page = |node: &Node| talk(node.addr, format!("GET /page HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
    let kept = |node: &Node| node.sites.get(HOST).unwrap().app_cache.size().0;
    page(&a);
    page(&b);
    assert_eq!((kept(&a), kept(&b)), (1, 1));
    assert!(page(&b).contains("\r\nAge: "));
    let post = format!("POST /save HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 2\r\n\r\nhi");
    let mut stream = TcpStream::connect(a.addr).unwrap();
    stream.write_all(post.as_bytes()).unwrap();
    let mut first = [0u8; 12];
    stream.read_exact(&mut first).unwrap();
    assert_eq!((kept(&a), kept(&b)), (0, 0), "at the first byte of the answer");
    // A word that did not arrive is made up for by the next look.
    page(&b);
    assert_eq!(kept(&b), 1);
    a.hub().purge(HOST);
    b.look();
    assert_eq!(kept(&b), 1, "nothing was written since");
    a.hub().wrote(HOST);
    assert_eq!(kept(&b), 0);
}

#[test]
fn a_server_that_is_taken_off_the_list_is_cut_off() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    assert!(get(&a, "/x").starts_with("HTTP/1.1 200"));
    // Only b has the new list: the link that is open is good for nothing more, and a new one is refused.
    list(&[&b], &[&b], 2);
    b.hub().look_at_lists();
    assert!(b.hub().peers().is_empty());
    assert!(get(&a, "/x").starts_with("HTTP/1.1 50"));
    let seen = b.seen().len();
    for _ in 0..4 {
        a.look();
    }
    let status = a.hub().status();
    assert_eq!(status["peers"][0]["state"], "down", "{status}");
    assert!(get(&a, "/x").starts_with("HTTP/1.1 503"));
    assert_eq!(b.seen().len(), seen);
}

#[test]
fn an_app_with_a_database_file_runs_on_the_server_that_had_it_first() {
    let dir = TempDir::new("peers");
    let folder = |made: u64| format!("{{\"name\":\"db\",\"exclusive\":true,\"made\":{made}}},{{\"name\":\"uploads\",\"exclusive\":false,\"made\":1}}");
    let (mut a, mut b) = (node(&dir, "a", true, &folder(20)), node(&dir, "b", true, &folder(10)));
    start(&mut [&mut a, &mut b]);
    assert!(get(&a, "/x").ends_with("b 0"), "its own copy is another database");
    assert!(get(&b, "/x").ends_with("b 1"));
    assert_eq!((a.hub().runs_jobs(HOST), b.hub().runs_jobs(HOST)), (false, true));
    a.hub().settle_jobs();
    b.hub().settle_jobs();
    assert!(a.seen().iter().any(|line| line.starts_with("/v1/hold-jobs") && line.contains("\"seconds\":90")), "{:?}", a.seen());
    assert!(!b.seen().iter().any(|line| line.starts_with("/v1/hold-jobs")));
    b.stops.iter().for_each(Stop::stop);
    for peer in a.hub().peers() {
        peer.cut();
    }
    for _ in 0..4 {
        a.look();
    }
    let alone = get(&a, "/x");
    assert!(alone.starts_with("HTTP/1.1 503") && alone.contains("keeps its database on the server b"), "{alone}");
    assert_eq!(a.seen().iter().filter(|line| line.starts_with("GET ")).count(), 0);
}

#[test]
fn the_jobs_of_an_app_run_on_one_server() {
    let dir = TempDir::new("peers");
    let mut nodes = [node(&dir, "a", true, ""), node(&dir, "b", true, ""), node(&dir, "c", false, "")];
    start(&mut nodes.iter_mut().collect::<Vec<_>>());
    let runs: Vec<bool> = nodes[..2].iter().map(|node| node.hub().runs_jobs(HOST)).collect();
    assert_eq!(runs.iter().filter(|runs| **runs).count(), 1, "{runs:?}");
}

#[test]
fn the_status_of_a_server_names_the_others_and_ends_when_the_proxy_does() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let now = 1_800_000_000;
    assert!(super::status(&a.store, now).is_none(), "nothing was written yet");
    std::fs::write(a.store.root().join(super::STATUS_FILE), a.hub().status().to_string()).unwrap();
    let listing = crate::sitelist::list_root(&a.store, now, None).unwrap().to_json();
    let mesh = &listing["proxies"][0]["mesh"];
    assert_eq!((mesh["azproxy"].as_str(), mesh["lists"]["main"].as_u64()), (Some(PROGRAM), Some(1)), "{mesh}");
    assert_eq!((mesh["peers"][0]["name"].as_str(), mesh["peers"][0]["state"].as_str(), mesh["peers"][0]["azproxy"].as_str()), (Some("b"), Some("up"), Some(PROGRAM)));
    let (_, _, read) = crate::sitelist::read_server_json_whole(&listing.to_string()).unwrap();
    let lines = super::lines("a", &read.unwrap());
    assert!(lines.contains("a: azproxy") && lines.contains("azrun -") && lines.contains("b up"), "{lines}");
    assert!(super::status(&a.store, now + 60).is_none(), "a proxy that stopped has no state");
}

#[test]
fn a_secret_is_made_by_one_server_and_fetched_by_the_other() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    use super::secrets::Missing;
    let said = [a.hub().missing_secret(HOST), b.hub().missing_secret(HOST)];
    assert!(said == [Missing::Make, Missing::Wait] || said == [Missing::Wait, Missing::Make], "{said:?}");
}
