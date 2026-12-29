use std::sync::Mutex;

use azul_crypto::rng::OsRng;
use azul_storage::{testing::TempDir, HttpReply};

use super::*;
use crate::{
    commands,
    control::trust,
    fixtures::{container, keyset, Keyset, SITE},
    proxylist::{accept as take_list, sign, Member},
    records::{generate_control_key, public_text},
};

const NOW: u64 = 1_800_000_000;
const HOST: &str = "site.example.org";
const A: &str = "203.0.113.1";
const B: &str = "203.0.113.2";

pub(crate) fn server(dir: &TempDir, name: &str, public: &azul_crypto::sig::VerifyKeys) -> Store {
    let store = Store::new(dir.path().join(name));
    commands::keygen(store.root(), &mut Vec::new()).unwrap();
    trust(&store, &public_text(public), false).unwrap();
    store
}

/// Puts version `version` of the test site, signed by `keys`, on `proxy`.
pub(crate) fn deploy(dir: &TempDir, proxy: &Store, keys: &Keyset, version: u64, front: &[u8]) {
    let site = proxy.ensure_site(HOST).unwrap();
    let (bytes, _) = container(keys, SITE, version, &[("index.html", front)]);
    let path = dir.path().join(format!("push-{version}.sdt"));
    std::fs::write(&path, bytes).unwrap();
    crate::push::accept(&site, &Limits::default(), NOW, &path, crate::push::Put::AsSet).unwrap();
}

/// The owner put the site of the tests on the network `main`: the text that says so, as a server keeps it once it has checked the signature.
fn on_main(proxies: &[&Store], keys: &Keyset, mode: crate::plan::Mode) {
    use azdrive_cli::tools::perm;
    let site = netsite::NetworkSite { network: "main".to_string(), host: HOST.to_string(), publisher: keys.owner.publisher(), mode, closed: false, approval: None, gone: false, issued: NOW };
    for proxy in proxies {
        let folder = netsite::dir(proxy.root());
        perm::make_private_dir(&folder).unwrap();
        perm::make_private_dir(&folder.join("main")).unwrap();
        perm::write_file(&folder.join("main").join(format!("{HOST}.txt")), format!("{}sig 00\n", site.body()).as_bytes(), 0o600, true).unwrap();
    }
}

/// What the server `proxy` tells the one with the public key `key`, which asks from `from`.
pub(crate) fn live_text(proxy: &Store, network: &str, key: &[u8], from: &str) -> String {
    Peer::of(proxy, network, key, Some(from.parse().unwrap()), NOW).unwrap().live_text()
}

/// The network: the servers by address, each answering as its redirect listener does; `from` is the address the questions come from.
struct Net {
    servers: Vec<(IpAddr, Store)>,
    from: IpAddr,
    asked: Mutex<Vec<String>>,
}

impl Transport for Net {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.url.clone());
        let rest = call.url.strip_prefix("http://").ok_or("not http")?;
        let (host, path) = rest.split_once('/').ok_or("no path")?;
        let address: IpAddr = host.parse().map_err(|_| "no address")?;
        let (_, store) = self.servers.iter().find(|(ip, _)| *ip == address).ok_or("no route")?;
        let answer = answer(store, &format!("/{path}"), Some(self.from), &mut OsRng, NOW).ok_or("no answer")?;
        let body = match answer.body {
            http::Body::Bytes(bytes) => bytes,
            _ => Vec::new(),
        };
        Ok(HttpReply { status: answer.status, headers: Vec::new(), body })
    }
}

fn two(dir: &TempDir) -> (Store, Store) {
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (a, b) = (server(dir, "a", &public), server(dir, "b", &public));
    let member = |name: &str, store: &Store, address: &str| Member { name: name.to_string(), id: fingerprint(&store.bridge_public().unwrap()), link: crate::fixtures::link_of(store), addresses: vec![address.parse().unwrap()], place: None, port: None };
    let list = ProxyList { network: "main".to_string(), serial: 1, issued: NOW, members: vec![member("a", &a, A), member("b", &b, B)] };
    let signed = sign(&list, &secret, NOW, &mut OsRng).unwrap();
    take_list(&a, &signed, NOW).unwrap();
    take_list(&b, &signed, NOW).unwrap();
    (a, b)
}

#[test]
fn a_seal_opens_only_with_its_key_and_for_its_question() {
    let keys = keyset();
    let other = keyset();
    let public = keys.bridge.announced_public().unwrap();
    let sealed = seal(&public, "main", "live", b"site.example.org 4\n", &mut OsRng).unwrap();
    assert_eq!(open(&keys.bridge.slot_secret, "main", "live", &sealed).unwrap().as_slice(), b"site.example.org 4\n");
    assert!(open(&other.bridge.slot_secret, "main", "live", &sealed).is_err(), "another server");
    assert!(open(&keys.bridge.slot_secret, "other", "live", &sealed).is_err(), "another network");
    assert!(open(&keys.bridge.slot_secret, "main", "file|x.example.org|4", &sealed).is_err(), "another question");
    assert!(open(&keys.bridge.slot_secret, "main", "live", &sealed[..20]).is_err());
}

#[test]
fn a_question_is_read_from_the_path_and_anything_else_is_none() {
    let key = hex(&vec![7u8; Suite::DEFAULT.slot_public_bytes()]);
    let live = question(&format!("{PREFIX}main/{key}/live")).unwrap();
    assert_eq!((live.network.as_str(), live.what), ("main", What::Live));
    let file = question(&format!("{PREFIX}main/{key}/file/{HOST}/12")).unwrap();
    assert_eq!(file.what, What::File { host: HOST.to_string(), version: 12 });
    for bad in [format!("{PREFIX}main/abcd/live"), format!("{PREFIX}ma in/{key}/live"), format!("{PREFIX}main/{key}/file/../12"), format!("{PREFIX}main/{key}/file/{HOST}/x"), format!("{PREFIX}main/{key}/other")] {
        assert!(question(&bad).is_none(), "{bad}");
    }
    assert!(answer(&Store::new("/nonexistent"), "/index.html", None, &mut OsRng, NOW).is_none());
}

