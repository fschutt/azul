//! Two or three proxies in one process, each with a fake runner, on ports of the loopback address.

use std::{
    convert::Infallible,
    io::{BufReader, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    os::{
        fd::OwnedFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, LazyLock, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::perm;
use azlin_mesh::{
    kept::{Held, Kept},
    list::{List, Server as Listed},
    peer::{Failed, MOST_OPENING},
    record::Kind,
    standing::DOWN_AFTER,
    Member as InList, NetworkKind,
};
use azlin_sdt::BridgeKey;
use azrun::http as raw;
use azul_crypto::{
    rng::OsRng,
    sig::{SigningKeys, VerifyKeys},
};
use azul_storage::testing::TempDir;

use super::{
    changes::{Holds, Of},
    hub::Hub,
    peer::lock,
    seat::{self, Place, Said, Seat},
    secrets::{Missing, Secret},
    told::Pages,
};
use crate::{
    clock::Clock,
    config::NetworkPages,
    fixtures::{container_with, keyset, open, HOST, PROGRAM, SITE},
    limits::Limits,
    netsite::{self, NetworkSite},
    plan::Mode as Shows,
    rollout::{Picture, Preview},
    server::{Mode, Server, Shared, Stop},
    serverlist::{self, dir, Member, Origin, Taken},
    site::Site,
    sites::Sites,
    store::Store,
    tls::Certificates,
};

static FILE_NUMBERS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(super) const NOW: u64 = 1_800_000_000;
const CACHE: &str = "\n[app_cache]\nttl = \"60s\"\n";

/// The owner of all networks of these tests: his keys.
static OWNER: LazyLock<(VerifyKeys, SigningKeys)> = LazyLock::new(|| crate::records::generate_control_key(&mut OsRng).unwrap());

pub(super) fn owner() -> &'static SigningKeys {
    &OWNER.1
}

pub(super) fn clock() -> Clock {
    Arc::new(|| NOW)
}

/// Waits until `is_so`, and fails when it is not so after `most`.
pub(super) fn soon(most: Duration, what: &str, mut is_so: impl FnMut() -> bool) {
    let end = Instant::now() + most;
    while !is_so() {
        assert!(Instant::now() < end, "not after {} seconds: {what}", most.as_secs());
        thread::sleep(Duration::from_millis(10));
    }
}

/// The runner of a node: what it says of its state, what it does with a visitor, and what it was asked. It listens until it is dropped.
pub(super) struct FakeRunner {
    pub(super) seen: Arc<Mutex<Vec<String>>>,
    /// `ready`, `starting` or `failed`: the state of version 1.
    word: Arc<Mutex<String>>,
    /// The version that is live, 0 for none; version 1 stays as `word` says beside another one.
    live: Arc<Mutex<u64>>,
    /// Whether a visitor is refused though the state says ready.
    refuses: Arc<Mutex<bool>>,
    /// The folders of the live version, as the state names them.
    folders: Arc<Mutex<String>>,
    /// Set when it ends, and its listener, which waits for the next call until it is shut down.
    is_over: Arc<AtomicBool>,
    listens: UnixStream,
}

impl Drop for FakeRunner {
    fn drop(&mut self) {
        self.is_over.store(true, Ordering::SeqCst);
        // drop: a listener that has ended needs no end
        drop(self.listens.shutdown(Shutdown::Both));
    }
}

fn fake_runner(name: &str, socket: &Path) -> FakeRunner {
    let files = socket.with_file_name("files");
    std::fs::create_dir_all(&files).unwrap();
    let listener = UnixListener::bind(socket).unwrap();
    // The same socket under another type, which can be shut down: that ends the wait in `accept` also when a test has taken the file of the socket away.
    let listens = UnixStream::from(OwnedFd::from(listener.try_clone().unwrap()));
    let fake = FakeRunner { seen: Arc::default(), word: Arc::new(Mutex::new("ready".to_string())), live: Arc::new(Mutex::new(1)), refuses: Arc::default(), folders: Arc::default(), is_over: Arc::default(), listens };
    let is_over = Arc::clone(&fake.is_over);
    let (live, folders) = (Arc::clone(&fake.live), Arc::clone(&fake.folders));
    let (seen, word, refuses, name) = (Arc::clone(&fake.seen), Arc::clone(&fake.word), Arc::clone(&fake.refuses), name.to_string());
    let count = Arc::new(AtomicUsize::new(0));
    thread::spawn(move || {
        for stream in listener.incoming() {
            if is_over.load(Ordering::SeqCst) {
                return;
            }
            let Ok(mut stream) = stream else { continue };
            let (seen, word, refuses, name, count, files) = (Arc::clone(&seen), Arc::clone(&word), Arc::clone(&refuses), name.clone(), Arc::clone(&count), files.clone());
            let (live, folders) = (Arc::clone(&live), Arc::clone(&folders));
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
                    if word == "just started" {
                        // Nothing was announced to it yet.
                        let _ = raw::write_answer(&mut stream, 200, &[], b"{\"version\":\"0.1.0\",\"walls\":\"files\",\"memory_cap\":\"in-force\",\"sites\":{}}");
                        return;
                    }
                    let number = *live.lock().unwrap();
                    let live = if word == "ready" && number > 0 { number.to_string() } else { "null".to_string() };
                    let other = if number <= 1 { String::new() } else { format!(",{{\"version\":{number},\"state\":\"ready\"}}") };
                    let folders = folders.lock().unwrap().clone();
                    let json = format!("{{\"version\":\"0.1.0\",\"walls\":\"files\",\"memory_cap\":\"in-force\",\"sites\":{{\"{HOST}\":{{\"live\":{live},\"versions\":[{{\"version\":1,\"state\":\"{word}\"}}{other}],\"folders\":[{folders}],\"gate\":{{\"places\":2,\"free\":2,\"waiting\":0}}}}}}}}");
                    let _ = raw::write_answer(&mut stream, 200, &[], json.as_bytes());
                    return;
                }
                if request.target.starts_with("/v1/has-files") {
                    let has = request.query_value("folder") == Some("uploads") && azrun::mounts::has_files(&files, 100).unwrap();
                    let _ = raw::write_answer(&mut stream, 200, &[], format!("{{\"files\":{has}}}").as_bytes());
                    return;
                }
                if azrun::files::is_call(request.path()) {
                    let folder = azrun::files::Folder { path: files.clone(), old: files.with_file_name("old"), notes: azrun::notes::Notes::of(files.parent().unwrap(), HOST, "uploads"), keep_free: 0 };
                    if let Err(error) = azrun::files::answer_for(&folder, &request, &mut std::io::Cursor::new(body), &mut stream, &FILE_NUMBERS) {
                        let _ = raw::write_answer(&mut stream, error.status, &[], format!("{{\"error\":\"{}\"}}", error.text).as_bytes());
                    }
                    return;
                }
                if request.target.starts_with("/v1/") {
                    seen.lock().unwrap().push(format!("{} {}", request.target, String::from_utf8_lossy(&body)));
                    let _ = raw::write_answer(&mut stream, 200, &[], b"{}");
                    return;
                }
                if *refuses.lock().unwrap() {
                    if request.header(azrun::bridge::PATIENT).is_some() {
                        seen.lock().unwrap().push(format!("{} would wait", request.target));
                    }
                    let _ = raw::write_answer(&mut stream, 503, &[("X-Azrun-Refusal", "starting".to_string()), ("Retry-After", "5".to_string())], b"the app is starting\n");
                    return;
                }
                // An app that keeps what it is sent, and takes it away again.
                if let Some(path) = request.path().strip_prefix("/up/") {
                    let file = files.join(path);
                    if request.method == "DELETE" {
                        std::fs::remove_file(file).unwrap();
                    } else {
                        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                        std::fs::write(file, &body).unwrap();
                    }
                    let _ = raw::write_answer(&mut stream, 200, &[], b"done");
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

pub(super) struct Node {
    pub(super) store: Store,
    key: BridgeKey,
    pub(super) sites: Arc<Sites>,
    pub(super) hub: Option<Arc<Hub>>,
    /// Where visitors ask, and where the other servers do.
    pub(super) addr: SocketAddr,
    pub(super) peer_addr: SocketAddr,
    stops: Vec<Stop>,
    pub(super) runner: Option<FakeRunner>,
}

impl Node {
    pub(super) fn hub(&self) -> &Arc<Hub> {
        self.hub.as_ref().unwrap()
    }

    fn seen(&self) -> Vec<String> {
        self.runner.as_ref().unwrap().seen.lock().unwrap().clone()
    }

    /// azproxy starts on this server: it has read its list, and has asked nobody and lets nobody in yet.
    pub(super) fn wakes(&mut self, pages: NetworkPages) {
        let hub = Arc::new(Hub::new(&crate::store::rooms::NetworkRoom::of_test(&self.store), &self.sites, &clock(), pages).unwrap());
        // Its sites and listeners keep the first hub that they are given.
        self.sites.set_hub(Arc::clone(&hub));
        if let Some(before) = self.hub.replace(hub) {
            before.end();
        }
    }

    /// Looks at the lists, the runner and the others, as the threads of the server do.
    pub(super) fn look(&self) {
        let hub = self.hub();
        drop(hub.look_at_lists());
        // Only a server that got into a network since the last look has something to begin.
        hub.begin();
        for peer in hub.peers() {
            hub.look_at(&peer);
        }
        hub.look_at_runner();
        hub.settle_seats();
    }

    /// One look of the loop of the site at its app; returns what the runner was asked to do.
    fn sync(&self) -> Vec<String> {
        let shared = self.sites.get(HOST).unwrap();
        shared.set_hub(Arc::clone(self.hub()));
        let before = self.seen().len();
        crate::app::sync(&self.store.site(HOST).unwrap(), &shared, NOW, &mut String::new(), &mut |_| {});
        self.seen().split_off(before)
    }

    fn id(&self) -> String {
        self.hub().own().to_string()
    }

    /// The server stops: nobody answers here any more, and its links end in both directions.
    pub(super) fn goes_down(&self) {
        self.stops.iter().for_each(Stop::stop);
        // The threads that answer the others hold the sites, and with them the hub: it would live on for as long as another server keeps a link.
        self.hub.iter().chain(self.sites.hub()).for_each(|hub| hub.end());
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.goes_down();
    }
}

/// The mounts of an app that keeps files, and of one that has a database in a file only.
pub(super) const UPLOADS: &str = "\n[[run.mount]]\nguest = \"/data/uploads\"\npersist = \"uploads\"\nquota_mb = 10\n\n[[run.mount]]\nguest = \"/data/cache\"\npersist = \"cache\"\nquota_mb = 10\npreview = \"empty\"\n";
pub(super) const EVERYWHERE: &str = "\n[[run.mount]]\nguest = \"/data/uploads\"\npersist = \"uploads\"\nquota_mb = 10\non_every_server = true\n\n[[run.mount]]\nguest = \"/data/cache\"\npersist = \"cache\"\nquota_mb = 10\npreview = \"empty\"\n";
const DATABASE: &str = "\n[[run.mount]]\nguest = \"/data/db\"\npersist = \"db\"\nquota_mb = 10\nexclusive = true\n";

fn site_text(mounts: &str) -> String {
    format!(
        "format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"App\"\nhosts = [\"{HOST}\"]\nkind = \"wasix\"\n\n[routes]\ndeny = [\"/xmlrpc.php\"]\n\n[[routes.static]]\nprefix = \"/static/\"\nfrom = \"tree\"\n\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\"]\nsecrets = [\"APP_SECRET\", \"MAIL_PASSWORD\"]\n\n[run.env]\nAPP_SECRET = \"${{secret:APP_SECRET}}\"\nMAIL_PASSWORD = \"${{secret:MAIL_PASSWORD}}\"\n\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n{mounts}{CACHE}",
        "f2".repeat(32)
    )
}

/// A server that trusts the owner and is in no network, with one site. azproxy has not started on it.
pub(super) fn node(dir: &TempDir, name: &str, runner: bool, mounts: &str) -> Node {
    let store = Store::new(dir.path().join(name));
    store.ensure().unwrap();
    let key = BridgeKey::generate(azlin_sdt::Suite::DEFAULT, &mut OsRng).unwrap();
    perm::write_file(&store.bridge_key_file(), key.to_text().as_bytes(), 0o600, true).unwrap();
    let _trusted = crate::control::trust(&store, &crate::records::public_text(&OWNER.0), false).unwrap();
    let text = site_text(mounts);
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
    let fake = runner.then(|| fake_runner(name, &socket));
    let sites = Arc::new(Sites::with_runner(crate::fixtures::runner_link(socket)));
    sites.add(HOST, Arc::new(Shared::new(Some(Site::load(&folder).unwrap()))));
    let clock = clock();
    let certificates = Arc::new(Certificates::new());
    let plain = Server::bind("127.0.0.1", 0, Arc::clone(&sites), Limits::default(), Arc::clone(&clock)).unwrap();
    let redirect = Server::bind_mode("127.0.0.1", 0, Mode::Redirect { https_port: 443, certificates, acme: None }, Arc::clone(&sites), Limits::default(), Arc::clone(&clock)).unwrap();
    let (addr, peer_addr, stops) = (plain.addr(), redirect.addr(), vec![plain.stop_handle(), redirect.stop_handle()]);
    thread::spawn(move || plain.run());
    thread::spawn(move || redirect.run());
    Node { store, key, sites, hub: None, addr, peer_addr, stops, runner: fake }
}

/// `node` shows version 2 of the site, as after a deploy there; its runner still answers with version 1.
fn shows_two(node: &Node) {
    let keys = keyset();
    let (bytes, _) = container_with(&keys, &site_text(""), SITE, 2, &[("index.php", b"<?php // two"), ("static/a.css", b"body{}")]);
    let folder = node.store.site(HOST).unwrap().versions_dir().join("2-test");
    crate::fixtures::decode(&open(bytes, &keys), &folder).unwrap();
    node.sites.get(HOST).unwrap().set(Site::load(&folder).unwrap());
    node.hub().look_at_runner();
}

/// Version 2 is ready and live in the runner of `node`, which has version 1 for a while still.
fn runs_two(node: &Node) {
    *node.runner.as_ref().unwrap().live.lock().unwrap() = 2;
    node.hub().look_at_runner();
}

/// The entry of `node` in a list, with the key for its links that it has now.
fn entry_of(node: &Node) -> Listed {
    let name = node.store.root().file_name().unwrap().to_string_lossy().to_string();
    let id = crate::records::fingerprint(&node.key.announced_public().unwrap());
    Member { name, id, link: crate::fixtures::link_of(&node.store), addresses: vec![node.peer_addr.ip()], place: None, port: Some(node.peer_addr.port()) }.server()
}

/// The owner makes `members` the servers of the network `main`, and gives the new list to `nodes`; whoever is not among them holds the one before.
pub(super) fn list(nodes: &[&Node], members: &[&Node]) {
    list_of("main", nodes, members);
}

/// [`list`] for another network. The site [`HOST`] is one of it: the owner says so to each server that is in it.
pub(super) fn list_of(network: &str, nodes: &[&Node], members: &[&Node]) {
    let origin = servers_of("owner", network, nodes, members);
    nodes.iter().filter(|node| members.iter().any(|member| std::ptr::eq(*member, **node))).for_each(|node| on_network(node, network, origin));
}

/// The owner puts the site [`HOST`] on the network `network`, and tells it to `node`.
pub(super) fn on_network(node: &Node, network: &str, origin: Origin) {
    // A store of these tests is one folder for all of its networks: a text for the next one has to be a later one.
    let before = std::fs::read_to_string(netsite::dir(&node.store).join(format!("{HOST}.txt"))).ok();
    let issued = before.and_then(|text| text.lines().find_map(|line| line.strip_prefix("issued ")?.parse::<u64>().ok())).map_or(NOW, |issued| issued + 1);
    let site = NetworkSite { network: network.to_string(), origin, list: 1, host: HOST.to_string(), publisher: [3; 32], mode: Shows::Auto, closed: false, approval: None, start: None, gone: false, issued };
    let _taken = netsite::accept(&node.store, &netsite::sign(&site, owner(), NOW, &mut OsRng).unwrap(), NOW).unwrap();
}

/// The owner makes `members` the servers of `network`, says nothing about a site, and gives the id of the network. His computer is the folder `computer` beside the ones of the
/// servers: each list there is made from the one before it, so it names for ever who was taken out. With another computer it is another network of the same name.
pub(super) fn servers_of(computer: &str, network: &str, nodes: &[&Node], members: &[&Node]) -> Origin {
    let folder = nodes[0].store.root().parent().unwrap().join(computer);
    perm::make_private_dir(&folder).unwrap();
    let kept = Kept::new(&folder.join(format!("{network}.txt")), NetworkKind::Proxy, network, OWNER.0.clone());
    let mut servers: Vec<Listed> = members.iter().map(|node| entry_of(node)).collect();
    servers.sort_by(|a, b| a.name.cmp(&b.name));
    let change = |list: &mut List| {
        list.servers.clone_from(&servers);
        Ok::<(), Infallible>(())
    };
    let changed = match kept.held() {
        Held::NoFile => kept.found(owner(), NOW, &mut OsRng, change),
        Held::List(_) | Held::NotStored(..) | Held::Before(..) | Held::NotRead(_) | Held::FoundedAgain => kept.change(owner(), NOW, &mut OsRng, change),
    };
    let known = changed.unwrap().known;
    let text = known.text();
    for node in nodes {
        let taken = serverlist::accept(&node.store, &text).unwrap();
        let is_member = members.iter().any(|member| std::ptr::eq(*member, *node));
        assert_eq!(matches!(taken, Taken::Out { .. }), !is_member, "{taken:?}");
    }
    known.list().origin
}

/// The owner takes `node` out of the network, in which `others` stay. Only `node` hears of it now: the others hold the list of before.
pub(super) fn goes_out(node: &Node, others: &[&Node]) {
    list(&[node], others);
    assert_eq!(node.hub().look_at_lists(), None);
    assert!(node.hub().joined().is_none() && node.hub().peers().is_empty());
}

/// The owner puts `node`, which was out, into the network again: `all` are its servers then, and all hear of it. The list names the old key of its links as removed
/// for ever, so it comes with a new one, as with `azproxy network add`.
pub(super) fn comes_back(node: &Node, all: &[&Node]) {
    node.store.new_link_key().unwrap();
    list(all, all);
    all.iter().for_each(|node| assert_eq!(node.hub().look_at_lists(), None));
    all.iter().for_each(|node| node.hub().begin());
    assert_eq!(node.hub().peers().len(), all.len() - 1);
}

/// The nodes in one network, each with its hub, after the first looks. Each makes its pages itself.
pub(super) fn start(nodes: &mut [&mut Node]) {
    start_as(nodes, &[NetworkPages::Own; 4]);
}

/// [`start`] with the setting of each node.
fn start_as(nodes: &mut [&mut Node], pages: &[NetworkPages]) {
    {
        let all: Vec<&Node> = nodes.iter().map(|node| &**node).collect();
        list(&all, &all);
    }
    nodes.iter_mut().zip(pages).for_each(|(node, pages)| node.wakes(*pages));
    nodes.iter().for_each(|node| node.hub().begin());
    look_around(&nodes.iter().map(|node| &**node).collect::<Vec<_>>());
}

/// As many looks as it takes until every server knows what the others know.
pub(super) fn look_around(nodes: &[&Node]) {
    for _ in 0..4 {
        nodes.iter().for_each(|node| node.look());
    }
}

/// azproxy starts a second time on the server of `node`, beside the one whose hub the listeners have: it knows nothing but what is written down there.
fn again(node: &Node) -> Arc<Hub> {
    Arc::new(Hub::new(&crate::store::rooms::NetworkRoom::of_test(&node.store), &node.sites, &clock(), NetworkPages::Own).unwrap())
}

pub(super) fn talk(addr: SocketAddr, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream.write_all(request).unwrap();
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).to_string()
}

pub(super) fn get(node: &Node, path: &str) -> String {
    talk(node.addr, format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nCookie: login=me\r\nX-Azproxy-Trust: yes\r\nX-Forwarded-For: 6.6.6.6\r\nConnection: close\r\n\r\n").as_bytes())
}

#[test]
fn a_server_without_a_runner_has_the_other_one_answer_and_the_visitor_sees_no_difference() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let page = get(&a, "/hello?x=1");
    assert!(page.starts_with("HTTP/1.1 200 OK\r\n") && page.ends_with("b 0"), "{page}");
    assert_eq!(b.seen(), ["GET /hello?x=1 for=0.0.0.0 proto=http body=0 cookie=login=me forged=-"]);
    let moved = get(&a, "/moved");
    assert!(moved.starts_with("HTTP/1.1 302") && moved.contains("Location: /there\r\n") && moved.contains("Set-Cookie: a=1\r\n") && moved.contains("Set-Cookie: b=2\r\n"), "{moved}");
    let big = get(&a, "/big");
    assert_eq!(big.split_once("\r\n\r\n").unwrap().1.len(), 300_000);
    // The last word of b was that the app starts. It is ready since, and a has not heard so.
    *b.runner.as_ref().unwrap().word.lock().unwrap() = "starting".to_string();
    look_around(&[&a, &b]);
    *b.runner.as_ref().unwrap().word.lock().unwrap() = "ready".to_string();
    b.look();
    assert!(get(&a, "/late").starts_with("HTTP/1.1 200"));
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
    // A visitor has his answer a moment before its link waits for the next question, so the next one may open another. One link for each request would be 60.
    assert!(status["peers"][0]["links_opened"].as_u64().unwrap() <= 6, "{status}");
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
    // Only the last one that was asked was told that the request may wait for the app: with another server left, waiting costs the visitor time.
    let waits = |node: &Node| node.seen().iter().filter(|line| line.ends_with("would wait")).count();
    assert_eq!((waits(&a), waits(&b)), (1, 0), "{:?} {:?}", a.seen(), b.seen());
}

/// PHP keeps its sessions in files on the server that ran it: on another one the visitor would be signed out, with an empty cart.
#[test]
fn a_visitor_who_signed_in_on_one_server_is_answered_there_whichever_he_reaches() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    assert_eq!((a.hub().place(HOST), b.hub().place(HOST)), (Place::Any, Place::Any));
    let signed_in = get(&a, "/moved");
    let mark = signed_in.split("Set-Cookie: azp-at=").nth(1).and_then(|rest| rest.split(';').next()).unwrap_or_else(|| panic!("{signed_in}")).to_string();
    let comes = |node: &Node| talk(node.addr, format!("GET /cart HTTP/1.1\r\nHost: {HOST}\r\nCookie: a=1; azp-at={mark}\r\nConnection: close\r\n\r\n").as_bytes());
    let cart = comes(&b);
    assert!(cart.contains("\r\n\r\na ") && !cart.contains("azp-at"), "{cart}");
    assert!(comes(&a).contains("\r\n\r\na "));
    assert!(get(&b, "/cart").contains("\r\n\r\nb "), "whom no app knows stays where he is");
    // Its server cannot: the site still answers.
    *a.runner.as_ref().unwrap().refuses.lock().unwrap() = true;
    assert!(comes(&b).contains("\r\n\r\nb "));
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
fn a_write_on_one_server_marks_the_kept_pages_of_all_before_the_visitor_has_the_answer() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let page = |node: &Node| talk(node.addr, format!("GET /page HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
    let kept = |node: &Node| node.sites.get(HOST).unwrap().kept.size().0;
    // The pages that are to be made again.
    let old = |node: &Node| node.sites.get(HOST).unwrap().kept.due(NOW, u64::MAX / 4, 9).len();
    for node in [&a, &b] {
        assert!(page(node).starts_with("HTTP/1.1 200") && page(node).starts_with("HTTP/1.1 200"));
    }
    assert_eq!((kept(&a), kept(&b), a.seen().len(), b.seen().len()), (1, 1, 1, 1));
    b.look();
    assert_eq!((old(&a), old(&b)), (0, 0), "nothing was written");
    let post = format!("POST /save HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 2\r\n\r\nhi");
    let mut stream = TcpStream::connect(a.addr).unwrap();
    stream.write_all(post.as_bytes()).unwrap();
    let mut first = [0u8; 12];
    stream.read_exact(&mut first).unwrap();
    assert_eq!((old(&a), old(&b)), (1, 1), "at the first byte of the answer");
    assert!(page(&b).starts_with("HTTP/1.1 200"), "and the old one is there meanwhile");
}

/// What wp-cron writes: no request says that something changed.
#[test]
fn what_an_app_writes_while_it_answers_nobody_makes_the_pages_old_on_every_server() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let old = |node: &Node| node.sites.get(HOST).unwrap().kept.due(NOW, u64::MAX / 4, 9).len();
    for node in [&a, &b] {
        talk(node.addr, format!("GET /page HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
    }
    let ran = |sql: &str| {
        a.hub().app_ran(HOST, sql);
        a.look();
        a.hub().tell_of_writes();
        (old(&a), old(&b))
    };
    assert_eq!(ran("SELECT * FROM wp_posts"), (0, 0));
    assert_eq!(ran("UPDATE wp_options SET option_value = '1' WHERE option_name = '_transient_doing_cron'"), (0, 0), "no page shows that");
    let request = a.hub().running(HOST);
    assert_eq!(ran("UPDATE wp_postmeta SET meta_value = meta_value + 1 WHERE meta_key = 'views'"), (0, 0), "a plugin that counts views would make every page old for ever");
    drop(request);
    assert_eq!(ran("UPDATE wp_posts SET post_status = 'publish' WHERE ID = 7"), (1, 1), "a post whose time has come");
}

#[test]
fn a_word_about_a_write_that_did_not_arrive_is_made_up_for_by_the_next_look() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    talk(b.addr, format!("GET /page HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
    let old = || b.sites.get(HOST).unwrap().kept.due(NOW, u64::MAX / 4, 9).len();
    // a cannot reach b with its word: the links are cut and the address says nothing for it.
    let other = Arc::clone(&a.hub().peers()[0]);
    for _ in 0..DOWN_AFTER {
        a.hub().note(&other, Err(Failed::NoAddress));
    }
    a.hub().wrote(HOST);
    assert_eq!(old(), 0);
    b.look();
    assert_eq!(old(), 1);
}

/// What a visitor without a name gets, and one whom the app may know.
fn page_of(node: &Node, cookie: &str) -> String {
    let more = if cookie.is_empty() { String::new() } else { format!("Cookie: {cookie}\r\n") };
    let answer = talk(node.addr, format!("GET /page HTTP/1.1\r\nHost: {HOST}\r\n{more}Connection: close\r\n\r\n").as_bytes());
    answer.split("\r\n\r\n").nth(1).unwrap_or_default().to_string()
}

#[test]
fn a_page_is_made_once_and_the_other_servers_have_it_from_the_one_that_made_it() {
    let dir = TempDir::new("peers");
    let (mut a, mut b, mut c) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""), node(&dir, "c", true, ""));
    start_as(&mut [&mut a, &mut b, &mut c], &[NetworkPages::Shared; 3]);
    let made = |nodes: [&Node; 3]| nodes.map(|node| node.seen().iter().filter(|line| line.starts_with("GET /page")).count()).iter().sum::<usize>();
    // The first one for this page makes it, wherever it is asked for afterwards.
    let ids = [a.id(), b.id(), c.id()];
    let first = crate::orderer::ranked(&ids, &format!("{HOST} /page"))[0].to_string();
    let mut nodes = [&a, &b, &c];
    nodes.sort_by_key(|node| node.id() != first);
    let page = page_of(nodes[0], "");
    assert!(nodes.iter().all(|node| page_of(node, "") == page), "{page}");
    assert_eq!(made([&a, &b, &c]), 1);
    // Whoever has written, or has signed in, is answered by the app: no page of another server, and none that is kept.
    for cookie in [&format!("{}=1", crate::app::FRESH_COOKIE), "login=me"] {
        assert_ne!(page_of(nodes[1], cookie), page, "{cookie}");
    }
    assert_eq!(made([&a, &b, &c]), 3);
}

#[test]
fn while_a_server_is_silent_no_page_comes_from_another_one() {
    let dir = TempDir::new("peers");
    let (mut a, mut b, mut c) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""), node(&dir, "c", true, ""));
    start_as(&mut [&mut a, &mut b, &mut c], &[NetworkPages::Shared; 3]);
    c.goes_down();
    b.hub().note(b.hub().peers().iter().find(|peer| peer.id == c.id()).unwrap(), Err(Failed::NoAddress));
    page_of(&a, "");
    page_of(&b, "");
    assert_eq!((a.seen().len(), b.seen().len()), (1, 1), "nobody knows what c wrote meanwhile");
}

#[test]
fn what_a_server_missed_is_asked_for_and_touches_only_the_site_that_it_is_about() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start_as(&mut [&mut a, &mut b], &[NetworkPages::Shared; 2]);
    let old = |node: &Node| node.sites.get(HOST).unwrap().kept.due(NOW, u64::MAX / 4, 9).len();
    page_of(&b, "");
    // Another site is written to while b cannot be told: the page of this one stays.
    let to_b = Arc::clone(&a.hub().peers()[0]);
    (0..DOWN_AFTER).for_each(|_| a.hub().note(&to_b, Err(Failed::NoAddress)));
    a.hub().wrote("other.example.org");
    b.look();
    assert_eq!(old(&b), 0);
    assert!(!b.hub().of_changes(|changes| changes.numbers().has_gaps()));
    a.hub().wrote(HOST);
    b.look();
    assert_eq!(old(&b), 1);
}

fn old_pages(node: &Node) -> usize {
    node.sites.get(HOST).unwrap().kept.due(NOW, u64::MAX / 4, 9).len()
}

#[test]
fn a_write_makes_the_pages_of_all_old_before_its_visitor_has_the_answer_with_numbers_too() {
    let dir = TempDir::new("peers");
    let (mut a, mut b, mut c) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""), node(&dir, "c", true, ""));
    start_as(&mut [&mut a, &mut b, &mut c], &[NetworkPages::Shared; 3]);
    for node in [&a, &b, &c] {
        page_of(node, "");
    }
    assert_eq!([&a, &b, &c].map(old_pages), [0, 0, 0]);
    let answer = talk(b.addr, format!("POST /save HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi").as_bytes());
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert_eq!([&a, &b, &c].map(old_pages), [1, 1, 1]);
}

/// The owner asked one server for new pages, or its app has another database: no request says so.
#[test]
fn what_only_one_server_knows_makes_the_pages_of_all_old() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start_as(&mut [&mut a, &mut b], &[NetworkPages::Shared; 2]);
    page_of(&a, "");
    page_of(&b, "");
    // The site has the hub of its server, as `serve` gives it when it opens a site.
    b.sites.get(HOST).unwrap().set_hub(Arc::clone(b.hub()));
    let before = b.hub().seen();
    let holds = || b.hub().of_changes(|changes| changes.judge(&before, HOST, Of::Page("/page")));
    assert_eq!(holds(), Holds::Yes);
    b.sites.get(HOST).unwrap().everything_changed(|| {
        assert_eq!((holds(), old_pages(&a)), (Holds::No, 0), "no page of a is taken from now on, and a hears of it when b is ready to make pages");
    });
    assert_eq!(old_pages(&a), 1);
}

