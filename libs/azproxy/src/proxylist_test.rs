use std::sync::Mutex;

use azul_crypto::rng::OsRng;
use azul_storage::{testing::TempDir, HttpReply};

use super::*;
use crate::{
    commands,
    control::{trust, Trusted},
    fixtures::link,
    mesh::Resolve,
    records::{fingerprint, generate_control_key, public_text},
};

const NOW: u64 = 1_800_000_000;

fn member(name: &str, byte: u8) -> Member {
    Member { name: name.to_string(), id: hex(&[byte; 16]), link: link(byte), addresses: vec![format!("203.0.113.{byte}").parse().unwrap()], place: None, port: None }
}

fn list(serial: u64, members: Vec<Member>) -> ProxyList {
    ProxyList { network: "main".to_string(), serial, issued: NOW, members }
}

/// A server with its key that trusts the control key `public`.
fn server(dir: &TempDir, name: &str, public: &VerifyKeys) -> Store {
    let store = Store::new(dir.path().join(name));
    commands::keygen(store.root(), &mut Vec::new()).unwrap();
    assert_eq!(trust(&store, &public_text(public), false).unwrap(), Trusted::Set);
    store
}

#[test]
fn a_list_is_written_and_read_the_one_way() {
    let mut fra = member("fra1", 1);
    fra.addresses.push("2001:db8::10".parse().unwrap());
    fra.place = Some(Position::parse("50.11,8.68", Some("Frankfurt am Main")).unwrap());
    let one = list(4, vec![fra, member("sfo1", 2)]);
    let body = one.body();
    assert_eq!(body.lines().nth(4).unwrap(), format!("proxy fra1 id {} link {} addr 203.0.113.1 addr 2001:db8::10 place 50.11,8.68 label Frankfurt am Main", hex(&[1; 16]), hex(&[1; 48])));
    assert_eq!(ProxyList::parse_body(&body).unwrap(), one);
}

#[test]
fn a_body_that_is_not_the_one_way_is_refused_with_the_part_named() {
    let good = list(1, vec![member("a", 1), member("b", 2)]).body();
    let cases: Vec<(String, &str)> = vec![
        (good.replace("serial 1", "serial x"), "serial"),
        (good.replace("network main", "network a b"), "network"),
        (good.replace("proxy a id", "proxy a  id"), "name"),
        (format!("{good}proxy c id {} link {} label Somewhere\n", hex(&[3; 16]), hex(&[3; 48])), "label and no place"),
        (format!("{good}proxy c id {} link {} addr 1.2.3.4 addr 1.2.3.4\n", hex(&[3; 16]), hex(&[3; 48])), "twice"),
        (format!("{good}proxy c id {} link {} addr nowhere\n", hex(&[3; 16]), hex(&[3; 48])), "no address"),
        (format!("{good}proxy c id {} link {}\n", hex(&[1; 16]), hex(&[3; 48])), "another server"),
        (format!("{good}proxy c id {} link {}\n", hex(&[3; 16]), hex(&[1; 48])), "another server"),
        (format!("{good}proxy c id {}\n", hex(&[3; 16])), "link HEX"),
        (format!("{good}proxy c id {} link {}\n", hex(&[3; 16]), "AB".repeat(48)), "link id"),
        (format!("{good}proxy 0a id {} link {}\n", hex(&[3; 16]), hex(&[3; 48])).replace("proxy b", "proxy z"), "order"),
        (good.replace(&format!("id {}", hex(&[2; 16])), "id ABCDEF"), "hexadecimal"),
        (good.trim_end().to_string(), "line break"),
        (format!("{good}proxy c id {} link {} place 99,0\n", hex(&[3; 16]), hex(&[3; 48])), "range"),
    ];
    for (text, word) in cases {
        let refusal = ProxyList::parse_body(&text).unwrap_err();
        assert_eq!(refusal.code, "list-malformed", "{text}");
        assert!(refusal.text.contains(word), "{word}: {}", refusal.text);
    }
}

