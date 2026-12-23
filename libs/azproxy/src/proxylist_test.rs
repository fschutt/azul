use std::sync::Mutex;

use azul_crypto::rng::OsRng;
use azul_storage::{testing::TempDir, HttpReply};

use super::*;
use crate::{
    commands,
    control::{trust, Trusted},
    fixtures::link,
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

/// What azproxy 0.2.0 holds for a network of these members: no link in a line, another first line, and a signature that is no matter here.
fn old_form(list: &ProxyList) -> String {
    let body: Vec<String> = list.body().lines().map(|line| line.replace(LIST_HEADER, "azproxy-proxy-list 1").split_once(" link ").map_or_else(|| line.replace(LIST_HEADER, "azproxy-proxy-list 1"), |(head, tail)| format!("{head}{}", &tail[96..]))).collect();
    format!("{}\nsig 00\n", body.join("\n"))
}

#[test]
fn a_list_of_another_version_gives_way_to_the_first_one_of_the_owner_and_to_no_other() {
    let dir = TempDir::new("azproxy-list");
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let store = server(&dir, "a", &public);
    let two = || vec![member("a", 1), member("b", 2)];
    let old = old_form(&list(5, two()));
    assert!(old.starts_with("azproxy-proxy-list 1\nnetwork main\nserial 5\n") && !old.contains("link"), "{old}");
    perm::make_private_dir(&super::dir(store.root())).unwrap();
    std::fs::write(file(store.root(), "main"), &old).unwrap();
    assert_eq!((kept(store.root(), "main").unwrap(), held(store.root(), "main").unwrap_err().code), (Kept::OtherForm, OTHER_FORM.to_string()));
    let foreign = sign(&list(9, two()), &stranger, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &foreign, NOW).unwrap_err().code, "list-signature");
    assert_eq!(accept(&store, &old, NOW).unwrap_err().code, "list-malformed");
    assert_eq!(std::fs::read_to_string(file(store.root(), "main")).unwrap(), old, "neither moved it");
    // Its number has nothing to do with the one of the old list.
    let one = sign(&list(1, two()), &secret, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &one, NOW).unwrap(), Taken::InPlaceOf { network: "main".to_string(), serial: 1, was: Unread::OtherForm });
    assert_eq!(kept(store.root(), "main").unwrap(), Kept::List(list(1, two())));
    assert_eq!(std::fs::read_to_string(super::dir(store.root()).join("main.other-form")).unwrap(), old);
    assert_eq!(networks(store.root()), ["main"], "the one beside it is no list of a network");
    assert_eq!(accept(&store, &one, NOW).unwrap(), Taken::Same { network: "main".to_string(), serial: 1 });
    // A torn file is not one of another version, and gives way in the same manner.
    std::fs::write(file(store.root(), "main"), "azproxy-proxy-list x\n").unwrap();
    assert!(matches!(kept(store.root(), "main").unwrap(), Kept::Damaged(_)) && held(store.root(), "main").unwrap_err().code == "list-damaged");
    assert_eq!(accept(&store, &foreign, NOW).unwrap_err().code, "list-signature");
    assert_eq!(accept(&store, &one, NOW).unwrap(), Taken::InPlaceOf { network: "main".to_string(), serial: 1, was: Unread::Damaged });
    assert_eq!(std::fs::read_to_string(super::dir(store.root()).join("main.damaged")).unwrap(), "azproxy-proxy-list x\n");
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
    // b asked a and never itself.
    assert_eq!(peers.asked.lock().unwrap().as_slice(), ["http://203.0.113.1/.well-known/azproxy-list/main"]);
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