#[test]
fn a_server_that_was_off_takes_the_newer_live_version_from_its_peer() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b) = two(&dir);
    let keys = keyset();
    deploy(&dir, &a, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &b, &keys, 1, b"<h1>one</h1>");
    // b was off: the deploy of version 2 reached a only.
    deploy(&dir, &a, &keys, 2, b"<h1>two</h1>");
    let (key_a, key_b) = (a.bridge_public().unwrap(), b.bridge_public().unwrap());
    assert_eq!(live_text(&a, "main", &key_b, B), "", "the owner gave the site to each of the two alone");
    on_main(&[&a, &b], &keys, crate::plan::Mode::Auto);
    assert!(live_text(&a, "main", &key_b, B).contains(&format!("{HOST} 2\n")));
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone()), (B.parse().unwrap(), b.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let limits = Limits::default();
    let lines = CatchUp { store: &b, limits: &limits, transport: &net }.look(NOW);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with(&format!("{HOST}: version 2 taken from a")), "{lines:?}");
    assert_eq!(live_of(&b.site(HOST).unwrap()).unwrap().0, 2);
    // b kept the signed file too, so a third server could take it from b.
    assert!(live_text(&b, "main", &key_a, A).contains(&format!("{HOST} 2\n")));
    // Up to date: the next round asks for the list and takes nothing.
    assert!(CatchUp { store: &b, limits: &limits, transport: &net }.look(NOW).is_empty());
    assert!(net.asked.lock().unwrap().iter().all(|url| url.starts_with(&format!("http://{A}/"))), "b never asks itself");
}

#[test]
fn a_file_of_another_publisher_is_refused_as_a_push_is() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b) = two(&dir);
    let mine = keyset();
    deploy(&dir, &b, &mine, 1, b"<h1>mine</h1>");
    deploy(&dir, &a, &keyset(), 5, b"<h1>stranger</h1>");
    on_main(&[&a, &b], &mine, crate::plan::Mode::Auto);
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW);
    assert!(lines.len() == 1 && lines[0].contains("version 5 of a refused") && lines[0].contains("pinned"), "{lines:?}");
    assert_eq!(live_of(&b.site(HOST).unwrap()).unwrap().0, 1, "the site keeps its version");
}

#[test]
fn a_question_from_a_stranger_or_from_another_address_is_refused() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b) = two(&dir);
    let keys = keyset();
    deploy(&dir, &a, &keys, 1, b"<h1>one</h1>");
    on_main(&[&a], &keys, crate::plan::Mode::Auto);
    let member = hex(&b.bridge_public().unwrap());
    let stranger = hex(&keyset().bridge.announced_public().unwrap());
    let ask = |key: &str, from: &str| answer(&a, &format!("{PREFIX}main/{key}/live"), Some(from.parse().unwrap()), &mut OsRng, NOW).unwrap().status;
    assert_eq!(ask(&member, B), 200);
    assert_eq!(ask(&member, "198.51.100.9"), 403, "the key of b from an address that is not b's");
    assert_eq!(ask(&stranger, B), 403, "a key that is no member");
    let whole = |network: &str, key: &str| {
        let answer = answer(&a, &format!("{PREFIX}{network}/{key}/live"), Some(B.parse().unwrap()), &mut OsRng, NOW).unwrap();
        let http::Body::Bytes(body) = answer.body else { panic!("no body") };
        (answer.status, body)
    };
    assert_eq!(whole("nope", &stranger), whole("main", &stranger), "a stranger does not hear in which networks this server is");
    let file = |version: u64| answer(&a, &format!("{PREFIX}main/{member}/file/{HOST}/{version}"), Some(B.parse().unwrap()), &mut OsRng, NOW).unwrap().status;
    assert_eq!((file(1), file(2)), (200, 404), "only the live version is handed out");
}

#[test]
fn a_site_that_no_publisher_is_pinned_to_takes_nothing_from_a_peer() {
    let dir = TempDir::new("azproxy-catchup");
    let (_, b) = two(&dir);
    b.ensure_site(HOST).unwrap();
    // The other server is in the hands of a stranger: it names a version of a site that the owner did not put on the network.
    struct Says(Vec<u8>);
    impl Transport for Says {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            if !call.url.ends_with("/live") {
                return Err("nothing comes".to_string());
            }
            Ok(HttpReply { status: 200, headers: Vec::new(), body: seal(&self.0, "main", "live", format!("{HOST} 1\n").as_bytes(), &mut OsRng).unwrap() })
        }
    }
    let net = Says(b.bridge_public().unwrap());
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW);
    assert!(lines.len() == 1 && lines[0].contains("no publisher is pinned"), "{lines:?}");
    assert!(live_of(&b.site(HOST).unwrap()).is_none());
}

#[test]
fn a_version_that_waits_for_a_rollout_is_fetched_once() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b) = two(&dir);
    let keys = keyset();
    deploy(&dir, &a, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &b, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &a, &keys, 2, b"<h1>two</h1>");
    on_main(&[&a, &b], &keys, crate::plan::Mode::Staged);
    let site = b.site(HOST).unwrap();
    crate::plan::Plan::update(&site, |plan| {
        plan.mode = crate::plan::Mode::Staged;
        Ok(())
    })
    .unwrap();
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let limits = Limits::default();
    let look = || CatchUp { store: &b, limits: &limits, transport: &net }.look(NOW);
    let first = look();
    assert!(first.len() == 1 && first[0].contains("version 2 taken from a"), "{first:?}");
    assert_eq!(live_of(&site).unwrap().0, 1, "the mode staged keeps the new version until a rollout names it");
    assert!(look().is_empty() && look().is_empty(), "nothing more to say about a version that is kept");
    let files = net.asked.lock().unwrap().iter().filter(|url| url.ends_with(&format!("/file/{HOST}/2"))).count();
    assert_eq!(files, 1, "the file is fetched once, not at every look");
}