/// It is told by numbers, so nothing was said to it about tables: were it started again with a version that knows no numbers, it would keep old answers.
#[test]
fn a_server_that_missed_a_word_by_numbers_stays_among_the_ones_that_did() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start_as(&mut [&mut a, &mut b], &[NetworkPages::Shared; 2]);
    lock(&a.hub().told.missed).insert(b.id().to_string());
    a.hub().tell_of_changes(Pages::AsTheyWere);
    assert!(lock(&a.hub().told.missed).contains(b.id().as_str()));
}

/// One server after the other gets the setting, so for a while a network has both kinds. A word that is lost is made up for by the next look.
#[test]
fn a_server_that_shares_its_pages_and_one_that_does_not_hear_each_other() {
    let both = [[NetworkPages::Shared, NetworkPages::Own], [NetworkPages::Own, NetworkPages::Shared]];
    for (pages, is_lost) in both.into_iter().flat_map(|pages| [(pages, false), (pages, true)]) {
        let dir = TempDir::new("peers");
        let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
        start_as(&mut [&mut a, &mut b], &pages);
        page_of(&a, "");
        page_of(&b, "");
        assert_eq!((a.seen().len(), b.seen().len()), (1, 1), "no page goes from one to the other");
        if is_lost {
            let to_b = Arc::clone(&a.hub().peers()[0]);
            (0..DOWN_AFTER).for_each(|_| a.hub().note(&to_b, Err(Failed::NoAddress)));
        }
        a.hub().wrote(HOST);
        if is_lost {
            assert_eq!(old_pages(&b), 0);
            b.look();
        }
        assert_eq!((old_pages(&a), old_pages(&b)), (1, 1), "{pages:?}, the word is lost: {is_lost}");
    }
}

