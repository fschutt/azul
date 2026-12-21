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

use super::{
    hub::Hub,
    secrets::{Missing, Secret},
};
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
    /// The version that is live; version 1 stays as `word` says beside another one.
    live: Arc<Mutex<u64>>,
    /// Whether a visitor is refused though the state says ready.
    refuses: Arc<Mutex<bool>>,
}

/// The calls for files, on a real folder, by the code of azrun.
fn answer_file(stream: &mut std::os::unix::net::UnixStream, request: &raw::Request, body: &[u8], files: &Path) {
    let folder = azrun::files::Folder { path: files.to_path_buf(), quota_mb: 10, exclusive: false };
    let asked = |key: &str| request.query_value(key).and_then(raw::percent_decode).unwrap_or_default();
    let (path, ok) = (asked("path"), |stream: &mut std::os::unix::net::UnixStream| drop(raw::write_answer(stream, 200, &[], b"{}")));
    match (request.path(), request.method.as_str()) {
        ("/v1/files", _) => drop(raw::write_answer(stream, 200, &[], azrun::files::list(files).unwrap().as_bytes())),
        (_, "GET") if path.starts_with("slow") => {
            thread::sleep(Duration::from_millis(60));
            let modified = azrun::files::modified(&std::fs::metadata(files.join(&path)).unwrap());
            let _ = raw::write_answer(stream, 200, &[("X-Modified", modified.to_string())], &std::fs::read(files.join(&path)).unwrap());
        }
        (_, "GET") => match std::fs::read(files.join(&path)) {
            Ok(bytes) => {
                let modified = azrun::files::modified(&std::fs::metadata(files.join(&path)).unwrap());
                let _ = raw::write_answer(stream, 200, &[("X-Modified", modified.to_string())], &bytes);
            }
            Err(_) => drop(raw::write_answer(stream, 404, &[], b"none")),
        },
        (_, "PUT") => {
            let number = path.bytes().fold(7u64, |sum, byte| sum.wrapping_mul(31).wrapping_add(u64::from(byte)));
            azrun::files::put(&folder, &path, asked("modified").parse().unwrap(), body.len() as u64, &mut std::io::Cursor::new(body.to_vec()), number).unwrap();
            ok(stream);
        }
        _ => {
            azrun::files::remove(&folder, &path).unwrap();
            ok(stream);
        }
    }
}