#[test]
fn a_list_over_the_caps_is_refused_before_it_is_read() {
    let many: Vec<Member> = (0..=MAX_PROXIES).map(|at| member(&format!("p{at:03}"), u8::try_from(at % 250).unwrap())).collect();
    let refusal = ProxyList::parse_body(&list(1, many).body()).unwrap_err();
    assert!(refusal.code == "list-too-large" || refusal.code == "list-malformed");
    let huge = "x".repeat(MAX_LIST_BYTES + 1);
    assert_eq!(ProxyList::parse_body(&huge).unwrap_err().code, "list-too-large");
    assert_eq!(split_signed(&huge).unwrap_err().code, "list-too-large");
    let five: Vec<String> = (1..=5).map(|at| format!("addr 203.0.113.{at}")).collect();
    let line = format!("proxy a id {} link {} {}", hex(&[1; 16]), hex(&[1; 48]), five.join(" "));
    assert!(Member::from_line(&line).unwrap_err().text.contains("at most 4 addresses"));
}

#[test]
fn a_signed_list_opens_with_the_owner_key_and_no_other() {
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (other, _) = generate_control_key(&mut OsRng).unwrap();
    let text = sign(&list(3, vec![member("a", 1)]), &secret, NOW, &mut OsRng).unwrap();
    assert_eq!(open(&public, &text, NOW).unwrap().serial, 3);
    assert_eq!(open(&other, &text, NOW).unwrap_err().code, "list-signature");
    // One byte of the body changed: the signature no longer covers it.
    assert_eq!(open(&public, &text.replacen("serial 3", "serial 9", 1), NOW).unwrap_err().code, "list-signature");
    assert_eq!(open(&public, &text, NOW - 2 * MAX_SKEW_SECONDS).unwrap_err().code, "list-future");
    assert_eq!(open(&public, "azproxy-proxy-list 2\n", NOW).unwrap_err().code, "list-malformed");
}

#[test]
fn a_server_takes_a_higher_serial_keeps_the_same_and_refuses_older_and_twins() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let two = sign(&list(2, vec![member("a", 1)]), &secret, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &two, NOW).unwrap(), Taken::New { network: "main".to_string(), serial: 2, was: None });
    assert_eq!(accept(&store, &two, NOW).unwrap(), Taken::Same { network: "main".to_string(), serial: 2 });
    let one = sign(&list(1, vec![member("a", 1), member("b", 2)]), &secret, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &one, NOW).unwrap_err().code, "list-older");
    let twin = sign(&list(2, vec![member("a", 1), member("b", 2)]), &secret, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &twin, NOW).unwrap_err().code, "list-conflict");
    let three = sign(&list(3, vec![member("a", 1), member("b", 2)]), &secret, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &three, NOW).unwrap(), Taken::New { network: "main".to_string(), serial: 3, was: Some(2) });
    assert_eq!(held(store.root(), "main").unwrap().unwrap().members.len(), 2);
    assert_eq!(networks(store.root()), vec!["main".to_string()]);
}

#[test]
fn a_damaged_list_gives_way_to_the_next_one_of_the_owner_and_to_no_other() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let two = || vec![member("a", 1), member("b", 2)];
    perm::make_private_dir(&super::dir(store.root())).unwrap();
    std::fs::write(file(store.root(), "main"), "azproxy-proxy-list x\n").unwrap();
    assert!(matches!(kept(store.root(), "main").unwrap(), Kept::Damaged(_)) && held(store.root(), "main").unwrap_err().code == "list-damaged");
    let foreign = sign(&list(9, two()), &stranger, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &foreign, NOW).unwrap_err().code, "list-signature");
    assert_eq!(std::fs::read_to_string(file(store.root(), "main")).unwrap(), "azproxy-proxy-list x\n", "it did not move it");
    let one = sign(&list(1, two()), &secret, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &one, NOW).unwrap(), Taken::InPlaceOfDamaged { network: "main".to_string(), serial: 1 });
    assert_eq!(kept(store.root(), "main").unwrap(), Kept::List(list(1, two())));
    assert_eq!(std::fs::read_to_string(super::dir(store.root()).join("main.damaged")).unwrap(), "azproxy-proxy-list x\n");
    assert_eq!(networks(store.root()), ["main"], "the one beside it is no list of a network");
    assert_eq!(accept(&store, &one, NOW).unwrap(), Taken::Same { network: "main".to_string(), serial: 1 });
    // One that is longer than a list, too. Nobody gets it.
    std::fs::write(file(store.root(), "main"), one.clone() + &"\n".repeat(MAX_LIST_BYTES)).unwrap();
    assert!(matches!(kept(store.root(), "main").unwrap(), Kept::Damaged(_)) && held_text(store.root(), "main").is_none());
    assert_eq!(accept(&store, &one, NOW).unwrap(), Taken::InPlaceOfDamaged { network: "main".to_string(), serial: 1 });
}