#[test]
fn a_server_that_was_taken_off_the_list_gives_no_page_and_gets_none() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start_as(&mut [&mut a, &mut b], &[NetworkPages::Shared; 2]);
    page_of(&a, "");
    page_of(&b, "");
    // a has the new list, b does not know of it yet.
    let to_a = Arc::clone(&b.hub().peers()[0]);
    list(&[&a], &[&a]);
    drop(a.hub().look_at_lists());
    let site = a.sites.get(HOST).unwrap().get().unwrap();
    let question = format!("page {HOST} {} has plain 0 computer \n/page", azlin_sdt::text::hex(&site.root));
    assert!(to_a.ask(&question, 1 << 20, Duration::from_secs(5)).is_err());
    assert!(a.hub().peers().is_empty());
    assert_eq!(old_pages(&a), 1, "a page may be one that came from the server that left");
}

#[test]
fn a_server_that_makes_its_pages_itself_says_nothing_of_numbers_and_gives_no_page() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    page_of(&a, "");
    assert!(!a.hub().report().to_text().contains("\nchanges "));
    let site = a.sites.get(HOST).unwrap().get().unwrap();
    let question = format!("page {HOST} {} has plain 0 computer \n/page", azlin_sdt::text::hex(&site.root));
    let to_a = Arc::clone(&b.hub().peers()[0]);
    let (said, body) = to_a.ask(&question, 1 << 20, Duration::from_secs(5)).unwrap();
    assert_eq!((said.as_str(), body.len()), ("not-allowed", 0));
    assert_eq!(a.hub().status()["network_pages"], "own");
}

#[test]
fn a_server_that_is_taken_off_the_list_is_cut_off() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    assert!(get(&a, "/x").starts_with("HTTP/1.1 200"));
    // Only b has the new list: the link that is open is good for nothing more, and a new one is refused.
    list(&[&b], &[&b]);
    drop(b.hub().look_at_lists());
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

/// Puts a file of the app on `node`.
pub(super) fn has_a_file(node: &Node) {
    std::fs::write(node.store.root().join("files/a.png"), "x").unwrap();
}

/// The seat that `node` has written down.
fn seat_of(node: &Node) -> Option<Seat> {
    Seat::read(&node.store, HOST).unwrap()
}

#[test]
fn a_server_whose_app_starts_lets_a_request_of_another_server_wait_and_one_whose_app_failed_does_not() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    *b.runner.as_ref().unwrap().refuses.lock().unwrap() = true;
    // Its runner is asked as long as the app may come: also when b does not know yet how it stands.
    for (word, asked) in [("starting", true), ("failed", false), ("just started", true), ("stopped", false)] {
        *b.runner.as_ref().unwrap().word.lock().unwrap() = word.to_string();
        look_around(&[&a, &b]);
        let before = b.seen().len();
        let answer = get(&a, "/x");
        assert!(answer.starts_with("HTTP/1.1 503") && answer.contains("Retry-After: 5"), "{word}: {answer}");
        assert_eq!(answer.contains("the app is starting"), asked, "{word}: {answer}");
        assert_eq!(b.seen()[before..].iter().any(|line| line == "/x would wait"), asked, "{word}: {:?}", b.seen());
    }
}