/// [`Net`] in which something happens to the server that asks while the file is on its way.
struct Meanwhile<'a> {
    net: Net,
    happens: &'a (dyn Fn() + Sync),
}

impl Transport for Meanwhile<'_> {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let reply = self.net.send(call);
        if call.url.contains("/file/") {
            (self.happens)();
        }
        reply
    }
}

/// A member that a stranger took over says it has a new version, sends slowly, and ends with a file of its own when the owner has removed the
/// site: without a pin the first publisher that comes would own the site.
#[test]
fn a_site_that_is_removed_while_its_file_is_on_the_way_stays_removed() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b) = two(&dir);
    let mine = keyset();
    deploy(&dir, &b, &mine, 1, b"<h1>mine</h1>");
    deploy(&dir, &a, &keyset(), 5, b"<h1>stranger</h1>");
    on_main(&[&a, &b], &mine, crate::plan::Mode::Auto);
    let site = b.site(HOST).unwrap();
    let net = || Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let removed = dir.path().join("removed");
    let remove = || std::fs::rename(site.root(), &removed).unwrap();
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &Meanwhile { net: net(), happens: &remove } }.look(NOW);
    assert!(lines.len() == 1 && lines[0].contains("was taken away while the file was on its way"), "{lines:?}");
    assert!(!site.root().exists(), "no folder is made for a site that is gone");
    // Removed and made again, empty: it has no pin yet, and a peer is not the one who says whose it is.
    std::fs::rename(&removed, site.root()).unwrap();
    let away = dir.path().join("away");
    let again = || {
        std::fs::rename(site.root(), &away).unwrap();
        site.ensure().unwrap();
    };
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &Meanwhile { net: net(), happens: &again } }.look(NOW);
    assert!(lines.len() == 1 && lines[0].contains("made again"), "{lines:?}");
    assert!(live_of(&site).is_none() && crate::status::load_publisher(&site).unwrap().is_none(), "nothing is live and nobody is pinned");
}

/// A peer names one site in line after line and never sends its file.
#[test]
fn a_peer_is_asked_for_a_site_once_in_a_look() {
    struct Again {
        key: Vec<u8>,
        files: Mutex<usize>,
    }
    impl Transport for Again {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            if call.url.contains("/file/") {
                *self.files.lock().unwrap() += 1;
                return Err("nothing comes".to_string());
            }
            let text = format!("{HOST} 7\n").repeat(50) + &format!("{HOST} 8\n");
            Ok(HttpReply { status: 200, headers: Vec::new(), body: seal(&self.key, "main", "live", text.as_bytes(), &mut OsRng).unwrap() })
        }
    }
    let dir = TempDir::new("azproxy-catchup");
    let (_, b) = two(&dir);
    deploy(&dir, &b, &keyset(), 1, b"<h1>one</h1>");
    let net = Again { key: b.bridge_public().unwrap(), files: Mutex::new(0) };
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW);
    assert_eq!((*net.files.lock().unwrap(), lines.len()), (1, 1), "{lines:?}");
}

/// Looks come every full minute or so: the site that has the first turn is not always the same one.
#[test]
fn each_site_has_the_first_turn_in_some_look() {
    for sites in [2usize, 3, 10, 60] {
        let first: std::collections::BTreeSet<usize> = (0..2_000).map(|look| turn(NOW + look * 60) % sites).collect();
        assert_eq!(first.len(), sites);
    }
}

/// The peer says that a site has settings (who may see it), and they do not come: its version is not taken, or a page that is for some would be
/// open to all. The peer names them after the version here, and each look begins at another line.
#[test]
fn a_version_is_not_taken_while_the_settings_of_its_site_do_not_come() {
    struct Told {
        key: Vec<u8>,
        asked: Mutex<Vec<String>>,
    }
    impl Transport for Told {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            self.asked.lock().unwrap().push(call.url.rsplit('/').find(|part| ["live", "sites", "access", "file", "pauses", "releases", "release"].contains(part)).unwrap().to_string());
            let (question, text) = match call.url.rsplit('/').next().unwrap() {
                "live" => ("live", format!("{HOST} 7\naccess {HOST} 00\n")),
                "releases" => ("releases", format!("{HOST} {NOW} -\n")),
                "pauses" => ("pauses", String::new()),
                _ => return Err("nothing comes".to_string()),
            };
            Ok(HttpReply { status: 200, headers: Vec::new(), body: seal(&self.key, "main", question, text.as_bytes(), &mut OsRng).unwrap() })
        }
    }
    let dir = TempDir::new("azproxy-catchup");
    let (_, b) = two(&dir);
    deploy(&dir, &b, &keyset(), 1, b"<h1>one</h1>");
    for look in 0..12 {
        let net = Told { key: b.bridge_public().unwrap(), asked: Mutex::new(Vec::new()) };
        let _ = CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW + look * 60);
        assert_eq!(*net.asked.lock().unwrap(), ["live", "sites", "access", "pauses", "releases"], "neither the version nor the release");
    }
}

/// Two servers with one site in the mode staged, version 1 live on both; the owner's keys.
fn staged_two(dir: &TempDir) -> (Store, Store, Keyset, azul_crypto::sig::SigningKeys) {
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let (a, b) = (server(dir, "a", &public), server(dir, "b", &public));
    let member = |name: &str, store: &Store, address: &str| Member { name: name.to_string(), id: fingerprint(&store.bridge_public().unwrap()), link: crate::fixtures::link_of(store), addresses: vec![address.parse().unwrap()], place: None, port: None };
    let list = ProxyList { network: "main".to_string(), serial: 1, issued: NOW, members: vec![member("a", &a, A), member("b", &b, B)] };
    let signed = sign(&list, &owner, NOW, &mut OsRng).unwrap();
    let keys = keyset();
    for store in [&a, &b] {
        take_list(store, &signed, NOW).unwrap();
        deploy(dir, store, &keys, 1, b"<h1>one</h1>");
        set_plan(store, |plan| plan.mode = crate::plan::Mode::Staged);
    }
    (a, b, keys, owner)
}