fn fake_runner(name: &str, socket: &Path, folders: &str) -> FakeRunner {
    let files = socket.with_file_name("files");
    std::fs::create_dir_all(&files).unwrap();
    let fake = FakeRunner { seen: Arc::default(), word: Arc::new(Mutex::new("ready".to_string())), live: Arc::new(Mutex::new(1)), refuses: Arc::default() };
    let listener = UnixListener::bind(socket).unwrap();
    let live = Arc::clone(&fake.live);
    let (seen, word, refuses, name, folders) = (Arc::clone(&fake.seen), Arc::clone(&fake.word), Arc::clone(&fake.refuses), name.to_string(), folders.to_string());
    let count = Arc::new(AtomicUsize::new(0));
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (seen, word, refuses, name, folders, count, files) = (Arc::clone(&seen), Arc::clone(&word), Arc::clone(&refuses), name.clone(), folders.clone(), Arc::clone(&count), files.clone());
            let live = Arc::clone(&live);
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
                    let number = *live.lock().unwrap();
                    let live = if word == "ready" { number.to_string() } else { "null".to_string() };
                    let other = if number == 1 { String::new() } else { format!(",{{\"version\":{number},\"state\":\"ready\"}}") };
                    let json = format!("{{\"version\":\"0.1.0\",\"sites\":{{\"{HOST}\":{{\"live\":{live},\"versions\":[{{\"version\":1,\"state\":\"{word}\"}}{other}],\"folders\":[{folders}],\"gate\":{{\"places\":2,\"free\":2,\"waiting\":0}}}}}}}}");
                    let _ = raw::write_answer(&mut stream, 200, &[], json.as_bytes());
                    return;
                }
                if request.target.starts_with("/v1/file") {
                    answer_file(&mut stream, &request, &body, &files);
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
                match request.path() {
                    "/break" => return,
                    // Ten bytes of a hundred, then the app is gone.
                    "/half" => return drop(stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 100\r\n\r\n0123456789")),
                    "/slow" => thread::sleep(Duration::from_millis(1500)),
                    "/write" => std::fs::write(files.join("new.txt"), &body).unwrap(),
                    "/drop" => std::fs::remove_file(files.join("new.txt")).unwrap(),
                    _ => {}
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

fn site_text() -> String {
    format!(
        "format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"App\"\nhosts = [\"{HOST}\"]\nkind = \"wasix\"\n\n[routes]\ndeny = [\"/xmlrpc.php\"]\n\n[[routes.static]]\nprefix = \"/static/\"\nfrom = \"tree\"\n\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.2102\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\"]\nsecrets = [\"APP_SECRET\", \"MAIL_PASSWORD\"]\n\n[run.env]\nAPP_SECRET = \"${{secret:APP_SECRET}}\"\nMAIL_PASSWORD = \"${{secret:MAIL_PASSWORD}}\"\n\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n\n[[run.mount]]\nguest = \"/data/uploads\"\npersist = \"uploads\"\nquota_mb = 10\n{CACHE}",
        "f2".repeat(32)
    )
}

fn node(dir: &TempDir, name: &str, runner: bool, folders: &str) -> Node {
    let store = Store::new(dir.path().join(name));
    store.ensure().unwrap();
    let key = BridgeKey::generate(azlin_sdt::Suite::DEFAULT, &mut OsRng).unwrap();
    azdrive_cli::tools::perm::write_file(&store.bridge_key_file(), key.to_text().as_bytes(), 0o600, true).unwrap();
    let text = site_text();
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

/// Version 2 of the site goes live on `node`, as a deploy there does; the runner still has version 1 for a while.
fn goes_live_with_two(node: &Node) {
    let keys = keyset();
    let (bytes, _) = container_with(&keys, &site_text(), SITE, 2, &[("index.php", b"<?php // two"), ("static/a.css", b"body{}")]);
    let folder = node.store.site(HOST).unwrap().versions_dir().join("2-test");
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    node.sites.get(HOST).unwrap().set(Site::load(&folder).unwrap());
    *node.runner.as_ref().unwrap().live.lock().unwrap() = 2;
    node.hub().look_at_runner();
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

const UPLOADS: &str = "{\"name\":\"uploads\",\"exclusive\":false,\"made\":1}";

/// A secret of the app that a person set on `node`.
fn set_by_a_person(node: &Node, name: &str, value: &str) {
    let folder = node.store.root().join("secrets").join(HOST);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(name), value).unwrap();
}

#[test]
fn each_secret_goes_its_own_way_and_one_that_a_person_set_goes_nowhere() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    let made = Secret { name: "APP_SECRET".to_string(), value: "of-b".to_string(), made: 1_700_000_000 };
    made.keep(b.store.root(), HOST).unwrap();
    set_by_a_person(&b, "MAIL_PASSWORD", "hunter2");
    start(&mut [&mut a, &mut b]);
    // Of one app: the one that azproxy made comes, the other one is asked of the owner.
    assert_eq!(a.hub().missing_secret(HOST, "APP_SECRET"), Missing::Fetched);
    assert_eq!(a.hub().held_secrets(HOST), [made]);
    assert_eq!(a.hub().missing_secret(HOST, "MAIL_PASSWORD"), Missing::Set("b".to_string()));
    let (word, body) = a.hub().peers()[0].ask(a.hub().key(), &format!("secret {HOST} MAIL_PASSWORD"), 4096, Duration::from_secs(10)).unwrap();
    assert_eq!((word.as_str(), body.len()), ("none", 0));
    let status = a.hub().status();
    assert_eq!(status["peers"][0]["sites"][0]["secrets"], serde_json::json!({ "APP_SECRET": "same", "MAIL_PASSWORD": "missing here" }));
    assert!(status["problems"].to_string().contains("--secret MAIL_PASSWORD --network main"), "{status}");
    assert!(!status.to_string().contains("of-b") && !status.to_string().contains("hunter2") && !b.hub().report().to_text().contains("hunter2"));
    // The owner does that, and nothing is missing.
    set_by_a_person(&a, "MAIL_PASSWORD", "hunter2");
    a.look();
    a.hub().settle_secrets();
    assert_eq!(a.hub().held_secrets(HOST).len(), 2);
    assert_eq!(a.hub().status()["problems"], serde_json::json!([]));
}

#[test]
fn a_secret_that_a_person_set_is_made_up_nowhere_also_while_its_server_is_away() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    set_by_a_person(&b, "MAIL_PASSWORD", "hunter2");
    start(&mut [&mut a, &mut b]);
    a.hub().settle_secrets();
    b.stops.iter().for_each(Stop::stop);
    // a starts again and has never heard of b since.
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let again = Arc::new(Hub::new(&a.store, &a.sites, &clock).unwrap());
    assert!(again.peers()[0].report().is_none());
    assert!(matches!(again.missing_secret(HOST, "MAIL_PASSWORD"), Missing::Set(_)));
    // One that this server made before a person set it on the other one goes.
    let own = Secret { name: "APP_SECRET".to_string(), value: "made here".to_string(), made: 1_700_000_000 };
    own.keep(a.store.root(), HOST).unwrap();
    set_by_a_person(&b, "APP_SECRET", "set there");
    let mut c = node(&dir, "c", true, "");
    set_by_a_person(&c, "APP_SECRET", "set there");
    start(&mut [&mut a, &mut c]);
    let hub = Arc::new(Hub::new(&a.store, &a.sites, &clock).unwrap());
    hub.look_at(&hub.peers()[0]);
    hub.settle_secrets();
    assert!(hub.held_secrets(HOST).is_empty());
    assert_eq!(hub.missing_secret(HOST, "APP_SECRET"), Missing::Set("c".to_string()));
}

#[test]
fn a_server_that_leaves_in_the_middle_of_a_copy_gives_no_further_file() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS));
    for number in 0..80 {
        std::fs::write(b.store.root().join("files").join(format!("slow-{number}")), "x").unwrap();
    }
    start(&mut [&mut a, &mut b]);
    let here = || std::fs::read_dir(a.store.root().join("files")).unwrap().count();
    b.hub().wrote(HOST);
    a.look();
    a.hub().fetch_files(HOST);
    while here() < 8 {
        thread::sleep(Duration::from_millis(10));
    }
    list(&[&a], &[&a], 2);
    a.hub().look_at_lists();
    thread::sleep(Duration::from_millis(300));
    let then = here();
    assert!(then < 80, "{then}");
    thread::sleep(Duration::from_millis(600));
    assert_eq!(here(), then);
}