#[test]
fn an_app_that_keeps_files_runs_on_the_server_that_has_them_whatever_happens_there() {
    let dir = TempDir::new("peers");
    let (mut a, mut b, mut c) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS), node(&dir, "c", false, UPLOADS));
    has_a_file(&b);
    start(&mut [&mut a, &mut b, &mut c]);
    let seat = Some(Seat { number: 1, server: b.id(), said: Said::Given });
    assert_eq!([seat_of(&a), seat_of(&b), seat_of(&c)], [seat.clone(), seat.clone(), seat.clone()]);
    assert!(get(&a, "/x").ends_with("b 0") && get(&b, "/x").ends_with("b 1") && get(&c, "/x").ends_with("b 2"));
    assert_eq!((a.hub().runs_jobs(HOST), b.hub().runs_jobs(HOST)), (false, true));
    assert_eq!(a.hub().status()["sites"][0]["runs_on"], "b");
    assert_eq!(b.hub().status()["sites"][0]["runs_on"], "this server");
    // a has the secret that b made, for the day on which a person has the app run on a.
    let made = Secret { name: "APP_SECRET".to_string(), value: "of-b".to_string(), made: 1_700_000_000 };
    made.keep(&b.store, HOST).unwrap();
    a.look();
    a.hub().settle_secrets();
    assert_eq!(a.hub().held_secrets(HOST), [made]);
    // The app that ran on a is stopped there, and goes on on b.
    assert!(a.sync().iter().any(|line| line.starts_with("/v1/stop")), "{:?}", a.seen());
    assert_eq!(b.sync(), [""; 0]);
    // The runner of b starts again, its files are away for a moment (moved to a larger disk): that changes nothing.
    *b.runner.as_ref().unwrap().word.lock().unwrap() = "starting".to_string();
    *b.runner.as_ref().unwrap().refuses.lock().unwrap() = true;
    std::fs::remove_file(b.store.root().join("files/a.png")).unwrap();
    has_a_file(&a);
    look_around(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert!(get(node, "/x").starts_with("HTTP/1.1 503"));
    }
    assert!(b.seen().iter().filter(|line| *line == "/x would wait").count() >= 3, "only b may run it, so everybody's request waits there: {:?}", b.seen());
    *b.runner.as_ref().unwrap().word.lock().unwrap() = "ready".to_string();
    *b.runner.as_ref().unwrap().refuses.lock().unwrap() = false;
    b.look();
    assert!(get(&a, "/x").ends_with("b 3"), "a has not heard yet that it is ready again");
    // b goes down, and a starts again meanwhile: it has only its file to know from.
    b.goes_down();
    let again = again(&a);
    again.look_at_runner();
    again.settle_seats();
    assert_eq!(again.place(HOST), Place::There(b.id()));
    for peer in a.hub().peers() {
        peer.cut();
    }
    look_around(&[&a, &c]);
    let alone = get(&a, "/x");
    assert!(alone.starts_with("HTTP/1.1 503") && alone.contains("the server that keeps the files of this site does not answer"), "{alone}");
    assert_eq!(a.seen().iter().filter(|line| line.starts_with("GET ")).count(), 0);
}

#[test]
fn a_new_app_that_keeps_files_starts_on_one_server_and_only_when_all_have_answered() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS));
    for node in [&a, &b] {
        *node.runner.as_ref().unwrap().word.lock().unwrap() = "none".to_string();
    }
    let all = [&a, &b];
    list(&all, &all);
    [&mut a, &mut b].into_iter().for_each(|node| node.wakes(NetworkPages::Own));
    [&a, &b].iter().for_each(|node| node.hub().begin());
    // Nobody has heard of anybody: nothing starts.
    a.hub().look_at_runner();
    a.hub().settle_seats();
    assert_eq!((a.hub().place(HOST), seat_of(&a)), (Place::Open, None));
    assert_eq!(a.sync(), [""; 0]);
    look_around(&[&a, &b]);
    let seat = seat_of(&a).unwrap();
    assert_eq!(Some(&seat), seat_of(&b).as_ref());
    let places = [a.hub().place(HOST), b.hub().place(HOST)];
    assert_eq!(places.iter().filter(|place| **place == Place::Here).count(), 1, "{places:?}");
    let (here, there) = if places[0] == Place::Here { (&a, &b) } else { (&b, &a) };
    assert!(here.sync().iter().any(|line| line.starts_with("/v1/version")), "{:?}", here.seen());
    assert!(!there.sync().iter().any(|line| line.starts_with("/v1/version")));
}

#[test]
fn the_app_of_a_site_that_is_only_a_preview_starts_on_one_server_and_the_other_one_shows_it_too() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", false, UPLOADS));
    for node in [&a, &b] {
        let site = node.sites.get(HOST).unwrap().get().unwrap();
        let shared = Shared::new(None);
        let preview = Preview { token: crate::plan::token_hash(HOST, "tok1"), until: 1_800_000_100, site, of_key: false };
        shared.set_picture(Picture { host: HOST.to_string(), previews: vec![preview], ..Picture::default() });
        node.sites.add(HOST, Arc::new(shared));
    }
    let runner = a.runner.as_ref().unwrap();
    *runner.live.lock().unwrap() = 0;
    *runner.word.lock().unwrap() = "none".to_string();
    let word = Arc::clone(&runner.word);
    start(&mut [&mut a, &mut b]);
    assert_eq!((a.hub().place(HOST), b.hub().place(HOST)), (Place::Here, Place::There(a.id())));
    assert!(a.sync().iter().any(|line| line.starts_with("/v1/version")), "{:?}", a.seen());
    *word.lock().unwrap() = "ready".to_string();
    look_around(&[&a, &b]);
    let page = talk(b.addr, format!("GET /hello HTTP/1.1\r\nHost: {HOST}\r\nCookie: azp-preview=tok1\r\nConnection: close\r\n\r\n").as_bytes());
    assert!(page.starts_with("HTTP/1.1 200 OK\r\n") && page.ends_with("a 0"), "{page}");
    assert!(!get(&b, "/hello").starts_with("HTTP/1.1 200"), "nobody sees it without the link");
}

#[test]
fn while_a_server_is_silent_an_app_starts_only_where_its_files_are() {
    let dir = TempDir::new("peers");
    let (mut a, b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS));
    b.goes_down();
    *a.runner.as_ref().unwrap().word.lock().unwrap() = "none".to_string();
    let all = [&a, &b];
    list(&all, &all);
    a.wakes(NetworkPages::Own);
    look_around(&[&a]);
    assert!(matches!(a.hub().place(HOST), Place::Stuck(why) if why.contains("--runs-on") && why.contains(" b ")), "{:?}", a.hub().place(HOST));
    assert!(a.hub().status()["problems"].to_string().contains("--runs-on SERVER --network main"));
    assert_eq!(a.sync(), [""; 0]);
    assert!(get(&a, "/x").starts_with("HTTP/1.1 503"));
    // A person says so, on the server that is left.
    seat::move_to(&a.store, HOST, "a").unwrap();
    a.look();
    assert_eq!(a.hub().place(HOST), Place::Here);
    assert!(a.sync().iter().any(|line| line.starts_with("/v1/version")));
    // With files of its own it runs without a word from anybody, and gives itself no seat.
    std::fs::remove_file(seat::file(&a.store, HOST)).unwrap();
    has_a_file(&a);
    let again = again(&a);
    again.look_at_runner();
    again.settle_seats();
    assert_eq!(again.place(HOST), Place::Open, "it may hear in a second that it runs elsewhere");
    for _ in 0..4 {
        again.look_at(&again.peers()[0]);
    }
    again.settle_seats();
    assert_eq!((again.place(HOST), seat_of(&a)), (Place::Here, None));
}

#[test]
fn two_servers_with_files_of_their_own_go_on_until_a_person_says_which_count() {
    let dir = TempDir::new("peers");
    let (mut a, mut b, mut c) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS), node(&dir, "c", false, UPLOADS));
    has_a_file(&a);
    has_a_file(&b);
    start(&mut [&mut a, &mut b, &mut c]);
    assert_eq!([seat_of(&a), seat_of(&b), seat_of(&c)], [None, None, None]);
    assert!(get(&a, "/x").ends_with("a 0") && get(&b, "/x").ends_with("b 0"));
    let first = get(&c, "/x");
    assert!((0..5).all(|_| get(&c, "/x").split("\r\n\r\n").nth(1).unwrap()[..1] == first.split("\r\n\r\n").nth(1).unwrap()[..1]), "always the same one");
    let problems = a.hub().status()["problems"].to_string();
    assert!(problems.contains("this server and b each have files of the app") && problems.contains("--runs-on SERVER --network main"), "{problems}");
    assert!(seat::move_to(&a.store, HOST, "nobody").unwrap_err().message.contains("it has a, b, c"));
    seat::move_to(&a.store, HOST, "b").unwrap();
    look_around(&[&a, &b, &c]);
    assert!([&a, &b, &c].iter().all(|node| get(node, "/x").contains("\r\n\r\nb ")));
    assert_eq!(a.hub().status()["problems"], serde_json::json!([]));
    // And back, said on another server: the higher number holds everywhere.
    seat::move_to(&c.store, HOST, "a").unwrap();
    look_around(&[&a, &b, &c]);
    assert!([&a, &b, &c].iter().all(|node| get(node, "/x").contains("\r\n\r\na ")));
    assert_eq!(seat_of(&b), Some(Seat { number: 2, server: a.id(), said: Said::Network }));
    // The one with the seat leaves the network: nobody starts the app without its files.
    list(&[&b, &c], &[&b, &c]);
    look_around(&[&b, &c]);
    assert!(matches!(b.hub().place(HOST), Place::Stuck(why) if why.contains("not in the network any more")));
    assert!(get(&c, "/x").starts_with("HTTP/1.1 503"));
}

/// Nobody has decided between two servers that both have files. One of them is told to go on by itself while it is out of the network. When it comes
/// back, the other one, which runs the site and has no seat, must not stop its app and send its visitors to those files.
#[test]
fn what_was_said_to_a_server_alone_takes_no_app_from_one_that_has_files_and_no_seat() {
    let dir = TempDir::new("peers");
    let (mut x, mut q, mut c) = (node(&dir, "x", true, UPLOADS), node(&dir, "q", true, UPLOADS), node(&dir, "c", false, UPLOADS));
    has_a_file(&x);
    has_a_file(&q);
    start(&mut [&mut x, &mut q, &mut c]);
    assert_eq!([seat_of(&x), seat_of(&q)], [None, None]);
    goes_out(&x, &[&q, &c]);
    seat::move_to(&x.store, HOST, seat::HERE).unwrap();
    comes_back(&x, &[&x, &q, &c]);
    look_around(&[&x, &q, &c]);
    assert!(get(&x, "/x").contains("\r\n\r\nx ") && get(&q, "/x").contains("\r\n\r\nq "), "each goes on with its own files");
    assert_eq!(seat_of(&q), None);
    // Also when q starts again: before its first look it does not know whether it has files.
    let again = again(&q);
    again.peers().iter().for_each(|peer| again.look_at(peer));
    assert!(again.peers().iter().any(|peer| peer.report().is_some_and(|report| report.seats.contains_key(HOST))));
    again.settle_seats();
    assert_eq!(seat_of(&q), None);
    for (node, words) in [(&x, "for q on another one"), (&q, "this server and x each have files")] {
        let problems = node.hub().status()["problems"].to_string();
        assert!(problems.contains(words) && problems.contains("--runs-on SERVER --network main"), "{problems}");
    }
    for node in [&x, &q, &c] {
        seat::move_to(&node.store, HOST, "q").unwrap();
    }
    look_around(&[&x, &q, &c]);
    assert!([&x, &q, &c].iter().all(|node| get(node, "/x").contains("\r\n\r\nq ")));
    assert_eq!(q.hub().status()["problems"], serde_json::json!([]));
}