fn set_plan(proxy: &Store, change: impl FnOnce(&mut crate::plan::Plan)) {
    crate::plan::Plan::update(&proxy.site(HOST).unwrap(), |plan| {
        change(plan);
        Ok(())
    })
    .unwrap();
}

fn root_of(proxy: &Store, version: u64) -> [u8; 32] {
    let name = proxy.site(HOST).unwrap().versions().into_iter().find(|name| name.starts_with(&format!("{version:020}-"))).unwrap();
    azlin_sdt::text::unhex::<32>(name.split_once('-').unwrap().1).unwrap()
}

/// Version 2 reaches `a` alone and is live there, as a rollout record for `a` makes it.
fn two_is_live_on_a(dir: &TempDir, a: &Store, keys: &Keyset) -> [u8; 32] {
    deploy(dir, a, keys, 2, b"<h1>two</h1>");
    let two = root_of(a, 2);
    set_plan(a, |plan| plan.rollout = Some(crate::plan::Rollout { new: two, old: None, percent: 100, issued: NOW }));
    let name = a.site(HOST).unwrap().version_dir(&two).unwrap().file_name().unwrap().to_string_lossy().to_string();
    a.site(HOST).unwrap().set_current(&name).unwrap();
    two
}

#[test]
fn a_server_that_was_off_shows_what_the_owner_released_on_the_network() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, keys, owner) = staged_two(&dir);
    let two = two_is_live_on_a(&dir, &a, &keys);
    let release = released::Release { network: "main".to_string(), host: HOST.to_string(), new: two, old: None, percent: 100, database: released::Database::NotOnAFile, issued: NOW };
    released::apply(&a, &released::sign(&release, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let limits = Limits::default();
    let look = || CatchUp { store: &b, limits: &limits, transport: &net }.look(NOW);
    let lines = look();
    assert!(lines.len() == 3 && lines[0].contains("release of site.example.org") && lines[1].contains("version 2 taken from a") && lines[2].contains("is followed"), "{lines:?}");
    let plan = crate::plan::Plan::load(&b.site(HOST).unwrap()).unwrap();
    assert_eq!(plan.rollout.map(|rollout| (rollout.new, rollout.percent, rollout.issued)), Some((two, 100, NOW)), "the loop of the site makes it live now");
    // Nothing more is asked for: neither the file nor the release.
    net.asked.lock().unwrap().clear();
    assert!(look().is_empty());
    assert!(net.asked.lock().unwrap().iter().all(|url| ["/live", "/sites", "/pauses", "/releases"].iter().any(|end| url.ends_with(end))), "{:?}", net.asked.lock().unwrap().len());
}

#[test]
fn a_server_that_was_off_hears_of_a_pause_and_of_its_end_and_only_from_a_member() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, _, owner) = staged_two(&dir);
    let say = |store: &Store, paused: bool, issued: u64| {
        let word = crate::pause::Pause { network: "main".to_string(), host: HOST.to_string(), paused, issued };
        crate::pause::accept(store, &crate::pause::sign(&word, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    };
    let limits = Limits::default();
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let look = || CatchUp { store: &b, limits: &limits, transport: &net }.look(NOW);
    say(&a, true, NOW - 10);
    let lines = look();
    assert!(lines.len() == 1 && lines[0].contains("is paused") && lines[0].contains("heard from a"), "{lines:?}");
    assert_eq!(crate::pause::since(b.root(), HOST), Some(NOW - 10));
    assert!(look().is_empty(), "nothing new");
    say(&a, false, NOW - 5);
    assert!(look()[0].contains("goes on") && crate::pause::since(b.root(), HOST).is_none());
    // b hears something later from the owner himself: what a still has does not take it back
    say(&b, true, NOW - 1);
    assert!(look().is_empty() && crate::pause::since(b.root(), HOST).is_some());
    // whoever asks from another address gets nothing
    let key = hex(&b.bridge_public().unwrap());
    for what in ["pauses".to_string(), format!("pause/{HOST}")] {
        let path = format!("{PREFIX}main/{key}/{what}");
        assert_eq!(answer(&a, &path, Some(B.parse().unwrap()), &mut OsRng, NOW).unwrap().status, 200, "{what}");
        assert_eq!(answer(&a, &path, Some("198.51.100.9".parse().unwrap()), &mut OsRng, NOW).unwrap().status, 403, "{what}");
    }
}

/// `azproxy deploy --percent 100 --proxy a`: the owner tries a version on one server. The others fetch it and show nothing of it.
#[test]
fn a_version_that_the_owner_tries_on_one_server_stays_there() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, keys, _) = staged_two(&dir);
    two_is_live_on_a(&dir, &a, &keys);
    on_main(&[&a, &b], &keys, crate::plan::Mode::Staged);
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW);
    assert!(lines.len() == 1 && lines[0].contains("version 2 taken from a"), "{lines:?}");
    assert_eq!(crate::plan::Plan::load(&b.site(HOST).unwrap()).unwrap().rollout, None);
    assert_eq!(live_of(&b.site(HOST).unwrap()).unwrap().0, 1);
}