/// A list that the owner signed once names a server that was taken out since. Where the list of that network is damaged or missing it has no serial to
/// be held against, so a server of another network must not be able to bring it.
#[test]
fn a_peer_that_answers_with_the_list_of_another_network_changes_nothing() {
    let temp = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let b = server(&temp, "b", &public);
    let id_b = fingerprint(&b.bridge_public().unwrap());
    let both = |network: &str, serial| ProxyList { network: network.to_string(), ..list(serial, vec![member("a", 1), Member { name: "b".to_string(), id: id_b.clone(), link: link(2), addresses: Vec::new(), place: None, port: None }]) };
    accept(&b, &sign(&both("main", 1), &secret, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    // The peer a answers the question for main with an old list of side.
    let other = temp.path().join("other");
    std::fs::create_dir_all(dir(&other)).unwrap();
    std::fs::write(dir(&other).join("main.txt"), sign(&both("side", 9), &secret, NOW, &mut OsRng).unwrap()).unwrap();
    let peers = Peers { by_url: vec![("http://203.0.113.1/.well-known/azproxy-list/main".to_string(), other)], asked: Mutex::new(Vec::new()) };
    let puller = ListPuller { store: &b, limits: &Limits::default(), transport: &peers };
    let refused = ["proxy list of main: a answered with the list of another network, refused"];
    assert_eq!(puller.look(NOW), refused);
    assert_eq!(networks(b.root()), ["main"], "a network that this server is not in");
    std::fs::write(file(b.root(), "side"), "torn").unwrap();
    assert_eq!(puller.look(NOW), refused);
    assert_eq!(puller.first_look(NOW).lines, refused);
    assert_eq!(std::fs::read_to_string(file(b.root(), "side")).unwrap(), "torn");
    assert_eq!(held(b.root(), "main").unwrap().unwrap().serial, 1);
}

#[test]
fn a_server_that_trusts_no_owner_or_gets_a_stranger_list_keeps_nothing() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = Store::new(dir.path().join("lone"));
    commands::keygen(store.root(), &mut Vec::new()).unwrap();
    let text = sign(&list(1, vec![member("a", 1)]), &secret, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &text, NOW).unwrap_err().code, "no-owner-control-key");
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let trusting = server(&dir, "t", &public);
    let foreign = sign(&list(1, vec![member("a", 1)]), &stranger, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&trusting, &foreign, NOW).unwrap_err().code, "list-signature");
    assert!(held(trusting.root(), "main").unwrap().is_none());
}

#[test]
fn the_redirect_listener_gives_a_held_list_and_nothing_else() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let text = sign(&list(1, vec![member("a", 1)]), &secret, NOW, &mut OsRng).unwrap();
    accept(&store, &text, NOW).unwrap();
    assert_eq!(answer(store.root(), "/.well-known/azproxy-list/main"), Some(Some(text)));
    assert_eq!(answer(store.root(), "/.well-known/azproxy-list/other"), Some(None));
    assert_eq!(answer(store.root(), "/.well-known/azproxy-list/../control/owner.pub"), Some(None));
    assert_eq!(answer(store.root(), "/index.html"), None);
    assert_eq!(peer_url("2001:db8::1".parse().unwrap(), None, "main"), "http://[2001:db8::1]/.well-known/azproxy-list/main");
    assert_eq!(peer_url("203.0.113.1".parse().unwrap(), Some(8080), "main"), "http://203.0.113.1:8080/.well-known/azproxy-list/main");
}