#[test]
fn many_visitors_at_once_take_no_server_out() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let addr = a.addr;
    let ask = move |path: &str| talk(addr, format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nCookie: a=b\r\nConnection: close\r\n\r\n").as_bytes());
    let slow = thread::spawn(move || ask("/slow"));
    let all: Vec<_> = (0..200).map(|n| thread::spawn(move || ask(&format!("/n/{n}")))).collect();
    let good = all.into_iter().map(|one| one.join().unwrap()).filter(|answer| answer.starts_with("HTTP/1.1 200")).count();
    assert_eq!(good, 200);
    assert!(slow.join().unwrap().starts_with("HTTP/1.1 200"), "the request of another visitor ends well");
    let status = a.hub().status();
    assert_eq!((status["peers"][0]["state"].as_str(), status["peers"][0]["failed"].as_u64()), (Some("up"), Some(0)), "{status}");
}

#[test]
fn files_that_the_app_wrote_or_took_away_on_one_server_follow_on_the_other() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS));
    start(&mut [&mut a, &mut b]);
    let post = |node: &Node, path: &str, body: &str| talk(node.addr, format!("POST {path} HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
    let files = |node: &Node| node.store.root().join("files").join("new.txt");
    let wait = |what: &dyn Fn() -> bool| (0..200).any(|_| what() || { thread::sleep(Duration::from_millis(50)); false });
    assert!(post(&b, "/write", "hello").starts_with("HTTP/1.1 200"));
    assert!(wait(&|| std::fs::read_to_string(files(&a)).is_ok_and(|text| text == "hello")), "{}", a.hub().status());
    assert!(wait(&|| !a.hub().report().sites[0].behind));
    // Changed on a now, then taken away there.
    assert!(post(&a, "/write", "again").starts_with("HTTP/1.1 200"));
    assert!(wait(&|| std::fs::read_to_string(files(&b)).is_ok_and(|text| text == "again")));
    assert!(wait(&|| !b.hub().report().sites[0].behind));
    assert!(post(&a, "/drop", "").starts_with("HTTP/1.1 200"));
    assert!(wait(&|| !files(&b).exists()), "{}", b.hub().status());
    // A server that is off the list brings nothing: its files stay where they are.
    list(&[&a], &[&a], 2);
    a.hub().look_at_lists();
    assert!(post(&b, "/write", "late").starts_with("HTTP/1.1 200"));
    thread::sleep(Duration::from_millis(500));
    assert!(!files(&a).exists());
}

#[test]
fn what_a_visitor_sends_never_takes_a_server_out() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let mut odd = format!("GET /x HTTP/1.1\r\nHost: {HOST}\r\nX-A: ").into_bytes();
    odd.extend_from_slice(&[0xFF; 6000]);
    odd.extend_from_slice(b"\r\n\r\n");
    for _ in 0..4 {
        assert!(talk(a.addr, &odd).starts_with("HTTP/1.1 200"));
    }
    for _ in 0..4 {
        assert!(get(&a, "/break").starts_with("HTTP/1.1 502"), "the app breaks off, the server does not");
    }
    assert!(a.hub().peers()[0].is_up() && !a.hub().peers()[0].is_doubtful());
    assert!(get(&a, "/x").starts_with("HTTP/1.1 200"));
}