/// The site was released while it lived on a file, and the owner gave `a` the address of a database after that.
#[test]
fn a_release_from_before_the_address_starts_no_new_server_on_a_file() {
    use released::Database;
    let address = crate::fixtures::database_of_an_app();
    for (address, says) in [(None, Database::OnAFile), (Some(address), Database::NotOnAFile)] {
        let dir = TempDir::new("azproxy-catchup");
        let (a, b, keys, owner) = staged_two(&dir);
        let two = two_is_live_on_a(&dir, &a, &keys);
        let release = released::Release { network: "main".to_string(), host: HOST.to_string(), new: two, old: None, percent: 100, database: Database::OnAFile, issued: NOW };
        released::apply(&a, &released::sign(&release, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
        if let Some(address) = &address {
            crate::relay::store::save_config(&a.site(HOST).unwrap().relay_dir(), address).unwrap();
        }
        let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
        let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW);
        assert!(lines.iter().any(|line| line.contains("release of site.example.org")), "{lines:?}");
        // The order of the owner comes over in both cases: a server that lives on a file already goes by it.
        assert_eq!(released::held(b.root(), HOST), Some(release));
        assert_eq!(released::database_of(b.root(), HOST), says);
    }
}

/// A member that a stranger took over writes a release of its own into its folder.
#[test]
fn a_member_cannot_release_anything_itself() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, keys, _) = staged_two(&dir);
    let two = two_is_live_on_a(&dir, &a, &keys);
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let release = released::Release { network: "main".to_string(), host: HOST.to_string(), new: two, old: None, percent: 100, database: released::Database::NotOnAFile, issued: NOW };
    std::fs::create_dir_all(released::dir(a.root())).unwrap();
    std::fs::write(released::dir(a.root()).join(format!("{HOST}.txt")), released::sign(&release, &stranger, NOW, &mut OsRng).unwrap()).unwrap();
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW);
    assert!(lines.iter().any(|line| line.contains("releases of a that are refused: 1") && line.contains("does not verify")), "{lines:?}");
    assert_eq!(crate::plan::Plan::load(&b.site(HOST).unwrap()).unwrap().rollout, None);
    assert!(released::held(b.root(), HOST).is_none());
}

#[test]
fn the_questions_about_releases_are_read_from_the_path_and_answered_to_members_only() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, _, _) = staged_two(&dir);
    let key = hex(&b.bridge_public().unwrap());
    assert_eq!(question(&format!("{PREFIX}main/{key}/releases")).unwrap().what, What::Releases);
    assert_eq!(question(&format!("{PREFIX}main/{key}/release/{HOST}")).unwrap().what, What::Release { host: HOST.to_string() });
    assert!(question(&format!("{PREFIX}main/{key}/release/../x")).is_none());
    let ask = |key: &str, what: &str, from: &str| answer(&a, &format!("{PREFIX}main/{key}/{what}"), Some(from.parse().unwrap()), &mut OsRng, NOW).unwrap().status;
    assert_eq!((ask(&key, "releases", B), ask(&key, "releases", "198.51.100.9")), (200, 403));
    assert_eq!(ask(&key, &format!("release/{HOST}"), B), 404, "a server that holds none says so");
    let stranger = hex(&keyset().bridge.announced_public().unwrap());
    assert_eq!(ask(&stranger, "releases", B), 403);
}

/// A member that a stranger took over names one site in line after line, with a time that no release can have, and answers with nothing or with
/// an old text: it is asked once in a look, and the log has one line.
#[test]
fn a_peer_is_asked_for_a_release_once_in_a_look_and_refusals_are_one_line() {
    struct Again {
        key: Vec<u8>,
        asked: Mutex<usize>,
        text: Option<String>,
    }
    impl Transport for Again {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            let (question, text) = match call.url.split("/release/").nth(1) {
                Some(host) => {
                    *self.asked.lock().unwrap() += 1;
                    (format!("release|{host}"), self.text.clone().ok_or("nothing comes")?)
                }
                None if call.url.ends_with("/releases") => ("releases".to_string(), (0..200).map(|at| format!("{HOST} {} -\n", u64::MAX - at)).collect()),
                None => ("live".to_string(), String::new()),
            };
            Ok(HttpReply { status: 200, headers: Vec::new(), body: seal(&self.key, "main", &question, text.as_bytes(), &mut OsRng).unwrap() })
        }
    }
    let dir = TempDir::new("azproxy-catchup");
    let (_, b, _, _) = staged_two(&dir);
    for (text, said) in [(None, 0), (Some("nothing that is signed\n".to_string()), 1)] {
        let net = Again { key: b.bridge_public().unwrap(), asked: Mutex::new(0), text };
        let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW);
        assert_eq!((*net.asked.lock().unwrap(), lines.len()), (1, said), "{lines:?}");
        assert!(lines.iter().all(|line| line.starts_with("releases of a that are refused: 1. site.example.org: ")), "{lines:?}");
    }
}

/// The owner removed the site on the network while `a` was off, and makes it again: `a` still has the release and the version of before.
#[test]
fn a_site_that_is_made_again_does_not_get_the_release_from_before_its_removal() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, keys, owner) = staged_two(&dir);
    let two = two_is_live_on_a(&dir, &a, &keys);
    let release = |issued: u64| released::sign(&released::Release { network: "main".to_string(), host: HOST.to_string(), new: two, old: None, percent: 100, database: released::Database::NotOnAFile, issued }, &owner, NOW, &mut OsRng).unwrap();
    released::apply(&a, &release(NOW), NOW).unwrap();
    released::forget(&b, HOST, NOW + 60).unwrap();
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let look = || CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW + 100);
    let lines = look();
    assert!(lines.len() == 1 && lines[0].contains("version 2 taken from a"), "{lines:?}");
    assert!(released::held(b.root(), HOST).is_none() && crate::plan::Plan::load(&b.site(HOST).unwrap()).unwrap().rollout.is_none(), "it waits for the owner");
    // What the owner releases after that is followed.
    released::apply(&a, &release(NOW + 90), NOW + 90).unwrap();
    assert!(look().iter().any(|line| line.contains("is followed")));
}