#[test]
fn a_peer_on_another_port_than_80_is_named_with_its_port() {
    let mut on_port = member("a", 1);
    on_port.port = Some(8080);
    let line = on_port.line();
    assert!(line.contains(" port 8080"), "{line}");
    assert_eq!(Member::from_line(&line).unwrap(), on_port);
    assert!(!member("a", 1).line().contains(" port "));
    for bad in ["port 80", "port 0", "port 70000", "port x", "port 8080 port 8081"] {
        let text = format!("proxy a id {} link {} addr 203.0.113.1 {bad}", hex(&[1; 16]), hex(&[1; 48]));
        assert_eq!(Member::from_line(&text).unwrap_err().code, "list-malformed", "{bad}");
    }
}

/// The peers: each URL answers with the text of the store it names, as the redirect listener would.
struct Peers {
    by_url: Vec<(String, PathBuf)>,
    asked: Mutex<Vec<String>>,
}

impl Transport for Peers {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.url.clone());
        let Some((_, root)) = self.by_url.iter().find(|(url, _)| *url == call.url) else { return Err("no route".to_string()) };
        let path = call.url.split_once("/.well-known").map(|(_, rest)| format!("/.well-known{rest}")).unwrap();
        Ok(match answer(root, &path).flatten() {
            Some(text) => HttpReply { status: 200, headers: Vec::new(), body: text.into_bytes() },
            None => HttpReply { status: 404, headers: Vec::new(), body: Vec::new() },
        })
    }
}