#[test]
fn a_list_that_cannot_be_read_for_a_moment_takes_no_server_out_of_the_network() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let (folder, before) = (dir_of(&a), a.hub().peers());
    let (file, aside) = (folder.join("main.txt"), a.store.root().join("aside"));
    let holds = |why: &str| {
        assert!(a.hub().look_at_lists().is_some(), "{why}: said");
        let now = a.hub().peers();
        assert!(now.len() == 1 && std::sync::Arc::ptr_eq(&now[0], &before[0]) && now[0].is_up(), "{why}: the same link to the same server");
        assert!(!a.hub().may_start_alone(HOST) && get(&a, "/x").starts_with("HTTP/1.1 200"), "{why}: its app is still the one of the network");
    };
    let text = std::fs::read(&file).unwrap();
    std::fs::write(&file, "no list").unwrap();
    holds("damaged");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    holds("a file that cannot be read");
    std::fs::remove_dir(&file).unwrap();
    std::fs::rename(&folder, &aside).unwrap();
    std::fs::write(&folder, "").unwrap();
    holds("a folder that cannot be read");
    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&aside, &folder).unwrap();
    // One that is not there is no list, and one that is read again is taken.
    assert!(a.hub().look_at_lists().is_none() && a.hub().peers().is_empty());
    std::fs::write(&file, text).unwrap();
    assert!(a.hub().look_at_lists().is_none() && a.hub().peers().len() == 1);
}

#[test]
fn a_seat_on_another_server_holds_when_nobody_else_is_in_the_network_any_more() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS));
    *a.runner.as_ref().unwrap().word.lock().unwrap() = "none".to_string();
    has_a_file(&b);
    start(&mut [&mut a, &mut b]);
    assert!(get(&a, "/x").ends_with("b 0"));
    list(&[&a], &[&a]);
    drop(a.hub().look_at_lists());
    assert!(a.hub().peers().is_empty());
    for _ in 0..3 {
        assert!(get(&a, "/x").starts_with("HTTP/1.1 503"));
        assert_eq!(a.sync(), [""; 0], "the app is not started with an empty folder");
        a.look();
    }
    // Also after a restart, and it says so though it has nobody to speak of.
    let second = again(&a);
    second.settle_seats();
    assert!(second.decides(HOST) && second.status()["problems"].to_string().contains("--runs-on here --proxy"));
    std::fs::write(a.store.root().join(super::STATUS_FILE), second.status().to_string()).unwrap();
    assert!(super::status(&a.store, NOW).is_some());
    // azproxy starts again: the seats are read before the site is loaded, and the loop of the site is the first to ask.
    let (loaded, late) = (a.sites.get(HOST).unwrap(), Arc::new(Shared::new(None)));
    a.sites.add(HOST, Arc::clone(&late));
    let first = again(&a);
    first.begin();
    first.look_at_runner();
    first.settle_seats();
    late.set_hub(Arc::clone(&first));
    late.set(Site::load(&a.store.site(HOST).unwrap().versions_dir().join("1-test")).unwrap());
    let seen = a.seen().len();
    for _ in 0..2 {
        assert!(crate::app::sync(&a.store.site(HOST).unwrap(), &late, NOW, &mut String::new(), &mut |_| {}));
        assert_eq!(a.seen().len(), seen, "{:?}", a.seen());
        first.settle_seats();
    }
    a.sites.add(HOST, loaded);
    // A person brought the files.
    seat::move_to(&a.store, HOST, seat::HERE).unwrap();
    a.look();
    assert!(a.sync().iter().any(|line| line.starts_with("/v1/version")));
    *a.runner.as_ref().unwrap().word.lock().unwrap() = "ready".to_string();
    a.look();
    assert!(get(&a, "/x").contains("\r\n\r\na "));
}

#[test]
fn an_app_that_runs_stays_where_it_is_when_a_server_joins_though_it_has_no_file_yet() {
    // The ids are made at random, so the server that would get a new app by the rule is now one and now the other.
    for _ in 0..4 {
        let dir = TempDir::new("peers");
        let (mut a, mut b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS));
        *a.runner.as_ref().unwrap().folders.lock().unwrap() = "{\"name\":\"uploads\"}".to_string();
        *b.runner.as_ref().unwrap().word.lock().unwrap() = "none".to_string();
        start(&mut [&mut a, &mut b]);
        assert_eq!(seat_of(&b), Some(Seat { number: 1, server: a.id(), said: Said::Given }));
        assert_eq!(a.hub().place(HOST), Place::Here);
    }
}

#[test]
fn while_nobody_has_decided_a_runner_that_is_away_sends_no_visitor_to_other_files() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS));
    has_a_file(&a);
    has_a_file(&b);
    start(&mut [&mut a, &mut b]);
    assert_eq!((seat_of(&a), a.hub().place(HOST)), (None, Place::Here));
    // The runner of a is away: first without its socket, then with one where nobody answers.
    let socket = a.store.root().join("azrun.sock");
    std::fs::remove_file(&socket).unwrap();
    for _ in 0..2 {
        look_around(&[&a, &b]);
        assert_eq!((seat_of(&a), a.hub().place(HOST)), (None, Place::Here));
        assert!(get(&a, "/x").starts_with("HTTP/1.1 503"));
        std::fs::write(&socket, "").unwrap();
    }
    // azproxy starts again meanwhile, and remembers nothing.
    let again = again(&a);
    for _ in 0..2 {
        again.look_at(&again.peers()[0]);
        again.settle_seats();
    }
    assert!(!matches!(again.place(HOST), Place::There(_)), "{:?}", again.place(HOST));
}

#[test]
fn a_server_that_ran_alone_brings_its_files_with_it() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS));
    has_a_file(&b);
    for node in [&mut a, &mut b] {
        node.wakes(NetworkPages::Own);
        node.look();
    }
    assert!(get(&a, "/x").ends_with("a 0") && get(&b, "/x").ends_with("b 0"), "each by itself");
    list(&[&a, &b], &[&a, &b]);
    [&a, &b].iter().for_each(|node| drop(node.hub().look_at_lists()));
    b.hub().begin();
    a.look();
    assert_eq!(seat_of(&a), None, "b has the list and has not looked at its files since");
    assert!(get(&b, "/x").ends_with("b 1"), "it goes on without a pause");
    look_around(&[&a, &b]);
    assert_eq!(seat_of(&a), Some(Seat { number: 1, server: b.id(), said: Said::Given }));
    assert!(get(&a, "/x").ends_with("b 2"));
}

#[test]
fn a_server_that_has_not_loaded_its_site_yet_says_that_it_does_not_know() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS));
    has_a_file(&b);
    let (site, name) = (b.store.site(HOST).unwrap(), crate::store::version_name(1, &[7; 32]));
    std::fs::create_dir_all(site.versions_dir().join(&name)).unwrap();
    site.set_current(&name).unwrap();
    let loaded = b.sites.get(HOST).unwrap();
    b.sites.add(HOST, Arc::new(Shared::new(None)));
    start(&mut [&mut a, &mut b]);
    assert_eq!((seat_of(&a), a.hub().place(HOST)), (None, Place::Open), "b may have files, and has some");
    b.sites.add(HOST, loaded);
    look_around(&[&a, &b]);
    assert_eq!(seat_of(&a), Some(Seat { number: 1, server: b.id(), said: Said::Given }));
    // Its site is taken away there: nobody runs the app, and status says why.
    b.sites.remove(HOST);
    a.look();
    assert!(a.hub().status()["problems"].to_string().contains("no version of the site"));
}

/// The server that gives the seats starts again: until its site is loaded it cannot say that it has no files, and gives the seat to nobody.
#[test]
fn a_server_whose_site_is_still_loading_gives_its_app_to_nobody() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, UPLOADS), node(&dir, "b", true, UPLOADS));
    has_a_file(&a);
    has_a_file(&b);
    let mut loaded = Vec::new();
    for node in [&a, &b] {
        let site = node.store.site(HOST).unwrap();
        let name = crate::store::version_name(1, &[7; 32]);
        std::fs::create_dir_all(site.versions_dir().join(&name)).unwrap();
        site.set_current(&name).unwrap();
        loaded.push(node.sites.get(HOST).unwrap());
    }
    let id = |node: &Node| crate::records::fingerprint(&node.key.announced_public().unwrap());
    let giver = usize::from(id(&b) < id(&a));
    {
        let first = [&a, &b][giver];
        *first.runner.as_ref().unwrap().word.lock().unwrap() = "just started".to_string();
        first.sites.add(HOST, Arc::new(Shared::new(None)));
    }
    start(&mut [&mut a, &mut b]);
    assert_eq!([seat_of(&a), seat_of(&b)], [None, None], "both have files, and the one that gives the seats has not looked yet");
    let first = [&a, &b][giver];
    first.sites.get(HOST).unwrap().set(Site::load(loaded[giver].get().unwrap().dir()).unwrap());
    *first.runner.as_ref().unwrap().word.lock().unwrap() = "ready".to_string();
    look_around(&[&a, &b]);
    assert_eq!([seat_of(&a), seat_of(&b)], [None, None]);
    assert!(get(&a, "/x").contains("\r\n\r\na ") && get(&b, "/x").contains("\r\n\r\nb "));
    assert!(first.hub().status()["problems"].to_string().contains("each have files of the app"));
}

/// The file with the seat of q is damaged while x, which was told alone that it runs the app, is beside it.
/// The id of a server that has not started yet.
fn fingerprint_of(node: &Node) -> String {
    crate::control::proxy_fingerprint(&node.store).unwrap()
}

/// The server with the lower id gives the seat, and the other one has the files.
#[test]
fn the_server_with_the_files_takes_the_seat_that_another_one_gives_it() {
    let dir = TempDir::new("peers");
    let (one, two) = (node(&dir, "one", true, UPLOADS), node(&dir, "two", true, UPLOADS));
    let (mut gives, mut has) = if fingerprint_of(&one) < fingerprint_of(&two) { (one, two) } else { (two, one) };
    has_a_file(&has);
    start(&mut [&mut gives, &mut has]);
    let seat = Some(Seat { number: 1, server: has.id(), said: Said::Given });
    assert_eq!([seat_of(&gives), seat_of(&has)], [seat.clone(), seat]);
}

/// Two networks become one, and in each the rule had given the seat: each server has files that the other one does not have.
#[test]
fn two_seats_of_the_rule_put_no_files_out_of_sight_and_a_person_decides() {
    let dir = TempDir::new("peers");
    let (mut x, mut q) = (node(&dir, "x", true, UPLOADS), node(&dir, "q", true, UPLOADS));
    let own = |node: &Node| Seat { number: 1, server: fingerprint_of(node), said: Said::Given };
    for node in [&x, &q] {
        has_a_file(node);
        seat::take(&node.store, HOST, &own(node)).unwrap();
    }
    start(&mut [&mut x, &mut q]);
    for (node, page) in [(&x, "x "), (&q, "q ")] {
        assert_eq!(seat_of(node), Some(own(node)));
        assert!(get(node, "/x").contains(&format!("\r\n\r\n{page}")), "each goes on with its files");
        let problems = node.hub().status()["problems"].to_string();
        assert!(problems.contains("--runs-on SERVER --network main"), "{problems}");
    }
    // the file with the seat of q is damaged: the seat of x takes nothing from it
    std::fs::write(seat::file(&q.store, HOST), "nonsense").unwrap();
    look_around(&[&x, &q]);
    assert!(Seat::read(&q.store, HOST).is_err() && get(&q, "/x").contains("\r\n\r\nq "));
    for node in [&x, &q] {
        seat::move_to(&node.store, HOST, "q").unwrap();
    }
    look_around(&[&x, &q]);
    assert!(get(&x, "/x").contains("\r\n\r\nq ") && get(&q, "/x").contains("\r\n\r\nq "));
}

/// The same without files: nobody loses anything, so the lower id holds and no person is asked.
#[test]
fn two_seats_of_the_rule_without_files_become_one() {
    let dir = TempDir::new("peers");
    let (mut x, mut q) = (node(&dir, "x", true, UPLOADS), node(&dir, "q", true, UPLOADS));
    for node in [&x, &q] {
        seat::take(&node.store, HOST, &Seat { number: 1, server: fingerprint_of(node), said: Said::Given }).unwrap();
    }
    start(&mut [&mut x, &mut q]);
    let lower = x.id().min(q.id());
    assert!([&x, &q].iter().all(|node| seat_of(node).is_some_and(|seat| seat.server == lower)));
}