/// The owner released version 2 and took it back. One server does not say so (a stranger has it), another one does: a server that was off never
/// shows version 2, whoever is asked first.
#[test]
fn a_version_that_was_taken_back_is_not_shown_while_the_other_peers_are_still_to_be_asked() {
    const C: &str = "203.0.113.3";
    let dir = TempDir::new("azproxy-catchup");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let (a, b, c) = (server(&dir, "a", &public), server(&dir, "b", &public), server(&dir, "c", &public));
    let member = |name: &str, store: &Store, address: &str| Member { name: name.to_string(), id: fingerprint(&store.bridge_public().unwrap()), link: crate::fixtures::link_of(store), addresses: vec![address.parse().unwrap()], place: None, port: None };
    let list = ProxyList { network: "main".to_string(), serial: 1, issued: NOW, members: vec![member("a", &a, A), member("b", &b, B), member("c", &c, C)] };
    let signed = sign(&list, &owner, NOW, &mut OsRng).unwrap();
    let keys = keyset();
    for store in [&a, &b, &c] {
        take_list(store, &signed, NOW).unwrap();
        deploy(&dir, store, &keys, 1, b"<h1>one</h1>");
        set_plan(store, |plan| plan.mode = crate::plan::Mode::Staged);
    }
    let one = root_of(&a, 1);
    let two = two_is_live_on_a(&dir, &a, &keys);
    deploy(&dir, &c, &keys, 2, b"<h1>two</h1>");
    let release = |percent: u8, issued: u64| released::Release { network: "main".to_string(), host: HOST.to_string(), new: two, old: Some(one), percent, database: released::Database::NotOnAFile, issued };
    released::apply(&a, &released::sign(&release(100, NOW), &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    released::apply(&c, &released::sign(&release(0, NOW + 1), &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone()), (C.parse().unwrap(), c.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW);
    assert_eq!(released::held(b.root(), HOST).map(|held| (held.percent, held.issued)), Some((0, NOW + 1)));
    assert!(!lines.iter().any(|line| line.contains("is followed (100 of 100")), "version 2 was never followed: {lines:?}");
    let asked = net.asked.lock().unwrap().clone();
    let (last_release, first_file) = (asked.iter().rposition(|url| url.contains("/release")).unwrap(), asked.iter().position(|url| url.contains("/file/")));
    assert!(first_file.is_none_or(|file| last_release < file), "every word comes before the first file: {asked:?}");
    let plan = crate::plan::Plan::load(&b.site(HOST).unwrap()).unwrap();
    assert!(plan.rollout.is_none_or(|rollout| rollout.percent == 0 || rollout.new == one));
}

/// The owner took version 2 back. `b` still takes every version at once, for it did not hear that the site is staged, and a server in the hands
/// of a stranger says that version 2 is live.
#[test]
fn a_version_that_the_owner_took_back_is_not_taken_in_the_mode_auto_either() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, keys, owner) = staged_two(&dir);
    set_plan(&b, |plan| plan.mode = crate::plan::Mode::Auto);
    let one = root_of(&a, 1);
    let two = two_is_live_on_a(&dir, &a, &keys);
    on_main(&[&a, &b], &keys, crate::plan::Mode::Staged);
    let back = released::Release { network: "main".to_string(), host: HOST.to_string(), new: two, old: Some(one), percent: 0, database: released::Database::NotOnAFile, issued: NOW };
    released::accept(&b, &released::sign(&back, &owner, NOW, &mut OsRng).unwrap(), NOW, 30).unwrap();
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let look = |now: u64| CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(now);
    let lines = look(NOW);
    assert!(lines.iter().any(|line| line.contains("the owner took this version back")), "{lines:?}");
    assert_eq!(live_of(&b.site(HOST).unwrap()).unwrap().0, 1);
    // A refused file is not sent again every minute.
    net.asked.lock().unwrap().clear();
    assert!(look(NOW + 60).is_empty() && !net.asked.lock().unwrap().iter().any(|url| url.contains("/file/")));
    assert!(look(NOW + REFUSED_SECONDS).iter().any(|line| line.contains("took this version back")));
}

/// `a` says that the site asks for a sign-in, and its settings do not come. `c`, in the hands of a stranger, says nothing of that.
#[test]
fn a_site_whose_settings_did_not_come_is_taken_from_no_server() {
    const C: &str = "203.0.113.3";
    struct Lost(Net);
    impl Transport for Lost {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            if call.url.contains("/access/") {
                return Err("the line is cut".to_string());
            }
            let mut reply = self.0.send(call)?;
            if call.url.contains(A) && call.url.ends_with("/live") {
                let key = self.0.servers[2].1.bridge_public().unwrap();
                reply.body = seal(&key, "main", "live", format!("access {HOST} 00\n").as_bytes(), &mut OsRng).unwrap();
            }
            Ok(reply)
        }
    }
    let dir = TempDir::new("azproxy-catchup");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let (a, b, c) = (server(&dir, "a", &public), server(&dir, "b", &public), server(&dir, "c", &public));
    let member = |name: &str, store: &Store, address: &str| Member { name: name.to_string(), id: fingerprint(&store.bridge_public().unwrap()), link: crate::fixtures::link_of(store), addresses: vec![address.parse().unwrap()], place: None, port: None };
    let list = ProxyList { network: "main".to_string(), serial: 1, issued: NOW, members: vec![member("a", &a, A), member("b", &b, B), member("c", &c, C)] };
    let signed = sign(&list, &owner, NOW, &mut OsRng).unwrap();
    let keys = keyset();
    for store in [&a, &b, &c] {
        take_list(store, &signed, NOW).unwrap();
        deploy(&dir, store, &keys, 1, b"<h1>one</h1>");
    }
    deploy(&dir, &c, &keys, 2, b"<h1>for some only</h1>");
    on_main(&[&a, &b, &c], &keys, crate::plan::Mode::Auto);
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone()), (C.parse().unwrap(), c.clone()), (B.parse().unwrap(), b.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &Lost(net) }.look(NOW);
    assert!(lines.iter().any(|line| line.contains("did not answer")), "{lines:?}");
    assert_eq!(live_of(&b.site(HOST).unwrap()).unwrap().0, 1, "{lines:?}");
}