#[test]
fn connections_that_say_nothing_keep_no_server_out() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let silent: Vec<TcpStream> = (0..60)
        .map(|_| {
            let mut stream = TcpStream::connect(b.peer_addr).unwrap();
            stream.write_all(b"GET /.well-known/azproxy-link/main HTTP/1.1\r\nHost: main\r\nUpgrade: azproxy-link-1\r\n\r\n").unwrap();
            stream
        })
        .collect();
    thread::sleep(Duration::from_millis(300));
    a.hub().peers()[0].cut();
    assert!(get(&a, "/x").starts_with("HTTP/1.1 200"), "a needs a new link, and gets one");
    drop(silent);
    // A network that is not here and one that is look the same to a caller who is no server of it.
    list(&[&b], &[&b], 2);
    b.hub().look_at_lists();
    let ask = |network: &str| talk(b.peer_addr, format!("GET /.well-known/azproxy-link/{network} HTTP/1.1\r\nHost: x\r\nUpgrade: azproxy-link-1\r\n\r\n").as_bytes());
    assert!(ask("main").starts_with("HTTP/1.1 403"));
    assert_eq!(ask("main"), ask("nope"));
}

#[test]
fn a_part_of_an_answer_is_kept_for_nobody() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let page = |node: &Node, path: &str| talk(node.addr, format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
    let kept = |node: &Node| node.sites.get(HOST).unwrap().app_cache.size().0;
    for node in [&a, &b] {
        for _ in 0..2 {
            let half = page(node, "/half");
            assert!(half.ends_with("\r\n\r\n0123456789") && !half.contains("\r\nAge: "), "{half}");
        }
        assert_eq!(kept(node), 0);
        page(node, "/page");
        assert_eq!(kept(node), 1, "a whole one is kept");
    }
}

#[test]
fn a_request_that_runs_on_a_server_that_leaves_ends_and_is_not_sent_there_again() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let addr = a.addr;
    let running = thread::spawn(move || talk(addr, format!("GET /slow HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes()));
    while b.seen().is_empty() {
        thread::sleep(Duration::from_millis(20));
    }
    let gone = Arc::clone(&a.hub().peers()[0]);
    list(&[&a], &[&a], 2);
    a.hub().look_at_lists();
    let answer = running.join().unwrap();
    assert!(answer.starts_with("HTTP/1.1 50"), "{answer}");
    assert_eq!(b.seen().len(), 1);
    assert!(gone.lease(a.hub().key(), true).unwrap_err().words().contains("no server of the network"));
}

#[test]
fn a_request_without_a_body_runs_only_when_the_one_who_asked_knows_that_it_may() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let request = raw::read_request(&mut std::io::Cursor::new(format!("POST /order HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 0\r\n\r\n")), 65536).unwrap();
    let visit = azrun::bridge::Visit { site: HOST, version: None, peer: a.addr.ip(), https: false, body_cap: 100, wait: Duration::from_secs(5), add_headers: &[], error_page: None };
    let text = super::pass::question(HOST, Some(1), &request, &visit, true);
    let peer = Arc::clone(&a.hub().peers()[0]);
    // The `go` arrives and the asker is cut off before it could say another word: it will ask elsewhere.
    let mut lease = peer.lease(a.hub().key(), true).unwrap();
    let channel = lease.channel().unwrap();
    channel.send(super::channel::Kind::Ask, text.as_bytes()).unwrap();
    assert_eq!(channel.receive(std::time::Instant::now() + Duration::from_secs(10)).unwrap().1, b"go");
    peer.cut();
    drop(lease);
    thread::sleep(Duration::from_millis(400));
    assert!(b.seen().is_empty(), "{:?}", b.seen());
    assert!(talk(a.addr, format!("POST /order HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 0\r\n\r\n").as_bytes()).starts_with("HTTP/1.1 200"));
    assert_eq!(b.seen().len(), 1);
}

/// Puts `node` into a second network with the same servers.
fn into_a_second_network(node: &Node) {
    let second = std::fs::read_to_string(dir_of(node).join("main.txt")).unwrap().replace("network main", "network test");
    std::fs::write(dir_of(node).join("test.txt"), second).unwrap();
    node.hub().look_at_lists();
}

#[test]
fn a_server_in_two_networks_gives_nothing_of_its_apps() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    assert!(get(&a, "/x").starts_with("HTTP/1.1 200"));
    into_a_second_network(&b);
    assert!(get(&a, "/x").starts_with("HTTP/1.1 503"), "b refuses, whatever a knew of it");
    a.look();
    assert!(get(&a, "/x").starts_with("HTTP/1.1 503"));
    assert!(b.hub().status()["problems"].to_string().contains("2 networks"));
    let (word, _) = a.hub().peers()[0].ask(a.hub().key(), &format!("secret {HOST} APP_SECRET"), 4096, Duration::from_secs(10)).unwrap();
    assert_eq!(word, "none");
}