#[test]
fn a_server_takes_a_newer_list_from_a_peer_and_not_an_older_one() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (a, b) = (server(&dir, "a", &public), server(&dir, "b", &public));
    let ids = [fingerprint(&a.bridge_public().unwrap()), fingerprint(&b.bridge_public().unwrap())];
    let members = |serial| list(serial, vec![Member { name: "a".to_string(), id: ids[0].clone(), link: link(1), addresses: vec!["203.0.113.1".parse().unwrap()], place: None, port: None }, Member { name: "b".to_string(), id: ids[1].clone(), link: link(2), addresses: vec!["203.0.113.2".parse().unwrap()], place: None, port: None }]);
    accept(&a, &sign(&members(5), &secret, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    accept(&b, &sign(&members(4), &secret, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    let peers = Peers { by_url: vec![("http://203.0.113.1/.well-known/azproxy-list/main".to_string(), a.root().to_path_buf()), ("http://203.0.113.2/.well-known/azproxy-list/main".to_string(), b.root().to_path_buf())], asked: Mutex::new(Vec::new()) };
    let limits = Limits::default();
    let lines = ListPuller { store: &b, limits: &limits, transport: &peers }.look(NOW);
    assert_eq!(lines, vec!["proxy list of main: serial 5 taken (it held 4) from a".to_string()]);
    assert_eq!(held(b.root(), "main").unwrap().unwrap().serial, 5);
    // b asked a for its list once, and for nothing itself. (It asks a for the versions of the sites too.)
    let asked = peers.asked.lock().unwrap().clone();
    assert_eq!(asked.iter().filter(|url| url.contains("/azproxy-list/")).collect::<Vec<_>>(), ["http://203.0.113.1/.well-known/azproxy-list/main"]);
    assert!(asked.iter().all(|url| url.starts_with("http://203.0.113.1/")), "{asked:?}");
    // a holds the higher list: what b offers now is the same, and nothing is taken.
    assert!(ListPuller { store: &a, limits: &limits, transport: &peers }.look(NOW).is_empty());
    assert_eq!(held(a.root(), "main").unwrap().unwrap().serial, 5);
}

#[test]
fn a_peer_that_offers_a_higher_list_that_is_not_signed_is_named_and_refused() {
    let temp = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let b = server(&temp, "b", &public);
    let id_b = fingerprint(&b.bridge_public().unwrap());
    let both = |serial| list(serial, vec![member("a", 1), Member { name: "b".to_string(), id: id_b.clone(), link: link(2), addresses: Vec::new(), place: None, port: None }]);
    accept(&b, &sign(&both(1), &secret, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    // The peer a holds a list that a stranger signed with serial 9: it is written there by hand.
    let fake = temp.path().join("fake");
    std::fs::create_dir_all(dir(&fake)).unwrap();
    std::fs::write(dir(&fake).join("main.txt"), sign(&both(9), &stranger, NOW, &mut OsRng).unwrap()).unwrap();
    let peers = Peers { by_url: vec![("http://203.0.113.1/.well-known/azproxy-list/main".to_string(), fake)], asked: Mutex::new(Vec::new()) };
    let lines = ListPuller { store: &b, limits: &Limits::default(), transport: &peers }.look(NOW);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("a offered serial 9, refused"), "{lines:?}");
    assert_eq!(held(b.root(), "main").unwrap().unwrap().serial, 1);
}

/// Over real sockets: the address that the owner signed is one of this computer, as one of a private network would be, and the guard of
/// public links would refuse it without a word.
#[test]
fn a_list_travels_to_a_server_at_a_private_address() {
    use crate::server::{Mode, Server};
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (a, b) = (server(&dir, "a", &public), server(&dir, "b", &public));
    let clock: Clock = std::sync::Arc::new(|| NOW);
    let mode = Mode::Redirect { https_port: 443, certificates: std::sync::Arc::default(), acme: None, lists: Some(std::sync::Arc::new(a.root().to_path_buf())) };
    let listener = Server::bind_mode("127.0.0.1", 0, mode, std::sync::Arc::default(), Limits::default(), clock).unwrap();
    let (port, stop) = (listener.addr().port(), listener.stop_handle());
    let running = std::thread::spawn(move || listener.run());
    let members = |serial| {
        let one = |name: &str, store: &Store, port: u16| Member { name: name.to_string(), id: fingerprint(&store.bridge_public().unwrap()), link: crate::fixtures::link_of(store), addresses: vec!["127.0.0.1".parse().unwrap()], place: None, port: Some(port) };
        list(serial, vec![one("a", &a, port), one("b", &b, 9)])
    };
    accept(&a, &sign(&members(2), &secret, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    accept(&b, &sign(&members(1), &secret, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    let limits = Limits::default();
    let guarded = azdrive_cli::transport::UreqTransport::for_links(false);
    assert!(ListPuller { store: &b, limits: &limits, transport: &guarded }.look(NOW).is_empty(), "what a server used to ask with");
    assert_eq!(ListPuller { store: &b, limits: &limits, transport: &peer_transport() }.look(NOW), ["proxy list of main: serial 2 taken (it held 1) from a"]);
    stop.stop();
    running.join().unwrap();
}

#[cfg(feature = "install")]
#[test]
fn the_list_is_signed_anew_when_a_server_is_not_as_it_says_and_when_nobody_has_it() {
    use azlin_sdt::network::Network;

    use crate::{home::ProxyRecord, scripted::Servers};
    let (servers, home) = Servers::new(&["one", "three", "two"], NOW);
    let mut network = Network::new("main").unwrap();
    network.add("one").unwrap();
    network.add("two").unwrap();
    home.save_network(&network).unwrap();
    let resolve = |_: &str| -> Vec<IpAddr> { panic!("the logins name addresses") };
    let again = || {
        let done = renew(&servers, &home, "main", "two", resolve, NOW, &mut OsRng, &mut Vec::new(), &mut Vec::new());
        (done, servers.given())
    };
    let (key, away) = (home.control_key_file(), home.dir().join("away"));
    std::fs::rename(&key, &away).unwrap();
    let (done, given) = again();
    assert!(matches!(done, Renewed::Same) && given.is_empty(), "this computer cannot sign: {done:?}");
    std::fs::rename(&away, &key).unwrap();
    // The second one does not answer, so the next look gives the list again.
    servers.silence("two", true);
    let Renewed::Signed(published) = again().0 else { panic!("a network that has no list yet") };
    assert_eq!((published.list.serial, published.given, published.failed.len(), published.caught.silent.len()), (1, vec!["one".to_string()], 1, 1));
    servers.silence("two", false);
    assert!(matches!(again().0, Renewed::Signed(published) if published.failed.is_empty() && published.list.serial == 1), "the same list again: nothing in it changed");
    let (done, given) = again();
    assert!(matches!(done, Renewed::Same) && given.is_empty(), "{done:?}");
    // One that says the key of another server gets no list signed, and the owner can still take it out.
    let path = home.dir().join("lists/main.txt");
    let signed = std::fs::read_to_string(&path).unwrap();
    let two = servers.record("two");
    let is_now = |record: ProxyRecord| home.save_record(&record).unwrap();
    is_now(ProxyRecord { link: servers.record("one").link, ..two.clone() });
    let (done, given) = again();
    assert!(matches!(&done, Renewed::NotSigned(failure) if failure.code == "twin-key" && failure.message.contains("one and two")) && given.is_empty(), "{done:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), signed);
    let mut alone = network.clone();
    alone.remove("two").unwrap();
    assert_eq!(build(&home, &alone, &asked(), &["two"], resolve, NOW).unwrap().members.len(), 1);
    assert_eq!(build(&home, &alone, &asked(), &[], resolve, NOW).unwrap().members.len(), 2, "only the command that takes a server out takes it out");
    // A server that was set up anew has another key, and one that moved another address, port or place.
    let member = |done: Renewed| match done {
        Renewed::Signed(published) => published.list.members.into_iter().find(|member| member.name == "two").unwrap(),
        done => panic!("{done:?}"),
    };
    is_now(ProxyRecord { link: link(3), ..two.clone() });
    assert_eq!(member(again().0).link, link(3));
    is_now(ProxyRecord { link: link(3), bridge_public: vec![9; 32], ..two.clone() });
    assert_eq!(member(again().0).id, fingerprint(&[9; 32]));
    is_now(ProxyRecord { peer_port: Some(8080), ..two.clone() });
    assert_eq!(member(again().0).port, Some(8080));
    // Where it does not answer it is not: this computer may have an address from before, and the list stands.
    is_now(ProxyRecord { login: "deploy@192.0.2.77".to_string(), ..two });
    assert_eq!(member(again().0).addresses, ["192.0.2.12".parse::<IpAddr>().unwrap()]);
    servers.moves("two", "192.0.2.77", &home);
    assert_eq!(member(again().0).addresses, ["192.0.2.77".parse::<IpAddr>().unwrap()]);
    assert!(matches!(again().0, Renewed::Same));
    // One that joined here and that no list names yet.
    network.add("three").unwrap();
    home.save_network(&network).unwrap();
    assert!(matches!(again().0, Renewed::Signed(published) if published.list.members.len() == 3 && published.list.serial == 6 && published.failed.is_empty()));
    assert!(matches!(again().0, Renewed::Same));
    // A file here that is no list, or longer than one: the servers have the list.
    let signed = std::fs::read_to_string(&path).unwrap();
    for torn in ["torn".to_string(), "x".repeat(2 * MAX_LIST_BYTES)] {
        std::fs::write(&path, &torn).unwrap();
        let (done, given) = again();
        assert!(matches!(done, Renewed::Same) && given.is_empty(), "{done:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), signed);
        assert!(torn.starts_with(&std::fs::read_to_string(path.with_extension("damaged")).unwrap()));
    }
    // A server that has lost its list is alone until it has one.
    servers.loses_its_list("three");
    assert!(matches!(again().0, Renewed::Signed(published) if published.list.serial == 6 && published.given.len() == 3));
    assert_eq!(servers.held("three"), servers.held("one"));
    // When no server answers either, nobody knows who is in the network, and nothing is signed.
    std::fs::write(&path, "torn").unwrap();
    let silence = |is_silent: bool| ["one", "three", "two"].iter().for_each(|name| servers.silence(name, is_silent));
    silence(true);
    let (done, given) = again();
    assert!(matches!(&done, Renewed::NotSigned(failure) if failure.code == "nobody-says" && failure.message.contains("is damaged") && failure.message.contains("(one, three)")) && given.is_empty(), "{done:?}");
    // The word of the server that the command is about is none about the others.
    servers.silence("two", false);
    servers.loses_its_list("two");
    assert!(matches!(again().0, Renewed::NotSigned(failure) if failure.code == "nobody-says"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "torn");
    silence(false);
    assert!(matches!(again().0, Renewed::Signed(published) if published.list.serial == 6 && published.failed.is_empty()));
    assert_eq!(servers.held("two"), servers.held("one"));
}

/// The same list is given again only while the servers take it: one that all of them refuse would be refused for ever.
#[cfg(feature = "install")]
#[test]
fn a_list_that_no_server_takes_any_more_is_signed_anew() {
    /// Another address at each question.
    fn turns(_: &str) -> Vec<IpAddr> {
        static ASKED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
        vec![IpAddr::from([192, 0, 2, 100 + ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst)])]
    }

    use azlin_sdt::network::Network;

    use crate::scripted::Servers;
    let (servers, home) = Servers::new(&["one", "two"], NOW);
    home.save_network(&Network { name: "main".to_string(), epoch: 1, members: vec!["one".to_string(), "two".to_string()] }).unwrap();
    let at = |now: u64, resolve: Resolve| match renew(&servers, &home, "main", "two", resolve, now, &mut OsRng, &mut Vec::new(), &mut Vec::new()) {
        Renewed::Signed(done) => (done.list.serial, done.given.len(), done.failed.len()),
        done => panic!("{done:?}"),
    };
    let numbers = |_: &str| -> Vec<IpAddr> { panic!("the logins name addresses") };
    // The clock of this computer is two days ahead, then it is set right.
    let ahead = NOW + 2 * crate::records::MAX_SKEW_SECONDS;
    assert_eq!([at(ahead, numbers), at(ahead, numbers)], [(1, 0, 2); 2], "the servers refuse a list of the day after tomorrow");
    assert_eq!(last_change(&home, "main").unwrap(), Change::HereOnly);
    assert_eq!(at(NOW, numbers), (2, 2, 0));
    assert_eq!(last_change(&home, "main").unwrap(), Change::OnServers);
    // The control key is lost, and the servers are told to trust the new one.
    std::fs::rename(home.control_key_file(), home.dir().join("lost")).unwrap();
    home.control_keys(true).unwrap();
    for name in ["one", "two"] {
        servers.trusts(name, &home);
    }
    assert_eq!(at(NOW, numbers), (3, 2, 0));
    // A name with many addresses: each look-up may say others, and the servers have the list all the same.
    servers.moves("two", "two.example.org", &home);
    assert_eq!(at(NOW, turns), (4, 2, 0));
}

/// A computer whose clock is behind cannot take the list of a server, and does not take that for no list: it signs nothing over it.
#[cfg(feature = "install")]
#[test]
fn a_computer_whose_clock_is_behind_signs_nothing_over_the_list_of_the_servers() {
    use azlin_sdt::network::Network;

    use crate::scripted::Servers;
    let (servers, first) = Servers::new(&["one", "two"], NOW);
    let second = servers.computer("second", &first, &["one", "two"]);
    let numbers = |_: &str| -> Vec<IpAddr> { panic!("the logins name addresses") };
    for home in [&first, &second] {
        home.save_network(&Network { name: "main".to_string(), epoch: 1, members: vec!["one".to_string(), "two".to_string()] }).unwrap();
    }
    let at = |home: &crate::home::Home, now: u64, err: &mut Vec<u8>| renew(&servers, home, "main", "two", numbers, now, &mut OsRng, &mut Vec::new(), err);
    assert!(matches!(at(&first, NOW, &mut Vec::new()), Renewed::Signed(done) if done.given.len() == 2));
    let mut err = Vec::new();
    match at(&second, NOW - 2 * crate::records::MAX_SKEW_SECONDS, &mut err) {
        Renewed::NotSigned(failure) => assert_eq!(failure.code, "nobody-says"),
        done => panic!("{done:?}"),
    }
    let err = String::from_utf8(err).unwrap();
    assert!(err.contains("the clock of this computer is behind"), "{err}");
    assert_eq!(servers.held("one"), Some((1, vec!["one".to_string(), "two".to_string()])));
    // The clock is set right.
    assert!(matches!(at(&second, NOW, &mut Vec::new()), Renewed::Same));
}

/// The clock here is behind, one server has an older list that can be judged and the other one the newest, which cannot. The older one is not the last word:
/// a list that goes on from it takes back what the newest one says.
#[cfg(feature = "install")]
#[test]
fn an_older_list_does_not_count_while_another_server_holds_one_that_is_dated_ahead_of_the_clock() {
    use azlin_sdt::network::Network;

    use crate::{home::ProxyRecord, records::MAX_SKEW_SECONDS, scripted::Servers};
    let (servers, first) = Servers::new(&["one", "two"], NOW);
    let second = servers.computer("second", &first, &["one", "two"]);
    for home in [&first, &second] {
        home.save_network(&Network { name: "main".to_string(), epoch: 1, members: vec!["one".to_string(), "two".to_string()] }).unwrap();
    }
    let numbers = |_: &str| -> Vec<IpAddr> { panic!("the logins name addresses") };
    let at = |home: &crate::home::Home, about: &str, now: u64| renew(&servers, home, "main", about, numbers, now, &mut OsRng, &mut Vec::new(), &mut Vec::new());
    assert!(matches!(at(&first, "two", NOW), Renewed::Signed(done) if done.given.len() == 2));
    servers.silence("one", true);
    first.save_record(&ProxyRecord { peer_port: Some(8080), ..servers.record("two") }).unwrap();
    assert!(matches!(at(&first, "two", NOW + MAX_SKEW_SECONDS), Renewed::Signed(done) if done.given == ["two"]));
    servers.silence("one", false);
    second.save_record(&ProxyRecord { peer_port: Some(8081), ..servers.record("one") }).unwrap();
    servers.given();
    match at(&second, "one", NOW - 1) {
        Renewed::NotSigned(failure) => assert_eq!(failure.code, "clock-behind", "{}", failure.message),
        done => panic!("{done:?}"),
    }
    let serial = |name: &str| servers.held(name).map(|(serial, _)| serial);
    assert_eq!((serial("one"), serial("two"), servers.given()), (Some(1), Some(2), Vec::new()));
    // The clock is set right.
    assert!(matches!(at(&second, "one", NOW), Renewed::Signed(done) if done.list.serial == 3 && done.failed.is_empty()));
}

/// What [`catch_up`] says when every server was asked and none knew anything new.
#[cfg(feature = "install")]
fn asked() -> CaughtUp {
    CaughtUp { found: Found::NothingNewer, silent: Vec::new(), newest: Newest::One, disputed: Vec::new(), leaves: Vec::new(), bare: Vec::new(), fresh: Vec::new(), turn: Turn::default() }
}

#[cfg(feature = "install")]
#[test]
fn a_server_that_leaves_is_told_and_the_last_ones_get_the_empty_list() {
    use azlin_sdt::network::Network;

    use crate::scripted::Servers;
    let (servers, home) = Servers::new(&["one", "two"], NOW);
    let mut network = Network::new("main").unwrap();
    network.add("one").unwrap();
    network.add("two").unwrap();
    let change = |network: &Network, left: &[&str]| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let done = publish_change(&servers, &home, network, asked(), left, |_: &str| Vec::new(), NOW, &mut OsRng, &mut out, &mut err).unwrap();
        (done, servers.given(), String::from_utf8(out).unwrap())
    };
    // Nothing was ever signed: the last server of a network leaves without a list, on a computer without a control key too.
    let (none, given, _) = change(&Network::new("other").unwrap(), &["one"]);
    assert!(none.is_none() && given.is_empty());
    assert_eq!(change(&network, &[]).0.unwrap().list.serial, 1);
    network.remove("two").unwrap();
    let (done, given, out) = change(&network, &["two"]);
    assert_eq!((done.unwrap().given, given), (vec!["one".to_string()], vec!["one".to_string(), "two".to_string()]));
    for name in ["one", "two"] {
        assert_eq!(servers.held(name), Some((2, vec!["one".to_string()])), "both have the list without two");
    }
    assert!(out.contains("two knows that it is out"), "{out}");
    // The last one goes: its list names nobody, so it does not go on as a network by itself. This one cannot be reached.
    network.remove("one").unwrap();
    servers.silence("one", true);
    let (done, _, out) = change(&network, &["one"]);
    let list = done.unwrap().list;
    assert!(list.members.is_empty() && list.serial == 3);
    assert!(out.contains("one was not told that it is out"), "{out}");
    assert!(change(&network, &[]).0.is_none());
}