/// The text of the owner that the site is one of the network `main`.
fn on_network(keys: &Keyset, owner: &azul_crypto::sig::SigningKeys, change: impl FnOnce(&mut netsite::NetworkSite)) -> String {
    let mut site = netsite::NetworkSite { network: "main".to_string(), host: HOST.to_string(), publisher: keys.owner.publisher(), mode: crate::plan::Mode::Staged, closed: false, approval: None, gone: false, issued: NOW };
    change(&mut site);
    netsite::sign(&site, owner, NOW, &mut OsRng).unwrap()
}

/// `b` as it is when it joins: in the signed list, with no site.
fn without_the_site(b: &Store) {
    crate::control::remove_site(b, HOST, NOW, NOW - 100).unwrap();
    assert!(b.site_names().is_empty());
}

#[test]
fn a_server_that_joins_makes_the_site_and_takes_its_version_and_its_mode() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, keys, owner) = staged_two(&dir);
    without_the_site(&b);
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let look = || CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW);
    assert!(look().is_empty() && b.site_names().is_empty(), "a site that the owner gave to one server stays there");
    netsite::apply(&a, &on_network(&keys, &owner, |_| ()), NOW).unwrap();
    let lines = look();
    assert!(lines.iter().any(|line| line.contains("a new site here")) && lines.iter().any(|line| line.contains("version 1 taken from a (accepted: version 1 is live")), "{lines:?}");
    let site = b.site(HOST).unwrap();
    assert_eq!((live_of(&site).unwrap().0, crate::plan::Plan::load(&site).unwrap().mode), (1, crate::plan::Mode::Staged));
    assert_eq!(crate::status::load_publisher(&site).unwrap(), Some(keys.owner.publisher()));
    net.asked.lock().unwrap().clear();
    assert!(look().is_empty(), "nothing is said twice");
    assert!(!net.asked.lock().unwrap().iter().any(|url| url.contains("/file/") || url.contains("/site/")));
    // and the next version waits for the owner there, as on the others
    two_is_live_on_a(&dir, &a, &keys);
    look();
    assert_eq!(live_of(&site).unwrap().0, 1);
}

/// `a` is in the hands of a stranger and shows an old version; `c` shows the newer one.
#[test]
fn a_new_server_takes_the_highest_version_and_the_next_one_when_that_does_not_come() {
    const C: &str = "203.0.113.3";
    struct Broken(Net);
    impl Transport for Broken {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            if call.url.contains("/file/") && call.url.ends_with("/3") {
                return Err("the line is cut".to_string());
            }
            self.0.send(call)
        }
    }
    let dir = TempDir::new("azproxy-catchup");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let (a, b, c) = (server(&dir, "a", &public), server(&dir, "b", &public), server(&dir, "c", &public));
    let member = |name: &str, store: &Store, address: &str| Member { name: name.to_string(), id: fingerprint(&store.bridge_public().unwrap()), link: crate::fixtures::link_of(store), addresses: vec![address.parse().unwrap()], place: None, port: None };
    let list = ProxyList { network: "main".to_string(), serial: 1, issued: NOW, members: vec![member("a", &a, A), member("b", &b, B), member("c", &c, C)] };
    let signed = sign(&list, &owner, NOW, &mut OsRng).unwrap();
    let keys = keyset();
    for store in [&a, &b, &c] {
        take_list(store, &signed, NOW).unwrap();
    }
    deploy(&dir, &a, &keys, 1, b"<h1>one</h1>");
    deploy(&dir, &c, &keys, 3, b"<h1>three</h1>");
    for store in [&a, &c] {
        netsite::apply(store, &on_network(&keys, &owner, |_| ()), NOW).unwrap();
    }
    let net = || Net { servers: vec![(A.parse().unwrap(), a.clone()), (C.parse().unwrap(), c.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &Broken(net()) }.look(NOW);
    assert!(lines.iter().any(|line| line.contains("version 3 of c did not come")), "{lines:?}");
    assert_eq!(live_of(&b.site(HOST).unwrap()).unwrap().0, 1, "a page is better than none");
    without_the_site(&b);
    let again = on_network(&keys, &owner, |site| site.issued = NOW + 5);
    netsite::apply(&a, &again, NOW).unwrap();
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net() }.look(NOW + 5);
    assert_eq!(live_of(&b.site(HOST).unwrap()).unwrap().0, 3, "{lines:?}");
}

#[test]
fn a_site_for_some_visitors_shows_nothing_on_a_new_server_before_its_settings_are_there() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, keys, owner) = staged_two(&dir);
    without_the_site(&b);
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let look = || CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(NOW);
    // The text is from before the settings, and `a` says that it has some.
    netsite::apply(&a, &on_network(&keys, &owner, |_| ()), NOW).unwrap();
    let file = crate::visitor::access::file(&a.site(HOST).unwrap());
    azdrive_cli::tools::perm::make_private_dir(file.parent().unwrap()).unwrap();
    azdrive_cli::tools::perm::write_file(&file, b"settings that do not name b\n", 0o600, true).unwrap();
    assert_eq!(live_text(&a, "main", &b.bridge_public().unwrap(), B), format!("closed {HOST}\n"), "that it is closed, and no version of it");
    let file_of_one = answer(&a, &format!("{PREFIX}main/{}/file/{HOST}/1", hex(&b.bridge_public().unwrap())), Some(B.parse().unwrap()), &mut OsRng, NOW).unwrap();
    assert_eq!(file_of_one.status, 404);
    let lines = look();
    assert_eq!(lines.iter().filter(|line| line.contains("only some visitors may see it")).count(), 1, "{lines:?}");
    assert!(b.site_names() == [HOST] && live_of(&b.site(HOST).unwrap()).is_none());
    assert!(look().is_empty(), "said once, not at every look");
    assert!(!net.asked.lock().unwrap().iter().any(|url| url.contains("/file/")));
    // The text says so too, for servers that say nothing.
    std::fs::remove_file(&file).unwrap();
    netsite::apply(&a, &on_network(&keys, &owner, |site| (site.closed, site.issued) = (true, NOW + 1)), NOW).unwrap();
    look();
    assert!(live_of(&b.site(HOST).unwrap()).is_none());
}