#[test]
fn a_server_in_two_networks_takes_nothing_for_its_apps() {
    let dir = TempDir::new("peers");
    let folder = |made: u64| format!("{UPLOADS},{{\"name\":\"db\",\"exclusive\":true,\"made\":{made}}}");
    // x has a copy of the database that is younger than the one on q, so in one network q would run the app for it.
    let (mut x, mut q) = (node(&dir, "x", true, &folder(20)), node(&dir, "q", true, &folder(10)));
    set_by_a_person(&q, "APP_SECRET", "of the test network");
    start(&mut [&mut x, &mut q]);
    assert!(get(&x, "/x").ends_with("q 0"));
    into_a_second_network(&x);
    assert!(get(&x, "/x").ends_with("x 0"), "it runs its app by itself");
    assert!(x.hub().runs_jobs(HOST) && x.hub().waits_for_database(HOST).is_none());
    let write = |node: &Node, body: &str| talk(node.addr, format!("POST /write HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
    assert!(write(&x, "mine").starts_with("HTTP/1.1 200"));
    thread::sleep(Duration::from_millis(20));
    assert!(write(&q, "of the test network").starts_with("HTTP/1.1 200"));
    x.look();
    x.hub().fetch_files(HOST);
    x.hub().fetch_files_now(HOST);
    thread::sleep(Duration::from_millis(400));
    assert_eq!(std::fs::read_to_string(x.store.root().join("files/new.txt")).unwrap(), "mine");
    assert_eq!(x.hub().missing_secret(HOST, "APP_SECRET"), Missing::Make);
    assert!(x.hub().partners().is_empty() && x.hub().peers().len() == 1);
}

fn dir_of(node: &Node) -> std::path::PathBuf {
    dir(node.store.root())
}

#[test]
fn a_secret_is_made_by_one_server_while_the_other_waits() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let said = [a.hub().missing_secret(HOST, "APP_SECRET"), b.hub().missing_secret(HOST, "APP_SECRET")];
    assert!(said == [Missing::Make, Missing::Wait] || said == [Missing::Wait, Missing::Make], "{said:?}");
}

#[test]
fn while_a_new_version_goes_round_every_server_answers() {
    let dir = TempDir::new("peers");
    let (mut a, mut b, mut c) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""), node(&dir, "c", false, ""));
    start(&mut [&mut a, &mut b, &mut c]);
    assert!(get(&c, "/x").starts_with("HTTP/1.1 200"));
    // c has version 1 and heard of version 1 on the others a moment ago. One of them moves on, then the other.
    goes_live_with_two(&a);
    for _ in 0..6 {
        assert!(get(&c, "/x").starts_with("HTTP/1.1 200"));
    }
    goes_live_with_two(&b);
    for _ in 0..6 {
        assert!(get(&c, "/x").starts_with("HTTP/1.1 200"), "nobody has version 1 any more: the live one answers");
    }
    c.look();
    assert!(get(&c, "/x").starts_with("HTTP/1.1 200"));
    assert!(get(&c, "/xmlrpc.php").starts_with("HTTP/1.1 403"));
}