/// Two servers of azproxy 0.2.0 are updated one after the other: nothing is signed before both have the program that reads it.
#[cfg(feature = "install")]
#[test]
fn the_list_is_signed_anew_when_the_last_server_is_updated_and_not_before() {
    use azlin_sdt::network::Network;
    use azworkspace_core::ssh::pin;

    use crate::{
        home::{Home, ProxyRecord},
        scripted::{output, Scripted},
    };
    let dir = TempDir::new("azproxy-after-update");
    let home = Home::new(dir.path().join("home"));
    let record = |name: &str, key: u8, link: Option<LinkId>| {
        home.save_record(&ProxyRecord { name: name.to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![key; 32], link, version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
    };
    record("one", 1, None);
    record("two", 2, None);
    let mut network = Network::new("main").unwrap();
    network.add("one").unwrap();
    network.add("two").unwrap();
    let update = |answers: Vec<_>| {
        let ssh = Scripted::new(1).answering(answers);
        std::fs::create_dir_all(home.dir()).unwrap();
        pin(&home.known_hosts(), &ssh.key).unwrap();
        let resolve = |_: &str| vec!["203.0.113.5".parse().unwrap()];
        let done = after_update(&ssh, &home, &network, resolve, NOW, &mut OsRng, &mut Vec::new());
        (done, ssh.scripts())
    };
    let taken = || output(0, "AZ-RC=0\nAZ-LINE=taken\nAZ-STATE=changed\n", "");
    let (done, scripts) = update(Vec::new());
    assert!(matches!(done, AfterUpdate::Same) && scripts.is_empty(), "this computer cannot sign: {done:?}");
    home.control_keys(true).unwrap();
    assert!(matches!(update(Vec::new()).0, AfterUpdate::WaitsFor(servers) if servers == ["one", "two"]), "there is none yet, and nobody could read it");
    let path = home.dir().join("lists/main.txt");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let old = old_form(&list(5, vec![member("one", 1), member("two", 2)]));
    std::fs::write(&path, &old).unwrap();
    for (link, waits_for) in [(None, vec!["one", "two"]), (Some(link(1)), vec!["two"])] {
        record("one", 1, link);
        let (done, scripts) = update(Vec::new());
        assert!(matches!(&done, AfterUpdate::WaitsFor(servers) if *servers == waits_for) && scripts.is_empty(), "{done:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), old, "what 0.2.0 reads stays");
    }
    record("two", 2, Some(link(2)));
    // The second one does not take it, so the next update gives it again.
    let (done, scripts) = update(vec![taken()]);
    let AfterUpdate::Signed(published) = done else { panic!("{done:?}") };
    assert_eq!((published.list.serial, published.given, published.failed.len(), scripts.len()), (1, vec!["one".to_string()], 1, 2));
    assert!(matches!(update(vec![taken(), taken()]).0, AfterUpdate::Signed(published) if published.failed.is_empty() && published.list.serial == 2));
    let (done, scripts) = update(Vec::new());
    assert!(matches!(done, AfterUpdate::Same) && scripts.is_empty(), "{done:?}");
    // One that says the key of another server gets no list signed, and the owner can still take it out.
    let signed = std::fs::read_to_string(&path).unwrap();
    record("two", 2, Some(link(1)));
    let (done, scripts) = update(Vec::new());
    assert!(matches!(&done, AfterUpdate::NotSigned(failure) if failure.code == "twin-key" && failure.message.contains("one and two")) && scripts.is_empty(), "{done:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), signed);
    let mut alone = network.clone();
    alone.remove("two").unwrap();
    assert_eq!(build(&home, &alone, |_: &str| Vec::new(), NOW).unwrap().members.len(), 1);
    // A server that was set up anew has another key.
    record("two", 2, Some(link(3)));
    assert!(matches!(update(vec![taken(), taken()]).0, AfterUpdate::Signed(published) if published.list.members[1].link == link(3)));
}

#[cfg(feature = "install")]
#[test]
fn a_server_that_leaves_is_told_and_the_last_ones_get_the_empty_list() {
    use azlin_sdt::network::Network;
    use azworkspace_core::ssh::pin;

    use crate::{
        home::{Home, ProxyRecord},
        scripted::{output, Scripted},
    };
    let dir = TempDir::new("azproxy-leave");
    let home = Home::new(dir.path().join("home"));
    for (name, key) in [("one", 1u8), ("two", 2)] {
        home.save_record(&ProxyRecord { name: name.to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![key; 32], link: Some(crate::fixtures::link(key)), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
    }
    let taken = || output(0, "AZ-RC=0\nAZ-LINE=taken\nAZ-STATE=changed\n", "");
    let resolve = |_: &str| vec!["203.0.113.5".parse().unwrap()];
    let mut network = Network::new("main").unwrap();
    network.add("one").unwrap();
    network.add("two").unwrap();
    let change = |network: &Network, left: &[&str], answers: Vec<_>| {
        let ssh = Scripted::new(1).answering(answers);
        std::fs::create_dir_all(home.dir()).unwrap();
        pin(&home.known_hosts(), &ssh.key).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let done = publish_change(&ssh, &home, network, left, resolve, NOW, &mut OsRng, &mut out, &mut err).unwrap();
        (done, ssh.scripts(), String::from_utf8(out).unwrap())
    };
    // Nothing was ever signed: the last server of a network leaves without a list, on a computer without a control key too.
    let (none, scripts, _) = change(&Network::new("other").unwrap(), &["one"], Vec::new());
    assert!(none.is_none() && scripts.is_empty());
    home.control_keys(true).unwrap();
    assert_eq!(change(&network, &[], vec![taken(), taken()]).0.unwrap().list.serial, 1);
    network.remove("two").unwrap();
    let (done, scripts, out) = change(&network, &["two"], vec![taken(), taken()]);
    let done = done.unwrap();
    assert_eq!((done.list.serial, done.list.members.len(), done.given.as_slice(), scripts.len()), (2, 1, &["one".to_string()][..], 2));
    assert!(scripts.iter().all(|script| script.contains("serial 2\n") && script.contains("proxy one id ") && !script.contains("proxy two id ")), "both get the list without two");
    assert!(out.contains("two knows that it is out"), "{out}");
    // The last one goes: its list names nobody, so it does not go on as a network by itself. This one cannot be reached.
    network.remove("one").unwrap();
    let (done, scripts, out) = change(&network, &["one"], Vec::new());
    assert!(done.unwrap().list.members.is_empty() && scripts.len() == 1 && scripts[0].contains("serial 3\n") && !scripts[0].contains("proxy one"));
    assert!(out.contains("one was not told that it is out"), "{out}");
    assert!(change(&network, &[], Vec::new()).0.is_none());
}