#[test]
fn a_site_that_the_owner_took_from_the_network_goes_from_a_server_that_was_off_and_does_not_come_back() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, keys, owner) = staged_two(&dir);
    for store in [&a, &b] {
        netsite::apply(store, &on_network(&keys, &owner, |_| ()), NOW).unwrap();
    }
    // b is off, and the owner removes the site everywhere
    crate::control::remove_site(&a, HOST, NOW, NOW + 10).unwrap();
    netsite::apply(&a, &on_network(&keys, &owner, |site| (site.gone, site.issued) = (true, NOW + 11)), NOW).unwrap();
    // a new server asks b first, which still has it
    let net = |of: &Store, address: &str, from: &str| Net { servers: vec![(address.parse().unwrap(), of.clone())], from: from.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let lines = CatchUp { store: &a, limits: &Limits::default(), transport: &net(&b, B, A) }.look(NOW + 12);
    assert!(lines.is_empty() && a.site_names().is_empty(), "b does not bring it back: {lines:?}");
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net(&a, A, B) }.look(NOW + 12);
    assert!(lines.iter().any(|line| line.contains("took it away from the network main")) && b.site_names().is_empty(), "{lines:?}");
    assert!(b.sites_dir().join(".removed").is_dir(), "the folder is kept");
    // The owner puts another site of that name on b: the word from before is over.
    deploy(&dir, &b, &keys, 4, b"<h1>new</h1>");
    let lines = CatchUp { store: &b, limits: &Limits::default(), transport: &net(&a, A, B) }.look(NOW + 13);
    assert!(lines.is_empty() && b.site_names() == [HOST], "{lines:?}");
}

/// A file that is refused is not sent again every minute.
#[test]
fn a_version_that_was_refused_is_asked_for_again_hours_later() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, keys, _) = staged_two(&dir);
    on_main(&[&a, &b], &keys, crate::plan::Mode::Staged);
    let other = keyset();
    std::fs::remove_file(a.site(HOST).unwrap().publisher_file()).unwrap();
    set_plan(&a, |plan| plan.mode = crate::plan::Mode::Auto);
    deploy(&dir, &a, &other, 5, b"<h1>of somebody else</h1>");
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let files = |now: u64| {
        net.asked.lock().unwrap().clear();
        let _ = CatchUp { store: &b, limits: &Limits::default(), transport: &net }.look(now);
        net.asked.lock().unwrap().iter().filter(|url| url.contains("/file/")).count()
    };
    assert_eq!((files(NOW), files(NOW + 60), files(NOW + REFUSED_SECONDS)), (1, 0, 1));
}

/// The certificate goes from `a` to a server that has none, and the renewed one after it.
#[test]
fn a_certificate_and_its_renewal_reach_the_other_servers() {
    let dir = TempDir::new("azproxy-catchup");
    let (a, b, keys, owner) = staged_two(&dir);
    let limits = Limits::default();
    let one = crate::pki::make_with(&[HOST], (NOW - 86_400, NOW + 10 * 86_400), 1, 2);
    let two = crate::pki::make_with(&[HOST], (NOW - 86_400, NOW + 25 * 86_400), 1, 3);
    let blocks = |pem: &[u8]| -> Vec<String> { String::from_utf8(pem.to_vec()).unwrap().split_inclusive("-----END CERTIFICATE-----\n").map(str::to_string).collect() };
    // the renewal comes with the same certificate of the authority
    let renewed = [blocks(&two.chain_pem)[0].clone(), blocks(&one.chain_pem)[1].clone()].concat();
    let put = |store: &Store, chain: &[u8], key: &[u8]| {
        let site = store.site(HOST).unwrap();
        azdrive_cli::tools::perm::make_private_dir(&site.tls_dir()).unwrap();
        azdrive_cli::tools::perm::write_file(&site.bundle_file(), &crate::certs::join_bundle(chain, key), 0o600, true).unwrap();
    };
    let certificates = |store: &Store| crate::certs::Keeper::new(std::sync::Arc::new(crate::tls::Certificates::new()), crate::tls::Policy::Hybrid, HOST.to_string()).look(&store.site(HOST).unwrap(), &limits, NOW).0;
    put(&a, &one.chain_pem, &one.key_pem);
    let shown = certificates(&a).sha256;
    assert_eq!(certificates(&b).state, crate::certs::State::SelfSigned);
    let net = Net { servers: vec![(A.parse().unwrap(), a.clone())], from: B.parse().unwrap(), asked: Mutex::new(Vec::new()) };
    let look = || CatchUp { store: &b, limits: &limits, transport: &net }.look(NOW);
    assert!(look().is_empty(), "the owner did not put the site on the network: its key stays");
    netsite::apply(&a, &on_network(&keys, &owner, |_| ()), NOW).unwrap();
    let lines = look();
    assert!(lines.iter().any(|line| line.contains("certificate") && line.contains("10 days left") && line.ends_with("from a")), "{lines:?}");
    assert_eq!(certificates(&b).sha256, shown);
    assert!(look().is_empty());
    put(&a, renewed.as_bytes(), &two.key_pem);
    certificates(&a);
    assert!(look().iter().any(|line| line.contains("25 days left")));
    assert_eq!(certificates(&b).sha256, certificates(&a).sha256);
    // One of another authority that ends later is not as good.
    let stranger = crate::pki::make_with(&[HOST], (NOW - 86_400, NOW + 900 * 86_400), 7, 8);
    put(&a, &stranger.chain_pem, &stranger.key_pem);
    certificates(&a);
    let lines = look();
    assert!(lines.len() == 1 && lines[0].contains("is refused"), "{lines:?}");
    assert_ne!(certificates(&b).sha256, certificates(&a).sha256);
    assert!(look().is_empty(), "said once");
}