#[test]
fn a_damaged_seat_gives_no_way_to_what_was_said_to_a_server_alone() {
    let dir = TempDir::new("peers");
    let (mut x, mut q) = (node(&dir, "x", true, UPLOADS), node(&dir, "q", true, UPLOADS));
    has_a_file(&q);
    start(&mut [&mut x, &mut q]);
    let seat = Some(Seat { number: 1, server: q.id(), said: Said::Given });
    assert_eq!([seat_of(&x), seat_of(&q)], [seat.clone(), seat]);
    goes_out(&x, &[&q]);
    seat::move_to(&x.store, HOST, seat::HERE).unwrap();
    comes_back(&x, &[&x, &q]);
    look_around(&[&x, &q]);
    std::fs::write(seat::file(&q.store, HOST), "nonsense").unwrap();
    look_around(&[&x, &q]);
    assert!(Seat::read(&q.store, HOST).is_err(), "it is left for a person");
    assert!(get(&q, "/x").contains("\r\n\r\nq "), "the app of q goes on with its files");
    assert_ne!(q.hub().status()["problems"], serde_json::json!([]));
    for node in [&x, &q] {
        seat::move_to(&node.store, HOST, "q").unwrap();
    }
    look_around(&[&x, &q]);
    assert!(get(&x, "/x").contains("\r\n\r\nq ") && get(&q, "/x").contains("\r\n\r\nq "));
}

#[test]
fn an_app_with_its_database_on_another_machine_runs_on_every_server() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, DATABASE), node(&dir, "b", true, DATABASE));
    start(&mut [&mut a, &mut b]);
    assert_ne!(a.hub().place(HOST), Place::Any, "a database in a file");
    let config = crate::relay::store::RelayConfig { site: HOST.to_string(), engine: crate::relay::backend::BackendKind::MySql, mode: crate::relay::store::RelayMode::Text, ..Default::default() };
    for node in [&a, &b] {
        // One for the visitors alone: the app keeps its file.
        crate::relay::store::save_config(&crate::relay::store::relay_dir_for(&node.store, HOST), &crate::relay::store::RelayConfig { mode: crate::relay::store::RelayMode::Handles, ..config.clone() }).unwrap();
        node.look();
        assert_ne!(node.hub().place(HOST), Place::Any);
        crate::relay::store::save_config(&crate::relay::store::relay_dir_for(&node.store, HOST), &config).unwrap();
        node.look();
        assert_eq!(node.hub().place(HOST), Place::Any);
    }
    assert!(get(&a, "/x").contains("\r\n\r\na ") && get(&b, "/x").contains("\r\n\r\nb "));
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
    let now = NOW;
    assert!(super::status(&a.store, now).is_none(), "nothing was written yet");
    std::fs::write(a.store.root().join(super::STATUS_FILE), a.hub().status().to_string()).unwrap();
    let listing = crate::sitelist::list_root(&a.store, now, None).unwrap().to_json();
    let mesh = &listing["proxies"][0]["mesh"];
    assert_eq!((mesh["azproxy"].as_str(), mesh["list"]["network"].as_str(), mesh["list"]["serial"].as_u64()), (Some(PROGRAM), Some("main"), Some(1)), "{mesh}");
    assert_eq!((mesh["peers"][0]["name"].as_str(), mesh["peers"][0]["state"].as_str(), mesh["peers"][0]["azproxy"].as_str()), (Some("b"), Some("up"), Some(PROGRAM)));
    let (_, _, read, _) = crate::sitelist::read_server_json_whole(&listing.to_string()).unwrap();
    let lines = super::lines("a", &read.unwrap());
    assert!(lines.contains("a: azproxy") && lines.contains("azrun -") && lines.contains("b up"), "{lines}");
    assert!(super::status(&a.store, now + 60).is_none(), "a proxy that stopped has no state");
}

/// A secret of the app that a person set on `node`.
pub(super) fn set_by_a_person(node: &Node, name: &str, value: &str) {
    let folder = node.store.root().join("secrets").join(HOST);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(name), value).unwrap();
}

#[test]
fn each_secret_goes_its_own_way_and_one_that_a_person_set_goes_nowhere() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    let made = Secret { name: "APP_SECRET".to_string(), value: "of-b".to_string(), made: 1_700_000_000 };
    made.keep(&b.store, HOST).unwrap();
    set_by_a_person(&b, "MAIL_PASSWORD", "hunter2");
    start(&mut [&mut a, &mut b]);
    // Of one app: the one that azproxy made comes, the other one is asked of the owner.
    assert_eq!(a.hub().missing_secret(HOST, "APP_SECRET"), Missing::Fetched);
    assert_eq!(a.hub().held_secrets(HOST), [made]);
    assert_eq!(a.hub().missing_secret(HOST, "MAIL_PASSWORD"), Missing::Set("b".to_string()));
    let (word, body) = a.hub().peers()[0].ask(&format!("secret {HOST} MAIL_PASSWORD"), 4096, Duration::from_secs(10)).unwrap();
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

/// The servers of a network are updated one after the other: a later azproxy asks for a later form and gets the one that this version has.
#[test]
fn a_question_for_a_later_form_of_the_report_is_answered_with_form_1() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let ask = |question: &str| a.hub().peers()[0].ask(question, 128 * 1024, Duration::from_secs(10)).unwrap();
    for question in ["health", "health 1", "health 2", "health 3 zstd brief"] {
        let (word, body) = ask(question);
        assert_eq!((word.as_str(), String::from_utf8_lossy(&body).lines().next()), ("ok", Some("azproxy-health 1")), "{question}");
    }
    assert_eq!(ask("health later").0, "unknown");
}

/// `b` has a later azproxy and says something of the secret that `a` cannot read: `a` makes none, and the one that `a` made does not go.
#[test]
fn a_secret_of_which_nobody_knows_what_is_said_is_neither_made_nor_taken_away() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    let made = Secret { name: "APP_SECRET".to_string(), value: "of-a".to_string(), made: 1_700_000_000 };
    made.keep(&a.store, HOST).unwrap();
    start(&mut [&mut a, &mut b]);
    let later = format!("azproxy-health 1\nversion 0.9.0\nrunner 0.9.0\nboot 7\ncores 8\nrunning 0\nsite {HOST} 1 0000000000000000 ready 4 0 - 0 APP_SECRET:sealed:9,MAIL_PASSWORD:sealed:9\n");
    a.hub().peers()[0].take(super::health::Report::parse(&later).unwrap());
    a.hub().settle_secrets();
    assert_eq!(a.hub().held_secrets(HOST), [made]);
    assert_eq!(a.hub().missing_secret(HOST, "MAIL_PASSWORD"), Missing::Wait);
    assert!(super::secrets::elsewhere(&a.store, HOST, "MAIL_PASSWORD").unwrap().is_none(), "nobody said that a person set it");
}

#[test]
fn a_secret_that_a_person_set_is_made_up_nowhere_also_while_its_server_is_away() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    set_by_a_person(&b, "MAIL_PASSWORD", "hunter2");
    start(&mut [&mut a, &mut b]);
    a.hub().settle_secrets();
    b.goes_down();
    // a starts again and has never heard of b since.
    let again = again(&a);
    again.begin();
    assert!(again.peers()[0].report().is_none());
    assert!(matches!(again.missing_secret(HOST, "MAIL_PASSWORD"), Missing::Set(_)));
    // One that this server made before a person set it on the other one goes.
    let own = Secret { name: "APP_SECRET".to_string(), value: "made here".to_string(), made: 1_700_000_000 };
    own.keep(&a.store, HOST).unwrap();
    set_by_a_person(&b, "APP_SECRET", "set there");
    let mut c = node(&dir, "c", true, "");
    set_by_a_person(&c, "APP_SECRET", "set there");
    start(&mut [&mut a, &mut c]);
    let hub = Arc::new(Hub::new(&crate::store::rooms::NetworkRoom::of_test(&a.store), &a.sites, &clock(), NetworkPages::Own).unwrap());
    hub.look_at(&hub.peers()[0]);
    hub.settle_secrets();
    assert!(hub.held_secrets(HOST).is_empty());
    assert_eq!(hub.missing_secret(HOST, "APP_SECRET"), Missing::Set("c".to_string()));
}

#[test]
fn many_visitors_at_once_take_no_server_out() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let addr = a.addr;
    let ask = move |path: &str| talk(addr, format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nCookie: a=b\r\nConnection: close\r\n\r\n").as_bytes());
    let slow = thread::spawn(move || ask("/slow"));
    // More than links are opened at once, and few enough for the open files of one test program.
    const VISITORS: usize = 4 * MOST_OPENING;
    let all: Vec<_> = (0..VISITORS).map(|n| thread::spawn(move || ask(&format!("/n/{n}")))).collect();
    let good = all.into_iter().map(|one| one.join().unwrap()).filter(|answer| answer.starts_with("HTTP/1.1 200")).count();
    assert_eq!(good, VISITORS);
    assert!(slow.join().unwrap().starts_with("HTTP/1.1 200"), "the request of another visitor ends well");
    let status = a.hub().status();
    assert_eq!((status["peers"][0]["state"].as_str(), status["peers"][0]["failed"].as_u64()), (Some("up"), Some(0)), "{status}");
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
    // More than there are places for handshakes.
    let silent: Vec<TcpStream> = (0..40).map(|_| TcpStream::connect(b.peer_addr).unwrap()).collect();
    thread::sleep(Duration::from_millis(300));
    a.hub().peers()[0].cut();
    assert!(get(&a, "/x").starts_with("HTTP/1.1 200"), "a needs a new link, and gets one");
    drop(silent);
    // Nobody but this server is on the list of b now.
    list(&[&b], &[&b]);
    drop(b.hub().look_at_lists());
    a.hub().peers()[0].cut();
    assert!(matches!(a.hub().peers()[0].ask("health", 1 << 20, Duration::from_secs(5)), Err(Failed::NoLink(_))));
    assert!(talk(b.peer_addr, b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").starts_with("HTTP/1.1 "), "the port speaks HTTP to everybody else");
}

#[test]
fn a_part_of_an_answer_is_kept_for_nobody() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let page = |node: &Node, path: &str| talk(node.addr, format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
    let kept = |node: &Node| node.sites.get(HOST).unwrap().kept.size().0;
    for node in [&a, &b] {
        for _ in 0..2 {
            let half = page(node, "/half");
            assert!(!half.ends_with("0123456789\r\n") && !half.contains("\r\nAge: "), "{half}");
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
    list(&[&a], &[&a]);
    drop(a.hub().look_at_lists());
    let answer = running.join().unwrap();
    assert!(answer.starts_with("HTTP/1.1 50"), "{answer}");
    assert_eq!(b.seen().len(), 1);
    assert!(matches!(gone.lease(true), Err(Failed::Removed)));
}

#[test]
fn a_request_without_a_body_runs_only_when_the_one_who_asked_knows_that_it_may() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let request = raw::read_request(&mut std::io::Cursor::new(format!("POST /order HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 0\r\n\r\n")), 65536).unwrap();
    let visit = azrun::bridge::Visit { site: HOST, version: None, peer: a.addr.ip(), https: false, body_cap: 100, wait: Duration::from_secs(5), pause: Duration::from_secs(5), add_headers: &[], error_page: None, ahead: None, patient: false };
    let text = super::pass::question(HOST, super::pass::Which::OnSite(1), &request, false, &visit, true);
    let peer = Arc::clone(&a.hub().peers()[0]);
    // The `go` arrives and the asker is cut off before it could say another word: it will ask elsewhere.
    let mut lease = peer.lease(true).unwrap();
    let link = lease.link().unwrap();
    let until = std::time::Instant::now() + Duration::from_secs(10);
    link.send(Kind::Ask, text.as_bytes(), until).unwrap();
    assert_eq!(link.receive(until).unwrap().1, b"go");
    peer.cut();
    drop(lease);
    thread::sleep(Duration::from_millis(400));
    assert!(b.seen().is_empty(), "{:?}", b.seen());
    assert!(talk(a.addr, format!("POST /order HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 0\r\n\r\n").as_bytes()).starts_with("HTTP/1.1 200"));
    assert_eq!(b.seen().len(), 1);
}

/// The server b was off while the owner took a out of the network. a does not know so either, and asks b as soon as b is there again.
#[test]
fn a_server_that_was_off_hears_who_was_taken_out_before_it_lets_anybody_in() {
    let dir = TempDir::new("peers");
    let (mut a, mut b, mut c) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""), node(&dir, "c", false, ""));
    let all = [&a, &b, &c];
    list(&all, &all);
    list(&[&c], &[&b, &c]);
    [&mut a, &mut b, &mut c].into_iter().for_each(|node| node.wakes(NetworkPages::Own));
    let peer = |of: &Node, wanted: &Node| of.hub().peers().into_iter().find(|peer| peer.id == wanted.id()).unwrap();
    let (a_to_b, c_to_b) = (peer(&a, &b), peer(&c, &b));
    let ask = |peer: &super::peer::Peer| peer.ask("health", 1 << 20, Duration::from_secs(10));
    assert!(matches!(ask(&a_to_b), Err(Failed::NoLink(_))) && matches!(ask(&c_to_b), Err(Failed::NoLink(_))), "b has asked nobody yet");
    assert!(b.hub().joined().unwrap().door().is_none());
    c.hub().begin();
    b.hub().begin();
    assert_eq!(b.hub().roster().list.as_ref().map(|list| (list.serial, list.members.len())), Some((2, 2)), "c had the newer list");
    assert!(matches!(ask(&a_to_b), Err(Failed::NoLink(_))), "a stays outside");
    assert_eq!(ask(&c_to_b).unwrap().0, "ok");
}

#[test]
fn a_list_that_nobody_can_read_lets_nobody_in_and_the_one_before_it_stays() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let of_a = crate::fixtures::link_of(&a.store);
    let knows = |hub: &Hub| hub.joined().unwrap().net.kept().held().member(&of_a);
    assert_eq!(knows(b.hub()), InList::Yes);
    std::fs::write(dir_of(&b).join("main.txt"), "torn").unwrap();
    assert!(b.hub().look_at_lists().is_some());
    assert_eq!((knows(b.hub()), b.hub().roster().server(&of_a)), (InList::Yes, Some(a.id())));
    let again = again(&b);
    assert_eq!((knows(&again), again.roster().server(&of_a)), (InList::NotKnown, None));
}

/// Two servers whose list cannot be read since they started. Each has a runner with the app from before the start. RED when they start an app or run its jobs: neither
/// knows of the other one, which does the same with the same database.
#[test]
fn servers_with_a_damaged_list_show_what_runs_start_nothing_and_talk_when_the_next_one_is_there() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    let tears = |node: &Node| {
        perm::make_private_dir(&dir_of(node)).unwrap();
        std::fs::write(dir_of(node).join("main.txt"), "torn").unwrap();
    };
    for node in [&mut a, &mut b] {
        tears(node);
        node.wakes(NetworkPages::Own);
    }
    look_around(&[&a, &b]);
    for (node, name, other) in [(&a, "a", &b), (&b, "b", &a)] {
        assert!(node.hub().look_at_lists().is_some());
        assert!(node.hub().peers().is_empty() && node.hub().roster().list.is_none());
        assert!(!node.hub().may_start_alone(HOST) && !node.hub().runs_jobs(HOST) && node.hub().starts_nothing().is_some());
        assert_eq!(node.hub().joined().unwrap().net.kept().held().member(&crate::fixtures::link_of(&other.store)), InList::NotKnown);
        assert!(get(node, "/hello").ends_with(&format!("{name} 0")), "its own app answers");
        assert!(get(node, "/static/a.css").contains("body{}"));
        let status = node.hub().status();
        assert!(status["problems"].as_array().unwrap().iter().any(|line| line.as_str().unwrap().contains("nobody knows who is in the network")), "{status}");
    }
    list(&[&a, &b], &[&a, &b]);
    look_around(&[&a, &b]);
    for node in [&a, &b] {
        assert_eq!(node.hub().starts_nothing(), None);
        assert!(node.hub().peers().len() == 1 && node.hub().peers()[0].is_up());
        assert!(get(node, "/hello").starts_with("HTTP/1.1 200"));
        assert_eq!(node.hub().roster().trouble, None);
    }
    // It is damaged while the server runs: the one from before holds, and the status says it until the next one is there.
    let said = |node: &Node| node.hub().status()["problems"].to_string().contains("holds, and its file cannot be read now");
    assert!(!said(&a));
    tears(&a);
    assert!(a.hub().look_at_lists().is_some());
    assert!(said(&a) && a.hub().peers().len() == 1 && a.hub().peers()[0].is_up(), "{}", a.hub().status());
    list(&[&a, &b], &[&a, &b]);
    assert!(a.hub().look_at_lists().is_none() && !said(&a));
}

/// Somebody has copied a list of another network into the folder of a server: which of the two counts, nobody knows.
#[test]
fn a_second_list_in_the_folder_changes_no_network_that_runs_and_lets_nobody_in_after_a_start() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let (link, second) = (Arc::clone(&b.hub().peers()[0]), dir_of(&b).join("test.txt"));
    std::fs::copy(dir_of(&b).join("main.txt"), &second).unwrap();
    assert!(b.hub().look_at_lists().is_some_and(|why| why.contains("main, test")));
    assert!(Arc::ptr_eq(&link, &b.hub().peers()[0]) && get(&a, "/x").starts_with("HTTP/1.1 200"));
    assert!(b.hub().status()["problems"].to_string().contains("a server is in one network"), "{}", b.hub().status());
    let again = again(&b);
    assert!(again.joined().is_none() && again.peers().is_empty() && again.roster().trouble.is_some());
    std::fs::remove_file(second).unwrap();
    assert!(b.hub().look_at_lists().is_none() && again.look_at_lists().is_none());
    assert_eq!(again.peers().len(), 1);
}

/// b leaves a for another network, in which c is. a was off meanwhile: it holds the list that names b, and links that were open.
#[test]
fn a_server_that_moves_to_another_network_gives_nothing_to_the_one_before() {
    let dir = TempDir::new("peers");
    let (mut a, mut b, mut c) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""), node(&dir, "c", false, ""));
    start(&mut [&mut a, &mut b]);
    assert!(get(&a, "/x").starts_with("HTTP/1.1 200"));
    let (before, to_b) = (b.hub().joined().unwrap(), Arc::clone(&a.hub().peers()[0]));
    assert!(before.coming() > 0, "a has links to b");
    list(&[&b], &[&a]);
    list_of("other", &[&b, &c], &[&b, &c]);
    c.wakes(NetworkPages::Own);
    look_around(&[&b, &c]);
    assert!(before.door().is_none());
    soon(Duration::from_secs(20), "the links of the network before are closed", || before.coming() == 0);
    let status = b.hub().status();
    assert_eq!((status["list"]["network"].as_str(), status["peers"][0]["name"].as_str(), status["peers"][0]["state"].as_str()), (Some("other"), Some("c"), Some("up")), "{status}");
    assert!(get(&c, "/x").contains("\r\n\r\nb "), "b runs the app for c now");
    let seen = b.seen().len();
    assert!(get(&a, "/x").starts_with("HTTP/1.1 50"));
    for question in ["health".to_string(), format!("secret {HOST} APP_SECRET"), "give live".to_string()] {
        assert!(matches!(to_b.ask(&question, 4096, Duration::from_secs(10)), Err(Failed::NoLink(_))), "{question}");
    }
    assert_eq!(b.seen().len(), seen);
}

#[test]
fn a_server_that_was_taken_out_takes_nothing_for_its_apps_from_the_others() {
    let dir = TempDir::new("peers");
    let (mut x, mut q) = (node(&dir, "x", true, UPLOADS), node(&dir, "q", true, UPLOADS));
    has_a_file(&q);
    set_by_a_person(&q, "APP_SECRET", "of the network");
    start(&mut [&mut x, &mut q]);
    assert!(get(&x, "/x").ends_with("q 0"));
    *x.runner.as_ref().unwrap().word.lock().unwrap() = "none".to_string();
    goes_out(&x, &[&q]);
    x.look();
    assert!(get(&x, "/x").starts_with("HTTP/1.1 503"), "the files are on q, whatever network x is in");
    assert_eq!(x.sync(), [""; 0]);
    seat::move_to(&x.store, HOST, seat::HERE).unwrap();
    [&q, &x].iter().for_each(|node| node.look());
    assert_eq!(seat_of(&q), Some(Seat { number: 1, server: q.id(), said: Said::Given }), "what x does by itself moves nothing on q");
    *x.runner.as_ref().unwrap().word.lock().unwrap() = "ready".to_string();
    x.look();
    assert!(get(&x, "/x").ends_with("x 0"), "it runs its app by itself");
    // A seat that q gives now is none for x.
    seat::move_to(&q.store, HOST, "q").unwrap();
    [&q, &x].iter().for_each(|node| node.look());
    assert!(x.hub().runs_jobs(HOST) && !x.hub().waits_for_seat(HOST));
    assert_eq!(seat_of(&x), Some(Seat { number: 2, server: x.id(), said: Said::Alone }), "what q says is nothing to it");
    assert!(seat::move_to(&x.store, HOST, "x").unwrap_err().message.contains("in no network"));
    assert_eq!(x.hub().missing_secret(HOST, "APP_SECRET"), Missing::Make);
    // x comes back. Both have run the app meanwhile, so neither takes it from the other, and both say so.
    comes_back(&x, &[&x, &q]);
    look_around(&[&x, &q]);
    assert!(get(&x, "/x").contains("\r\n\r\nx ") && get(&q, "/x").contains("\r\n\r\nq "));
    for node in [&x, &q] {
        let problems = node.hub().status()["problems"].to_string();
        assert!(problems.contains("runs on two servers") && problems.contains("--runs-on SERVER --network main"), "{problems}");
    }
    // The command for the network says it to each of them.
    for node in [&x, &q] {
        seat::move_to(&node.store, HOST, "q").unwrap();
    }
    look_around(&[&x, &q]);
    assert!(get(&x, "/x").contains("\r\n\r\nq "));
    assert!(!q.hub().status()["problems"].to_string().contains("two servers"));
}

/// The setup of the live servers: the first one left a network that it was alone in, and the second one has no runner.
#[test]
fn a_server_that_left_a_network_moves_its_app_by_name_and_one_without_a_runner_takes_none() {
    let dir = TempDir::new("peers");
    let (mut x, mut q, mut r) = (node(&dir, "x", true, UPLOADS), node(&dir, "q", true, UPLOADS), node(&dir, "r", false, UPLOADS));
    has_a_file(&x);
    list_of("test", &[&x], &[&x]);
    list_of("test", &[&x], &[]);
    start(&mut [&mut x, &mut q, &mut r]);
    assert_eq!(seat::move_to(&x.store, HOST, "q").unwrap().server, q.id());
    assert_eq!(seat::move_to(&x.store, HOST, seat::HERE).unwrap().said, Said::Network, "it is in one network, not alone");
    let before = Seat::read(&r.store, HOST);
    let refused = seat::move_to(&r.store, HOST, "r").unwrap_err();
    assert!(refused.message.starts_with("r has no app runner"), "{}", refused.message);
    assert_eq!(Seat::read(&r.store, HOST), before, "nothing is written down");
    assert_eq!(seat::move_to(&r.store, HOST, "x").unwrap().server, x.id(), "it says so for another one");
}

pub(super) fn dir_of(node: &Node) -> std::path::PathBuf {
    dir(&node.store)
}

#[test]
fn a_secret_is_made_by_one_server_while_the_other_waits() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let said = [a.hub().missing_secret(HOST, "APP_SECRET"), b.hub().missing_secret(HOST, "APP_SECRET")];
    assert!(said == [Missing::Make, Missing::Wait] || said == [Missing::Wait, Missing::Make], "{said:?}");
}

/// b has the files and the secrets of the app from the network where it was before, and the owner said that the site takes them over.
#[test]
fn only_the_server_that_takes_the_files_over_makes_a_secret() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let says = |start: netsite::Start, issued: u64| {
        for node in [&a, &b] {
            let site = NetworkSite { network: "main".to_string(), origin: node.hub().roster().list.as_ref().unwrap().origin, list: 1, host: HOST.to_string(), publisher: [3; 32], mode: Shows::Auto, closed: false, approval: None, start: Some(start.clone()), gone: false, issued };
            let _taken = netsite::accept(&node.store, &netsite::sign(&site, owner(), NOW, &mut OsRng).unwrap(), NOW).unwrap();
        }
    };
    for (number, server, other) in [(1, &a, &b), (2, &b, &a)] {
        says(netsite::Start::FromBefore(server.id()), NOW + number);
        assert_eq!(other.hub().missing_secret(HOST, &format!("KEY_{number}")), Missing::Wait);
    }
    // A server that is not in the network any more makes none.
    says(netsite::Start::FromBefore("0".repeat(32)), NOW + 3);
    let said = [&a, &b].map(|node| node.hub().missing_secret(HOST, "KEY_3"));
    assert!(said.contains(&Missing::Make), "{said:?}");
}

#[test]
fn while_a_new_version_goes_round_every_server_answers() {
    let dir = TempDir::new("peers");
    let (mut a, mut b, mut c) = (node(&dir, "a", true, ""), node(&dir, "b", true, ""), node(&dir, "c", false, ""));
    start(&mut [&mut a, &mut b, &mut c]);
    assert!(get(&c, "/x").starts_with("HTTP/1.1 200"));
    // Both show version 2 and their runners are still starting it.
    shows_two(&a);
    shows_two(&b);
    look_around(&[&a, &b, &c]);
    assert_eq!(c.hub().peers()[0].report().unwrap().sites[0].version, 1);
    assert!(get(&c, "/x").starts_with("HTTP/1.1 200"));
    // c has version 1 and heard of version 1 on the others a moment ago. One of them moves on, then the other.
    runs_two(&a);
    for _ in 0..6 {
        assert!(get(&c, "/x").starts_with("HTTP/1.1 200"));
    }
    runs_two(&b);
    for _ in 0..6 {
        assert!(get(&c, "/x").starts_with("HTTP/1.1 200"), "nobody has version 1 any more: the live one answers");
    }
    c.look();
    assert!(get(&c, "/x").starts_with("HTTP/1.1 200"));
    assert!(get(&c, "/xmlrpc.php").starts_with("HTTP/1.1 403"));
}

#[test]
fn a_slow_upload_reaches_the_other_server_piece_by_piece() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    let mut stream = TcpStream::connect(a.addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream.write_all(format!("POST /save HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 98304\r\n\r\n").as_bytes()).unwrap();
    // The limits of the listener give a visitor 10 seconds and one more for each 8 KiB, and the other server 15 for each record.
    for _ in 0..12 {
        stream.write_all(&[b'q'; 8192]).unwrap();
        thread::sleep(Duration::from_millis(1500));
    }
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    assert!(out.starts_with(b"HTTP/1.1 200"), "{}", String::from_utf8_lossy(&out));
    assert!(b.seen()[0].contains("body=98304 "));
}

#[test]
fn a_page_of_another_version_is_kept_for_nobody() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", false, ""), node(&dir, "b", true, ""));
    start(&mut [&mut a, &mut b]);
    shows_two(&b);
    runs_two(&b);
    a.look();
    let page = || talk(a.addr, format!("GET /page HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes());
    assert!(page().starts_with("HTTP/1.1 200") && page().starts_with("HTTP/1.1 200"));
    assert_eq!(a.sites.get(HOST).unwrap().kept.size().0, 0);
}

/// Both have files and nobody has decided. One is taken out of the network, and the other one, the only one with files now, gets the seat by the
/// rule. What the first one served and took in meanwhile must not go out of sight when it comes back.
#[test]
fn a_server_that_comes_back_with_files_keeps_its_app_until_a_person_says_whose_count() {
    let dir = TempDir::new("peers");
    let (mut x, mut q, mut c) = (node(&dir, "x", true, UPLOADS), node(&dir, "q", true, UPLOADS), node(&dir, "c", false, UPLOADS));
    has_a_file(&x);
    has_a_file(&q);
    start(&mut [&mut x, &mut q, &mut c]);
    list(&[&x, &q, &c], &[&q, &c]);
    [&x, &q, &c].iter().for_each(|node| drop(node.hub().look_at_lists()));
    look_around(&[&q, &c]);
    look_around(&[&q, &c]);
    assert_eq!(seat_of(&q), Some(Seat { number: 1, server: q.id(), said: Said::Given }));
    assert_eq!(seat_of(&c), seat_of(&q), "a server without files takes it");
    assert!(get(&x, "/x").contains("\r\n\r\nx "), "it runs the site by itself");
    comes_back(&x, &[&x, &q, &c]);
    for _ in 0..3 {
        look_around(&[&x, &q, &c]);
    }
    assert_eq!(seat_of(&x), None);
    assert!(get(&x, "/x").contains("\r\n\r\nx ") && get(&q, "/x").contains("\r\n\r\nq "), "each goes on with its own files");
    for node in [&x, &q] {
        let problems = node.hub().status()["problems"].to_string();
        assert!(problems.contains("--runs-on SERVER --network main"), "{problems}");
    }
    for node in [&x, &q, &c] {
        seat::move_to(&node.store, HOST, "x").unwrap();
    }
    look_around(&[&x, &q, &c]);
    assert!([&x, &q, &c].iter().all(|node| get(node, "/x").contains("\r\n\r\nx ")));
    assert_eq!(x.hub().status()["problems"], serde_json::json!([]));
}

// ---- the folders that every server has ----

fn file_of(node: &Node, path: &str) -> Option<String> {
    std::fs::read_to_string(node.store.root().join("files").join(path)).ok()
}

/// What azrun put away on a node, each with its text.
fn put_away(node: &Node) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![node.store.root().join("old")];
    while let Some(at) = pending.pop() {
        for entry in std::fs::read_dir(at).into_iter().flatten().flatten() {
            if entry.path().is_dir() { pending.push(entry.path()) } else if entry.file_name() != "size" { found.push(std::fs::read_to_string(entry.path()).unwrap()) }
        }
    }
    found.sort();
    found
}

fn send(node: &Node, method: &str, path: &str, body: &str) {
    let answer = talk(node.addr, format!("{method} /up/{path} HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

/// Both know each other and have compared their files.
fn together(nodes: &[&Node]) {
    for _ in 0..3 {
        nodes.iter().for_each(|node| node.hub().look_at_files_now(HOST));
        nodes.iter().for_each(|node| node.look());
    }
}

#[test]
fn an_app_whose_uploads_every_server_has_runs_on_all_of_them_and_an_upload_is_there_before_the_answer() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, EVERYWHERE), node(&dir, "b", true, EVERYWHERE));
    start(&mut [&mut a, &mut b]);
    together(&[&a, &b]);
    for node in [&a, &b] {
        assert_eq!(node.hub().place(HOST), Place::Any);
        assert!(node.hub().status()["problems"].as_array().unwrap().is_empty(), "{}", node.hub().status()["problems"]);
    }
    assert!(get(&a, "/x").contains("\r\n\r\na ") && get(&b, "/x").contains("\r\n\r\nb "), "each answers its own visitors");
    send(&a, "POST", "2026/12/one.png", "from a");
    assert_eq!(file_of(&b, "2026/12/one.png").as_deref(), Some("from a"), "no look between");
    send(&b, "POST", "2026/12/two.png", "from b");
    send(&b, "POST", "2026/12/one.png", "edited on b");
    assert_eq!((file_of(&a, "2026/12/two.png").as_deref(), file_of(&a, "2026/12/one.png").as_deref()), (Some("from b"), Some("edited on b")));
    assert_eq!(put_away(&a), ["from a"], "the file before is kept");
    send(&a, "DELETE", "2026/12/two.png", "");
    assert_eq!(file_of(&b, "2026/12/two.png"), None);
    assert_eq!(put_away(&b), ["from b"]);
    // What runs as code stays where it is: who takes over one server has not taken over the next.
    send(&a, "POST", "2026/12/x.php", "<?php");
    together(&[&a, &b]);
    assert_eq!(file_of(&b, "2026/12/x.php"), None);
}

#[test]
fn a_server_that_was_away_gets_what_it_missed_and_of_two_changes_the_later_one_holds_and_the_other_is_kept() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, EVERYWHERE), node(&dir, "b", true, EVERYWHERE));
    start(&mut [&mut a, &mut b]);
    together(&[&a, &b]);
    send(&a, "POST", "both", "at first");
    // Nobody tells anybody: each writes for itself.
    let write = |node: &Node, path: &str, text: &str| std::fs::write(node.store.root().join("files").join(path), text).unwrap();
    write(&a, "both", "of a");
    write(&a, "only-a", "1");
    a.hub().files_seen(HOST);
    thread::sleep(Duration::from_millis(5));
    write(&b, "both", "of b, later");
    write(&b, "only-b", "2");
    b.hub().files_seen(HOST);
    together(&[&a, &b]);
    for node in [&a, &b] {
        assert_eq!((file_of(node, "both").as_deref(), file_of(node, "only-a").as_deref(), file_of(node, "only-b").as_deref()), (Some("of b, later"), Some("1"), Some("2")));
    }
    assert!(put_away(&a).contains(&"of a".to_string()), "{:?}", put_away(&a));
}

/// The ways in which the first copying of files lost them (landing/peer-link-d849a40fd0-works.md, 3 to 5).
#[test]
fn a_folder_that_is_not_there_or_is_emptied_takes_nothing_from_the_others() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, EVERYWHERE), node(&dir, "b", true, EVERYWHERE));
    for number in 0..120 {
        std::fs::write(a.store.root().join("files").join(format!("f{number}")), format!("text {number}")).unwrap();
    }
    start(&mut [&mut a, &mut b]);
    together(&[&a, &b]);
    let count = |node: &Node| (0..120).filter(|number| file_of(node, &format!("f{number}")).is_some_and(|text| text == format!("text {number}"))).count();
    assert_eq!(count(&b), 120, "a server that joins takes them all");
    // The disk of a is not mounted: an empty folder is in its place.
    std::fs::rename(a.store.root().join("files"), a.store.root().join("disk")).unwrap();
    std::fs::create_dir(a.store.root().join("files")).unwrap();
    // Its app writes the settings of a new installation, as many do.
    std::fs::write(a.store.root().join("files/f7"), "default").unwrap();
    together(&[&a, &b]);
    assert_eq!((count(&b), count(&a)), (120, 120), "b lost nothing, and a has them again");
    // Somebody empties the folder of a, with its mark in place.
    for number in 0..120 {
        std::fs::remove_file(a.store.root().join("files").join(format!("f{number}"))).unwrap();
    }
    a.hub().look_at_files_now(HOST);
    assert!(a.hub().status()["problems"].to_string().contains("120 files of the folder uploads were gone at once") || count(&a) == 120, "{}", a.hub().status()["problems"]);
    together(&[&a, &b]);
    assert_eq!((count(&b), count(&a)), (120, 120));
}

#[test]
fn a_new_server_runs_the_app_when_it_has_the_files_and_one_that_is_alone_does_not_wait() {
    let dir = TempDir::new("peers");
    let (mut a, mut b) = (node(&dir, "a", true, EVERYWHERE), node(&dir, "b", true, EVERYWHERE));
    *b.runner.as_ref().unwrap().word.lock().unwrap() = "just started".to_string();
    std::fs::write(a.store.root().join("files/old.png"), "old").unwrap();
    start(&mut [&mut a, &mut b]);
    a.hub().look_at_files_now(HOST);
    b.look();
    assert_eq!(b.hub().place(HOST), Place::There(a.id()), "its visitors go to a, which has the files");
    assert!(get(&b, "/x").contains("\r\n\r\na "));
    b.hub().look_at_files_now(HOST);
    b.look();
    assert_eq!((b.hub().place(HOST), file_of(&b, "old.png").as_deref()), (Place::Any, Some("old")));
    // One that starts while the other one is off has nobody to wait for.
    let dir = TempDir::new("peers");
    let (mut c, d) = (node(&dir, "c", true, EVERYWHERE), node(&dir, "d", true, EVERYWHERE));
    *c.runner.as_ref().unwrap().word.lock().unwrap() = "just started".to_string();
    start(&mut [&mut c]);
    list(&[&c], &[&c, &d]);
    d.goes_down();
    drop(c.hub().look_at_lists());
    let other = Arc::clone(&c.hub().peers()[0]);
    assert_eq!({ c.look(); c.hub().place(HOST) }, Place::Open, "nobody knows yet whether it is there");
    for _ in 0..DOWN_AFTER {
        c.hub().note(&other, Err(Failed::NoAddress));
    }
    c.hub().look_at_apps(false);
    assert_eq!(c.hub().place(HOST), Place::Any);
}
