//! `azproxy network` against servers of the test, which take a list and say which one they hold by the rules of a real server. "RED when" names the fault that a
//! test is there for.

use std::{cell::RefCell, net::IpAddr};

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    args,
    cli::Vars,
    help,
    home::ProxyRecord,
    keychain::Keychain,
    mesh::Request,
    scripted::{said, Servers},
    serverlist::{Change, Joined, Renewed},
};

/// The time in these tests.
const NOW: u64 = 1_800_000_000;

/// How a command ended, what it said, and what it warned of.
type Typed = (Result<i32, Failure>, String, String);

/// The logins of these servers name addresses, so no name is looked up.
fn no_names(host: &str) -> Vec<IpAddr> {
    panic!("{host} is looked up")
}

/// `azproxy network` with these words, typed on the computer `home`, and the servers that got the sites of a network by it: `(network, server)`.
fn typed_words(servers: &Servers, home: &Home, words: &[&str]) -> (Typed, Vec<(String, String)>) {
    typed_by(servers, home, words, true)
}

/// What the command line reads around the words, on the computer `home`.
fn env_of(home: &Home) -> Env {
    let patience = crate::shows::Patience { soon: std::time::Duration::from_millis(40), ready: std::time::Duration::from_millis(400), pause: std::time::Duration::from_millis(5) };
    Env { home: Some(home.dir().to_path_buf()), keychain: Keychain::files(), exe_dir: None, ssh_dir: None, ssh: None, host_name: None, vars: Vars::default(), resolve: Some(no_names), now: NOW, stdin: None, allow_classical_kex: false, heard: Default::default(), patience, cloudflare_api: None, colour: false }
}

/// [`typed_words`] of a person who answers every question with yes, or with no.
fn typed_by(servers: &Servers, home: &Home, words: &[&str], agrees: bool) -> (Typed, Vec<(String, String)>) {
    let env = env_of(home);
    let words: Vec<String> = words.iter().map(ToString::to_string).collect();
    let parsed = match args::parse(help::find("network").unwrap(), &words) {
        Ok(parsed) => parsed,
        // More words than the command has: nothing of it runs.
        Err(failure) => return ((Err(failure), String::new(), String::new()), Vec::new()),
    };
    let brought = RefCell::new(Vec::new());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let bring = |_home: &Home, network: &str, server: &str, _out: &mut dyn Write, _err: &mut dyn Write| -> Result<i32, Failure> {
        brought.borrow_mut().push((network.to_string(), server.to_string()));
        Ok(exit::OK)
    };
    let done = with(servers, &bring, &parsed, &env, &mut |_| agrees, &mut out, &mut err);
    ((done, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap()), brought.into_inner())
}

fn typed(servers: &Servers, home: &Home, line: &str) -> Typed {
    typed_words(servers, home, &line.split_whitespace().collect::<Vec<_>>()).0
}

/// [`typed`] for a command that ends with 0. What it said and what it warned of.
fn done(servers: &Servers, home: &Home, line: &str) -> (String, String) {
    let (status, out, err) = typed(servers, home, line);
    match status {
        Ok(exit::OK) => (out, err),
        other => panic!("{line}: {other:?}\n{out}{err}"),
    }
}

/// [`typed`] for a command that ends with a failure.
fn fails(servers: &Servers, home: &Home, line: &str) -> Failure {
    let (status, out, err) = typed(servers, home, line);
    status.expect_err(&format!("{line}: {out}{err}"))
}

/// The number and the names of the list of `network` that a computer of the owner has.
fn kept_of(home: &Home, network: &str) -> Option<(u64, Vec<String>)> {
    serverlist::saved(home, network).unwrap().list().map(|list| said(&list))
}

fn kept(home: &Home) -> Option<(u64, Vec<String>)> {
    kept_of(home, "main")
}

/// The number and the names of the list of `network` that a server holds.
fn held_of(servers: &Servers, server: &str, network: &str) -> Option<(u64, Vec<String>)> {
    serverlist::held(&servers.store(server), network).unwrap().map(|list| said(&list))
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

fn listed(serial: u64, servers: &[&str]) -> Option<(u64, Vec<String>)> {
    Some((serial, names(servers)))
}

fn is_in(network: &str) -> Joined {
    Joined::In(network.to_string())
}

fn silence(servers: &Servers, all: &[&str], is_silent: bool) {
    all.iter().for_each(|name| servers.silence(name, is_silent));
}

/// The record of `name` with another port for the other servers, so that the next list has something new to say.
fn with_port(home: &Home, servers: &Servers, name: &str, port: u16) {
    home.save_record(&ProxyRecord { peer_port: Some(port), ..servers.record(name) }).unwrap();
}

/// This computer has no login for `name` any more.
fn forgets(home: &Home, name: &str) {
    std::fs::rename(home.dir().join("proxies").join(name), home.dir().join(name)).unwrap();
}

/// A second computer of the owner that knows the servers `known` and has taken over the list of `main` by a command about `asked`.
fn second(servers: &Servers, first: &Home, known: &[&str], asked: &str) -> Home {
    let second = servers.computer("second", first, known);
    done(servers, &second, "create main");
    done(servers, &second, &format!("move {asked} main"));
    second
}

#[test]
fn a_network_is_made_once_and_says_what_comes_next() {
    let (servers, home) = Servers::new(&["one"]);
    assert_eq!(done(&servers, &home, "create main").0, "network main: made, it has no server yet\nNext: azproxy network move SERVER main\n");
    assert_eq!((kept(&home), servers.given()), (None, Vec::new()), "an empty network has no list");
    done(&servers, &home, "move one main");
    let again = fails(&servers, &home, "create main");
    assert_eq!((again.code.as_str(), again.exit), ("network-exists", exit::REFUSED));
    assert_eq!(home.network("main").unwrap().members, ["one"], "RED when the second one empties it");
    for bad in ["", ".x", "x*", "a b", "a/b", "../x", "a@b", "a:b"] {
        let ((status, ..), _) = typed_words(&servers, &home, &["create", bad]);
        assert_eq!(status.unwrap_err().exit, 64, "{bad:?}");
    }
    assert_eq!(home.network_names(), ["main"]);
}

#[test]
fn a_word_too_many_or_too_few_changes_nothing() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    for line in ["create x --forget", "remove one --forget", "create", "create a b", "move", "move one", "move one main x", "remove", "remove one two", "delete", "delete main x", "add main one", "list", "show main", "create other --json", "remove one --json"] {
        assert_eq!(fails(&servers, &home, line).exit, 64, "{line}");
    }
    assert_eq!((home.network_names(), kept(&home), servers.given()), (names(&["main"]), listed(1, &["one", "two"]), Vec::new()));
}

/// RED when the members change here and no list is signed: the others go on giving every version to a server that is out.
#[test]
fn a_change_of_the_members_signs_a_list_and_gives_it_to_those_that_are_in() {
    let (servers, home) = Servers::new(&["one", "two"]);
    done(&servers, &home, "create main");
    let ((status, out, err), brought) = typed_words(&servers, &home, &["move", "one", "main"]);
    assert_eq!((status.unwrap(), brought), (0, vec![("main".to_string(), "one".to_string())]), "{out}{err}");
    assert!(out.contains("network main: one is in it now, 1 server\n"), "{out}");
    assert_eq!((kept(&home), servers.given(), servers.joined("one")), (listed(1, &["one"]), names(&["one"]), is_in("main")));
    done(&servers, &home, "move one main");
    assert_eq!((kept(&home), servers.given()), (listed(1, &["one"]), Vec::new()), "a member that is one already signs nothing");
    done(&servers, &home, "move two main");
    assert_eq!((kept(&home), servers.given(), servers.joined("two")), (listed(2, &["one", "two"]), names(&["one", "two"]), is_in("main")));
    // It is off when it is taken out, and the others refuse it all the same.
    servers.silence("two", true);
    let (out, _) = done(&servers, &home, "remove two");
    assert!(out.contains("network main: two is out of it, 1 server\n"), "{out}");
    assert!(out.contains("server list of main: serial 3, 1 server; given to one") && out.contains("two was not told that it is out"), "{out}");
    assert_eq!((kept(&home), servers.held("one"), servers.held("two")), (listed(3, &["one"]), listed(3, &["one"]), listed(2, &["one", "two"])));
}

/// The help says that a server that was off is told by the same command later. RED when that command takes the old list on the server for a move by another
/// computer, and refuses each time.
#[test]
fn a_server_that_was_off_hears_that_it_is_out_when_the_same_command_is_typed_again() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    servers.silence("two", true);
    done(&servers, &home, "remove two");
    servers.silence("two", false);
    let (out, _) = done(&servers, &home, "remove two");
    assert!(out.contains("two knows that it is out"), "{out}");
    assert_eq!((servers.held("two"), servers.joined("two"), servers.held("one")), (None, Joined::NoNetwork, listed(2, &["one"])));
}

/// The other half: a second computer has put `two` into the same network again since. The person at the first one does not know that. RED when the command takes
/// `two` for a server that missed its removal, and so takes back what the second computer did.
#[test]
fn a_server_that_another_computer_put_into_the_same_network_again_is_not_taken_for_one_that_was_off() {
    let (servers, first) = Servers::new(&["one", "two"]);
    servers.found(&first, "main", &["one", "two"]);
    done(&servers, &first, "remove two");
    let second = second(&servers, &first, &["one", "two"], "one");
    done(&servers, &second, "move two main");
    let both = listed(3, &["one", "two"]);
    assert_eq!((servers.held("one"), servers.held("two")), (both.clone(), both.clone()));
    servers.given();
    let failure = fails(&servers, &first, "remove two");
    assert_eq!((failure.code.as_str(), failure.exit), ("other-network", exit::REFUSED), "{}", failure.message);
    assert_eq!((servers.held("one"), servers.held("two"), servers.given()), (both.clone(), both.clone(), Vec::new()));
    // This computer knows it now, and the same command means the new membership.
    assert_eq!((kept(&first), first.network("main").unwrap().members), (both, names(&["one", "two"])));
    done(&servers, &first, "remove two");
    assert_eq!((servers.held("one"), servers.joined("two")), (listed(4, &["one"]), Joined::NoNetwork));
}

/// `install` signs the list anew while no server answers. RED when the servers are noted after the list was signed: nothing says then that they lack the change.
#[test]
fn the_servers_that_lack_a_change_are_noted_before_it_is_signed() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    with_port(&home, &servers, "one", 8080);
    silence(&servers, &["one", "two"], true);
    let done = serverlist::renew(&servers, &home, "main", "one", no_names, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new());
    assert!(matches!(&done, Renewed::NotSigned(failure) if failure.code == "nobody-says"), "{done:?}");
    assert_eq!((serverlist::undelivered(&home, "main"), serverlist::last_change(&home, "main").unwrap()), (names(&["one", "two"]), Change::HereOnly));
}

/// RED when two commands of one computer ask the servers and sign at the same time: each goes on from the list that it has read.
#[test]
fn a_network_that_another_command_is_changing_is_not_signed() {
    let (servers, home) = Servers::new(&["one"]);
    servers.found(&home, "main", &["one"]);
    with_port(&home, &servers, "one", 8080);
    let hasty = home.clone().with_lock_wait(std::time::Duration::from_millis(1));
    let again = || serverlist::renew(&servers, &hasty, "main", "one", no_names, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new());
    let turn = home.turn("main").unwrap();
    let done = again();
    assert!(matches!(&done, Renewed::NotSigned(failure) if failure.exit == exit::TRY_LATER && failure.message.contains("is being changed")), "{done:?}");
    drop(turn);
    assert!(matches!(again(), Renewed::Signed(done) if done.list.serial == 2));
}

/// Without a control key nothing is signed, and none is made: no server would trust it.
#[test]
fn without_the_key_of_the_owner_no_list_is_signed_and_the_next_command_makes_up_for_it() {
    let (servers, home) = Servers::new(&["one"]);
    done(&servers, &home, "create main");
    let (key, away) = (home.control_key_file(), home.dir().join("away"));
    std::fs::rename(&key, &away).unwrap();
    let (status, _, err) = typed(&servers, &home, "move one main");
    assert!(status.is_err() && !key.exists() && servers.given().is_empty(), "{err}");
    assert!(err.contains("Next: azproxy network move one main"), "{err}");
    std::fs::rename(&away, &key).unwrap();
    done(&servers, &home, "move one main");
    assert_eq!((servers.held("one"), servers.given()), (listed(1, &["one"]), names(&["one"])));
}

/// The owner takes a server out while no server can be reached. RED when the command says that all is well although nobody has the list, when the number goes up
/// with every try, or when the removal is forgotten.
#[test]
fn a_removal_that_no_server_took_is_made_up_for_when_one_answers() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    with_port(&home, &servers, "one", 8080);
    servers.silence("two", true);
    for _ in 0..2 {
        let (status, _, err) = typed(&servers, &home, "move one main");
        assert_eq!(status.unwrap(), exit::TRY_LATER, "{err}");
        assert!(err.contains("the new list of main is not on two") && err.contains("Next: azproxy network move one main"), "{err}");
        assert_eq!((kept(&home), serverlist::undelivered(&home, "main"), servers.given()), (listed(2, &["one", "two"]), names(&["two"]), names(&["one"])), "the same list is given again, and the number stays");
    }
    // Now one does not answer either: nobody would take a list, and nobody says whether another computer signed one.
    servers.silence("one", true);
    for _ in 0..2 {
        let failure = fails(&servers, &home, "remove two");
        assert_eq!((failure.code.as_str(), failure.exit), ("nobody-says", exit::TRY_LATER));
        assert!(failure.message.contains("so no server list was signed. Next: the same command again"), "{}", failure.message);
        assert_eq!(serverlist::last_change(&home, "main").unwrap(), Change::HereOnly);
    }
    assert_eq!((kept(&home), servers.given()), (listed(2, &["one", "two"]), Vec::new()));
    servers.silence("one", false);
    let (_, err) = done(&servers, &home, "move one main");
    assert!(err.contains("two was taken out of main before") && err.contains("azproxy network move two main"), "{err}");
    assert_eq!((servers.held("one"), servers.given()), (listed(3, &["one"]), names(&["one"])));
    assert_eq!(serverlist::last_change(&home, "main").unwrap(), Change::OnServers);
    done(&servers, &home, "move one main");
    assert!(servers.given().is_empty(), "delivered: nothing more to give");
    // two is back, and still has the list that names it.
    servers.silence("two", false);
    let (out, _) = done(&servers, &home, "remove two");
    assert!(out.contains("two knows that it is out"), "{out}");
    assert_eq!((servers.held("two"), kept(&home)), (None, listed(3, &["one"])));
}

/// A server that joins has to take the new list. RED when it is taken out of its network and then cannot be put into the other one: it would be in none.
#[test]
fn a_move_that_cannot_work_changes_nothing() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    done(&servers, &home, "create blog");
    home.save_network(&Network { name: "full".to_string(), epoch: 0, members: (1..=MAX_MEMBERS).map(|at| format!("p{at:02}")).collect() }).unwrap();
    let nothing_changed = |line: &str| {
        assert_eq!((kept(&home), home.network("main").unwrap().members, servers.given()), (listed(1, &["one", "two"]), names(&["one", "two"]), Vec::new()), "{line}");
        assert_eq!((servers.joined("one"), kept_of(&home, "blog")), (is_in("main"), None), "{line}");
    };
    for (line, code, exit) in [("move one nowhere", "unknown-network", exit::REFUSED), ("move ghost main", "unknown-proxy", exit::REFUSED), ("move one full", "sdt-network-full", exit::REFUSED)] {
        let failure = fails(&servers, &home, line);
        assert_eq!((failure.code.as_str(), failure.exit), (code, exit), "{line}: {}", failure.message);
        nothing_changed(line);
    }
    assert!(!home.network_names().contains(&"nowhere".to_string()), "a slip of the pen makes no network");
    servers.silence("one", true);
    for line in ["move one blog", "move one main"] {
        let failure = fails(&servers, &home, line);
        assert_eq!(failure.exit, exit::TRY_LATER, "{line}");
        assert!(failure.message.ends_with("Nothing was changed"), "{line}: {}", failure.message);
        nothing_changed(line);
    }
}

/// RED when the server is put into the new network first: it refuses a second one, and the old ones go on with it.
#[test]
fn a_move_takes_the_server_out_of_its_old_network_first() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    done(&servers, &home, "create blog");
    let ((status, out, err), brought) = typed_words(&servers, &home, &["move", "two", "blog"]);
    assert_eq!((status.unwrap(), brought), (0, vec![("blog".to_string(), "two".to_string())]), "{out}{err}");
    assert_eq!(servers.given(), ["one", "two", "two"], "one hears that two left, two hears it, and then it gets the list of blog");
    assert_eq!((servers.held("one"), servers.held("two"), servers.joined("two")), (listed(2, &["one"]), None, is_in("blog")));
    assert_eq!((kept_of(&home, "blog"), home.network("main").unwrap().members, home.network("blog").unwrap().members), (listed(1, &["two"]), names(&["one"]), names(&["two"])));
}

/// The list names the key of a server that was taken out as removed for ever. RED when the server is put in again with that key: every server refuses the list, or
/// the removal does not count any more.
#[test]
fn a_server_that_is_moved_back_gets_a_new_key_for_its_links() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    let old = home.record("two").unwrap().link;
    done(&servers, &home, "create blog");
    done(&servers, &home, "move two blog");
    done(&servers, &home, "move two main");
    let new = home.record("two").unwrap().link;
    assert_ne!(new, old);
    assert_eq!(new, servers.record("two").link, "the record here says the key that is on the server");
    let list = serverlist::saved(&home, "main").unwrap().list().unwrap();
    assert_eq!((said(&list), list.members[1].link), ((3, names(&["one", "two"])), new));
    let text = std::fs::read_to_string(home.dir().join("lists/main.txt")).unwrap();
    assert!(text.contains(&old.to_string()), "the old key stays refused: {text}");
    assert_eq!((servers.held("one"), servers.held("two"), servers.joined("two")), (listed(3, &["one", "two"]), listed(3, &["one", "two"]), is_in("main")));
    assert_eq!(kept_of(&home, "blog"), listed(2, &[]));
}

/// one is off while two goes from main to blog. RED when the same command again does not know any more that main has to hear of it.
#[test]
fn a_move_that_did_not_end_is_finished_by_the_same_command() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    done(&servers, &home, "create blog");
    servers.silence("one", true);
    let (status, out, err) = typed(&servers, &home, "move two blog");
    assert_eq!((status.unwrap(), servers.joined("two")), (exit::TRY_LATER, is_in("blog")), "{out}{err}");
    assert!(err.contains("a server that was taken out keeps its access there\nNext: azproxy network move two blog"), "{err}");
    assert_eq!(servers.held("one"), listed(1, &["one", "two"]));
    servers.silence("one", false);
    servers.given();
    done(&servers, &home, "move two blog");
    assert_eq!((servers.held("one"), servers.given()), (listed(2, &["one"]), names(&["one"])));
    assert_eq!((servers.joined("two"), kept_of(&home, "blog"), still_in(&home, "two").unwrap()), (is_in("blog"), listed(1, &["two"]), names(&["blog"])));
    done(&servers, &home, "move two blog");
    assert!(servers.given().is_empty(), "it is all done");
}

/// `blog` was named here for `one`, and no list of it was ever signed: a computer without its key stopped there. RED when that keeps `one` in `main`, because nobody
/// can say who is in `blog`.
#[test]
fn a_network_that_never_had_a_list_holds_no_server() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    home.save_network(&Network { name: "blog".to_string(), epoch: 0, members: names(&["one"]) }).unwrap();
    done(&servers, &home, "remove one");
    assert_eq!((servers.joined("one"), servers.held("two")), (Joined::NoNetwork, listed(2, &["two"])));
    assert!(still_in(&home, "one").unwrap().is_empty());
}

/// A list is the whole network. RED when a computer that knows a part of the servers signs the others out.
#[test]
fn a_second_computer_keeps_the_servers_that_it_does_not_know_and_both_changes_hold() {
    let (servers, first) = Servers::new(&["one", "three", "two"]);
    let place = crate::position::Position { lat: 48_137_000, lon: 11_575_000, label: None };
    first.save_place("one", &place).unwrap();
    servers.found(&first, "main", &["one", "two"]);
    let second = servers.computer("second", &first, &["one", "three"]);
    // It has the network by name only: one says what is in it.
    done(&servers, &second, "create main");
    let (out, _) = done(&servers, &second, "move three main");
    assert!(out.contains("one holds a newer server list than this computer had") && out.contains("New here: one, two.") && out.contains("without a login here or with another key: two."), "{out}");
    assert!(out.contains("given to one, three; two without a login on this computer: from the other servers"), "{out}");
    let all = listed(2, &["one", "three", "two"]);
    assert_eq!((kept(&second), servers.held("one"), servers.held("three")), (all.clone(), all.clone(), all));
    // An install there changes nothing about two.
    let again = |home: &Home| serverlist::renew(&servers, home, "main", "one", no_names, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new());
    assert!(matches!(again(&second), Renewed::Same));
    with_port(&second, &servers, "one", 8080);
    assert!(matches!(again(&second), Renewed::Signed(done) if done.list.serial == 3 && done.list.members.len() == 3 && done.others == ["two"]));
    // The first computer has the list of before; it goes on from the newest one.
    let (out, _) = done(&servers, &first, "remove two");
    assert!(out.contains("New here: three."), "{out}");
    assert_eq!((servers.held("one"), servers.held("three"), servers.held("two")), (listed(4, &["one", "three"]), listed(4, &["one", "three"]), None));
    // It knew one under another port, and this command was not about one. The second computer does not know its place, and left it as it was.
    let one = serverlist::saved(&first, "main").unwrap().list().unwrap().members[0].clone();
    assert_eq!((one.port, one.place), (Some(8080), Some(place)));
    // Back on the second one: two is out here as well, and does not come back.
    done(&servers, &second, "move one main");
    assert_eq!((servers.held("three"), second.network("main").unwrap().members), (listed(4, &["one", "three"]), names(&["one", "three"])));
}

/// Two people put servers into one network, each from a computer of their own, and both call one `two`. RED when the second machine takes the place of the first: the
/// others would send no visitor and no version to that one any more, and nobody would have said so.
#[test]
fn a_machine_does_not_take_the_place_of_another_one_that_has_its_name_in_the_network() {
    let (servers, first) = Servers::new(&["one", "three", "two"]);
    servers.found(&first, "main", &["one", "two"]);
    // The new machine is the one at the address of three, and it is called two here.
    let second = servers.computer("second", &first, &["one", "three"]);
    second.save_record(&ProxyRecord { name: "two".to_string(), ..servers.record("three") }).unwrap();
    done(&servers, &second, "create main");
    // The same command again is refused again.
    for _ in 0..2 {
        let failure = fails(&servers, &second, "move two main");
        assert_eq!((failure.code.as_str(), failure.exit), ("name-taken", exit::REFUSED), "{}", failure.message);
        assert!(failure.message.contains("azproxy network remove two"), "{}", failure.message);
        assert_eq!((servers.held("one"), servers.given(), servers.joined("three")), (listed(1, &["one", "two"]), Vec::new(), Joined::NoNetwork));
        // It knows the other one now, so the command that the message names works, and the machine here is not taken for that one.
        assert_eq!((kept(&second), second.network("main").unwrap().members), (listed(1, &["one", "two"]), names(&["one"])));
    }
    // The person says that the other one is gone: now the name is free.
    done(&servers, &second, "remove two");
    assert_eq!(servers.held("one"), listed(2, &["one"]));
    done(&servers, &second, "move two main");
    assert_eq!((servers.held("one"), servers.held("three")), (listed(3, &["one", "two"]), listed(3, &["one", "two"])));
}

#[test]
fn a_server_without_a_login_here_is_taken_out_by_its_name() {
    let (servers, first) = Servers::new(&["one", "two"]);
    servers.found(&first, "main", &["one", "two"]);
    let second = second(&servers, &first, &["one"], "one");
    assert!(servers.given().is_empty(), "a computer that takes a list over signs none");
    assert_eq!(fails(&servers, &second, "remove nobody").code, "not-a-member");
    let (out, _) = done(&servers, &second, "remove two");
    assert!(out.contains("two was not told that it is out"), "{out}");
    assert_eq!(servers.held("one"), listed(2, &["one"]));
}

/// A computer whose copy of the list is damaged or gone, while the servers that it knows are off: it cannot know who else is in the network. RED when it signs a
/// list of the servers that it knows, which takes four out.
#[test]
fn a_damaged_or_missing_list_here_signs_nobody_out_while_no_server_answers() {
    for is_there in [true, false] {
        let (servers, first) = Servers::new(&["four", "one", "two"]);
        servers.found(&first, "main", &["four", "one", "two"]);
        let second = second(&servers, &first, &["one", "two"], "one");
        let path = second.dir().join("lists/main.txt");
        if is_there {
            std::fs::write(&path, "torn").unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
        }
        silence(&servers, &["one", "two"], true);
        let failure = fails(&servers, &second, "move one main");
        assert_eq!(failure.exit, exit::TRY_LATER);
        assert!(failure.message.ends_with("Nothing was changed"), "{}", failure.message);
        for _ in 0..2 {
            let failure = fails(&servers, &second, "remove two");
            assert_eq!((failure.code.as_str(), failure.exit, failure.message.contains("on this computer is damaged")), ("nobody-says", exit::TRY_LATER, is_there), "{}", failure.message);
        }
        assert_eq!((servers.given(), kept(&second)), (Vec::new(), None));
        // One is back and says who is in it. four, which this computer does not know, stays, and two is out: a person said so.
        servers.silence("one", false);
        done(&servers, &second, "move one main");
        assert_eq!((kept(&second), servers.held("one")), (listed(2, &["four", "one"]), listed(2, &["four", "one"])));
        assert_eq!(servers.held("four"), listed(1, &["four", "one", "two"]), "it takes the new one from one at its next look");
    }
}

/// The command to type next names a server that it can be typed with.
#[test]
fn the_server_to_type_next_is_one_that_this_computer_has_a_login_for() {
    let (servers, first) = Servers::new(&["four", "one"]);
    let second = servers.computer("second", &first, &["one"]);
    let missing = names(&["four", "one"]);
    assert_eq!(super::super::to_give_the_list(&second, "main", "four", &missing), "azproxy network move one main   (until this command ends with 0)");
    assert_eq!(super::super::to_give_the_list(&second, "main", "four", &missing[..1]), "azproxy install USER@SERVER --name four --network main");
}

/// The last server that this computer has a login for is taken out: none of those that stay hears of it from here. RED when that ends with 0.
#[test]
fn a_removal_that_no_server_that_stays_heard_of_is_no_success() {
    let (servers, first) = Servers::new(&["four", "one", "two"]);
    servers.found(&first, "main", &["four", "one", "two"]);
    let second = second(&servers, &first, &["two"], "two");
    let (status, out, err) = typed(&servers, &second, "remove two");
    assert_eq!(status.unwrap(), exit::TRY_LATER, "{out}{err}");
    assert!(out.contains("four did not take it (this computer has no login for it)") && out.contains("no server has this list"), "{out}");
    assert!(err.contains("has no login for the servers that stay in main") && err.contains("--name four --network main"), "{err}");
    assert_eq!((serverlist::undelivered(&second, "main"), serverlist::last_change(&second, "main").unwrap()), (names(&["four", "one"]), Change::HereOnly));
    servers.tell(&second, &["one"]);
    done(&servers, &second, "move one main");
    assert_eq!((servers.held("one"), servers.held("two")), (listed(2, &["four", "one"]), None));
    assert_eq!(serverlist::last_change(&second, "main").unwrap(), Change::OnServers);
}

/// A computer that is behind is offline while a person takes a server out there, and types what the command says until it ends with 0.
#[test]
fn a_removal_on_a_computer_that_is_behind_and_offline_holds_when_the_servers_answer_again() {
    let all = ["four", "one", "three", "two"];
    let (servers, first) = Servers::new(&all);
    servers.found(&first, "main", &["one", "three", "two"]);
    let second = second(&servers, &first, &["one", "three", "two"], "one");
    // The first computer goes on: the servers are two lists further, with the same names.
    done(&servers, &first, "move four main");
    done(&servers, &first, "remove four");
    silence(&servers, &all, true);
    for _ in 0..3 {
        assert_eq!(fails(&servers, &second, "remove three").code, "nobody-says");
    }
    assert_eq!(kept(&second), listed(1, &["one", "three", "two"]), "the number does not go up while nobody answers");
    silence(&servers, &all, false);
    let (out, _) = done(&servers, &second, "move one main");
    assert_eq!((servers.held("one"), servers.held("two")), (listed(4, &["one", "two"]), listed(4, &["one", "two"])));
    assert!(!out.contains("New here"), "{out}");
    done(&servers, &second, "remove three");
    assert_eq!((servers.held("three"), servers.held("one")), (None, listed(4, &["one", "two"])));
}

/// The same, when the servers changed in the meantime: one was put in elsewhere, and one was taken out. RED when each try counts the number up: the list of this
/// computer would beat the one of the servers, and bring `three` back.
#[test]
fn a_command_that_is_typed_again_and_again_offline_does_not_beat_the_list_of_the_servers() {
    let all = ["five", "four", "one", "three", "two"];
    let (servers, first) = Servers::new(&all);
    servers.found(&first, "main", &["one", "three", "two"]);
    let second = second(&servers, &first, &["five", "one", "three", "two"], "one");
    done(&servers, &first, "remove three");
    done(&servers, &first, "move four main");
    silence(&servers, &all, true);
    for _ in 0..4 {
        assert_eq!(fails(&servers, &second, "remove two").code, "nobody-says");
    }
    // A server that joins answers, and the ones that are in do not: the list is signed once, however often it is given.
    servers.silence("five", false);
    for _ in 0..4 {
        assert_eq!(typed(&servers, &second, "move five main").0.unwrap(), exit::TRY_LATER);
    }
    assert_eq!(kept(&second), listed(2, &["five", "one", "three"]));
    silence(&servers, &all, false);
    done(&servers, &second, "move five main");
    assert_eq!((servers.held("one"), servers.held("five")), (listed(4, &["five", "four", "one"]), listed(4, &["five", "four", "one"])));
}

/// One server takes the list without the server that a person took out, and a silent one holds a newer list that still names it. RED when the removal counts as
/// known after the first server took it.
#[test]
fn a_removal_is_noted_until_every_server_has_a_list_without_the_server() {
    let (servers, first) = Servers::new(&["four", "one", "three", "two"]);
    servers.found(&first, "main", &["one", "three", "two"]);
    let second = second(&servers, &first, &["one", "three", "two"], "one");
    servers.silence("one", true);
    for line in ["move four main", "remove four"] {
        assert_eq!(typed(&servers, &first, line).0.unwrap(), exit::TRY_LATER, "{line}");
    }
    servers.silence("one", false);
    silence(&servers, &["three", "two"], true);
    assert_eq!(typed(&servers, &second, "remove three").0.unwrap(), exit::TRY_LATER);
    assert_eq!((servers.held("one"), servers.held("two")), (listed(2, &["one", "two"]), listed(3, &["one", "three", "two"])));
    silence(&servers, &["three", "two"], false);
    done(&servers, &second, "move two main");
    assert_eq!((servers.held("one"), servers.held("two")), (listed(4, &["one", "two"]), listed(4, &["one", "two"])));
    assert!(!serverlist::is_leaving(&second, "main", "three"), "every server has it");
    done(&servers, &second, "remove three");
    assert_eq!(servers.held("three"), None);
}

/// A person takes a server out, and the list cannot be signed. What was decided holds for the next list, also when that is about another server.
#[test]
fn a_signing_that_fails_loses_no_removal() {
    let (servers, home) = Servers::new(&["one", "three", "two"]);
    servers.found(&home, "main", &["one", "three", "two"]);
    let (key, away) = (home.control_key_file(), home.dir().join("away"));
    let without_key = |line: &str| {
        std::fs::rename(&key, &away).unwrap();
        let (status, out, err) = typed(&servers, &home, line);
        std::fs::rename(&away, &key).unwrap();
        assert!(status.is_err(), "{out}{err}");
    };
    without_key("remove three");
    assert_eq!(servers.held("three"), listed(1, &["one", "three", "two"]));
    let (_, err) = done(&servers, &home, "move one main");
    assert_eq!(servers.held("two"), listed(2, &["one", "two"]));
    assert!(err.contains("three was taken out of main before") && err.contains("azproxy network move three main"), "{err}");
    let (_, err) = done(&servers, &home, "move three main");
    assert_eq!((servers.held("two"), servers.held("three")), (listed(3, &["one", "three", "two"]), listed(3, &["one", "three", "two"])));
    assert!(!err.contains("before"), "a list was signed since: {err}");
    // The later word counts.
    without_key("remove three");
    done(&servers, &home, "move three main");
    assert_eq!(servers.held("two").unwrap().1, ["one", "three", "two"]);
    // Another computer signs a list with it in the meantime.
    without_key("remove three");
    let second = servers.computer("second", &home, &["one", "two"]);
    with_port(&second, &servers, "one", 8080);
    done(&servers, &second, "create main");
    done(&servers, &second, "move one main");
    assert_eq!(servers.held("two").unwrap().1, ["one", "three", "two"]);
    done(&servers, &home, "move one main");
    assert_eq!(servers.held("two").unwrap().1, ["one", "two"]);
}

/// Two computers signed at the same time, and the lists name the same servers: half of the servers know one of them by an old port. RED when the same number and the
/// same names count as one list: they would stay apart for ever.
#[test]
fn two_lists_with_one_number_and_the_same_names_are_no_agreement() {
    let (servers, first) = Servers::new(&["one", "two"]);
    servers.found(&first, "main", &["one", "two"]);
    let second = second(&servers, &first, &["one", "two"], "one");
    let at = |home: &Home, name: &str, port: u16, silent: &str| {
        servers.silence(silent, true);
        with_port(home, &servers, name, port);
        assert_eq!(typed(&servers, home, &format!("move {name} main")).0.unwrap(), exit::TRY_LATER);
        servers.silence(silent, false);
    };
    at(&first, "one", 8080, "two");
    at(&second, "two", 9090, "one");
    assert_eq!((servers.held("one").unwrap().0, servers.held("two").unwrap().0), (2, 2));
    // A third computer that sees both.
    let third = servers.computer("third", &first, &["one", "two"]);
    with_port(&third, &servers, "one", 8080);
    with_port(&third, &servers, "two", 9090);
    done(&servers, &third, "create main");
    servers.given();
    done(&servers, &third, "move one main");
    assert_eq!(servers.given(), ["one", "two"]);
    assert_eq!((servers.held("one"), servers.held("two")), (listed(3, &["one", "two"]), listed(3, &["one", "two"])));
    done(&servers, &third, "move one main");
    assert!(servers.given().is_empty(), "they agree now");
}

/// Two computers changed the network while each saw other servers: one took three out, the other put four in. Both words of the owner count. RED when the next list has
/// only the change of one of them.
#[test]
fn of_two_lists_with_one_number_the_next_one_has_both_changes() {
    let (servers, first) = Servers::new(&["four", "one", "three", "two"]);
    servers.found(&first, "main", &["one", "three", "two"]);
    let second = servers.computer("second", &first, &["four", "one", "three", "two"]);
    done(&servers, &second, "create main");
    silence(&servers, &["three", "two"], true);
    assert_eq!(typed(&servers, &first, "remove three").0.unwrap(), exit::TRY_LATER);
    silence(&servers, &["three", "two"], false);
    servers.silence("one", true);
    assert_eq!(typed(&servers, &second, "move four main").0.unwrap(), exit::TRY_LATER);
    servers.silence("one", false);
    assert_eq!((servers.held("one"), servers.held("two")), (listed(2, &["one", "two"]), listed(2, &["four", "one", "three", "two"])));
    let (_, err) = done(&servers, &first, "move one main");
    assert!(err.contains("two computers of yours changed main at the same time, and the change that put four in was lost"), "{err}");
    for name in ["four", "one", "two"] {
        assert_eq!(servers.held(name), listed(3, &["four", "one", "two"]), "{name}");
    }
}

/// A backup of the owner's computer from before a server was taken out names that server as one of the network, and its list does too.
#[test]
fn an_old_backup_does_not_bring_a_removed_server_back() {
    let (servers, first) = Servers::new(&["one", "three", "two"]);
    servers.found(&first, "main", &["one", "three", "two"]);
    let backup = servers.computer("backup", &first, &["one", "three", "two"]);
    backup.save_network(&first.network("main").unwrap()).unwrap();
    azdrive_cli::tools::perm::make_private_dir(&backup.dir().join("lists")).unwrap();
    for file in ["main.txt", "owner.pub"] {
        std::fs::copy(first.dir().join("lists").join(file), backup.dir().join("lists").join(file)).unwrap();
    }
    assert_eq!(kept(&backup), listed(1, &["one", "three", "two"]), "the backup is one that can be read");
    done(&servers, &first, "remove three");
    servers.given();
    let (out, _) = done(&servers, &backup, "move two main");
    assert!(servers.given().is_empty() && out.contains("No longer in it: three."), "{out}");
    assert_eq!((kept(&backup), backup.network("main").unwrap().members), (listed(2, &["one", "two"]), names(&["one", "two"])));
    assert!(matches!(serverlist::renew(&servers, &backup, "main", "two", no_names, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()), Renewed::Same));
    // Only the word of the owner brings it back, and with a new key.
    let old = backup.record("three").unwrap().link;
    done(&servers, &backup, "move three main");
    assert_eq!((servers.held("one"), servers.held("three")), (listed(3, &["one", "three", "two"]), listed(3, &["one", "three", "two"])));
    assert_ne!(backup.record("three").unwrap().link, old);
}

#[test]
fn a_server_that_does_not_answer_stops_no_change_and_gets_the_list_when_it_is_back() {
    let (servers, home) = Servers::new(&["one", "three", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    servers.silence("two", true);
    let (status, out, err) = typed(&servers, &home, "move three main");
    assert_eq!(status.unwrap(), exit::TRY_LATER, "{out}{err}");
    assert!(err.contains("two did not say which server list of main it holds") && err.contains("it gets the new list from the others when it is back"), "{err}");
    assert_eq!((servers.held("one"), servers.held("two")), (listed(2, &["one", "three", "two"]), listed(1, &["one", "two"])));
    servers.silence("two", false);
    done(&servers, &home, "move three main");
    assert_eq!(servers.held("two"), listed(2, &["one", "three", "two"]));
}

/// This computer has the id of a key that the server does not have (a record from a backup). RED when the command ends with 0: the server is in no list that works.
#[test]
fn a_server_with_another_key_than_the_record_says_does_not_take_the_list() {
    let (servers, home) = Servers::new(&["one"]);
    servers.found(&home, "main", &["one"]);
    home.save_record(&ProxyRecord { link: crate::fixtures::link(6), ..servers.record("one") }).unwrap();
    let (status, out, err) = typed(&servers, &home, "move one main");
    assert_eq!((status.unwrap(), servers.held("one")), (exit::TRY_LATER, listed(1, &["one"])), "{out}{err}");
    assert!(err.contains("the new list of main is not on one"), "{err}");
    servers.tell(&home, &["one"]);
    done(&servers, &home, "move one main");
    assert_eq!((servers.held("one"), servers.joined("one")), (listed(3, &["one"]), is_in("main")));
}

/// Two computers of the owner. The first one has `fra1` in `shop`, and the second one has moved it to `blog` since.
fn moved_by_another_computer() -> (Servers, Home, Home) {
    let all = ["blog1", "fra1", "shop1"];
    let (servers, first) = Servers::new(&all);
    servers.found(&first, "shop", &["fra1", "shop1"]);
    let second = servers.computer("second", &first, &all);
    done(&servers, &second, "create blog");
    done(&servers, &second, "move blog1 blog");
    // The second one does not know `shop`: fra1 says that it is in it.
    done(&servers, &second, "move fra1 blog");
    assert_eq!((servers.joined("fra1"), held_of(&servers, "shop1", "shop")), (is_in("blog"), listed(2, &["shop1"])));
    servers.given();
    (servers, first, second)
}

/// The person at the first computer types `network remove fra1` and means `shop`. RED when that takes it out of `blog`, which nobody there has heard of.
#[test]
fn a_server_that_another_computer_has_moved_stays_where_it_is() {
    let (servers, first, _second) = moved_by_another_computer();
    let failure = fails(&servers, &first, "remove fra1");
    assert_eq!((failure.code.as_str(), failure.exit), ("other-network", exit::REFUSED));
    assert!(failure.message.contains("fra1 is in the network blog now") && failure.message.ends_with("azproxy network remove fra1"), "{}", failure.message);
    for server in ["blog1", "fra1"] {
        assert_eq!(held_of(&servers, server, "blog"), listed(2, &["blog1", "fra1"]), "{server}");
    }
    assert!(servers.given().is_empty());
    // This computer knows it now, and the same command means the new network.
    assert_eq!((still_in(&first, "fra1").unwrap(), first.network("shop").unwrap().members), (names(&["blog"]), names(&["shop1"])));
    done(&servers, &first, "remove fra1");
    assert_eq!((servers.joined("fra1"), held_of(&servers, "blog1", "blog")), (Joined::NoNetwork, listed(3, &["blog1"])));
    assert_eq!(held_of(&servers, "shop1", "shop"), listed(2, &["shop1"]));
}

/// A stranger took over `fra1`, which was in `blog` before it came into `shop`, and it shows its old list of `blog`. RED when its own word keeps it in `shop`.
#[test]
fn a_server_that_only_says_that_it_was_moved_is_taken_out_of_the_network_that_still_names_it() {
    let (servers, home) = Servers::new(&["blog1", "fra1", "shop1"]);
    servers.found(&home, "blog", &["blog1", "fra1"]);
    let [old, list] = ["blog", "shop"].map(|network| serverlist::file(&servers.store("fra1"), network));
    let signed = std::fs::read(&old).unwrap();
    // The computer that types the command knows `shop` alone.
    done(&servers, &home, "remove fra1");
    let second = servers.computer("second", &home, &["fra1", "shop1"]);
    servers.found(&second, "shop", &["fra1", "shop1"]);
    std::fs::rename(&list, list.with_extension("away")).unwrap();
    std::fs::write(&old, signed).unwrap();
    let (out, err) = done(&servers, &second, "remove fra1");
    assert!(err.contains("fra1 says that it is in the network blog") && out.contains("network shop: fra1 is out of it"), "{out}{err}");
    assert_eq!((held_of(&servers, "shop1", "shop"), kept_of(&second, "shop")), (listed(2, &["shop1"]), listed(2, &["shop1"])));
}

/// The same while `fra1` is off, so that nobody can tell the first computer where it is.
#[test]
fn a_server_that_another_computer_has_moved_and_that_is_off_loses_only_the_network_that_is_known_here() {
    let (servers, first, second) = moved_by_another_computer();
    servers.silence("fra1", true);
    done(&servers, &first, "remove fra1");
    assert_eq!((first.network_names(), first.network("shop").unwrap().members), (names(&["shop"]), names(&["shop1"])));
    servers.silence("fra1", false);
    assert_eq!((servers.joined("fra1"), held_of(&servers, "blog1", "blog"), kept_of(&second, "blog")), (is_in("blog"), listed(2, &["blog1", "fra1"]), listed(2, &["blog1", "fra1"])));
}

/// Two lists here are damaged, so each of them may name `one`, and `one` is off. RED when the command takes it out of a network by a guess.
#[test]
fn with_two_damaged_lists_nobody_guesses_which_network_is_meant() {
    let (servers, home) = Servers::new(&["one", "three", "two"]);
    servers.found(&home, "blog", &["three"]);
    servers.found(&home, "shop", &["two"]);
    let texts = ["blog", "shop"].map(|network| home.dir().join("lists").join(format!("{network}.txt")));
    texts.iter().for_each(|text| std::fs::write(text, "torn").unwrap());
    servers.silence("one", true);
    let failure = fails(&servers, &home, "remove one");
    assert_eq!((failure.code.as_str(), failure.exit), ("list-damaged", exit::CONFIG), "{}", failure.message);
    assert!(failure.message.contains("blog, shop") && failure.message.contains("Nothing was changed"), "{}", failure.message);
    assert!(servers.given().is_empty() && texts.iter().all(|text| std::fs::read_to_string(text).unwrap() == "torn"));
    assert_eq!((home.network("blog").unwrap().members, home.network("shop").unwrap().members), (names(&["three"]), names(&["two"])));
}

/// RED when a server that is off counts as one in no network: another computer may have put it into one.
#[test]
fn a_server_in_no_network_by_the_files_here_is_asked_and_one_that_is_off_is_not_judged() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["two"]);
    let failure = fails(&servers, &home, "remove one");
    assert_eq!((failure.code.as_str(), failure.exit), ("not-a-member", exit::REFUSED));
    servers.silence("one", true);
    let failure = fails(&servers, &home, "remove one");
    assert_eq!((failure.code.as_str(), failure.exit), (crate::outcome::SSH_UNREACHABLE, exit::TRY_LATER), "{}", failure.message);
}

/// RED when nobody says that the server still answers with the sites of its old network, which get no new version there.
#[test]
fn a_move_names_the_sites_that_stay_behind_and_those_that_come() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    done(&servers, &home, "create blog");
    for (host, network) in [("new.example.org", "blog"), ("old.example.org", "main")] {
        folders::write(&home, &folders::Binding { host: host.to_string(), network: network.to_string(), folder: home.dir().join(host), staging: folders::Staging::New }).unwrap();
    }
    let _site = servers.store("two").ensure_site("old.example.org").unwrap();
    let (out, _) = done(&servers, &home, "move two blog");
    assert!(out.contains("two gets the sites of blog: new.example.org\n"), "{out}");
    let stays = "two still answers for these sites, and they get no new version there any more: old.example.org. To take one away:\n  azproxy site remove old.example.org --proxy two\n";
    assert!(out.contains(stays), "{out}");
    let (out, _) = done(&servers, &home, "remove two");
    assert!(out.contains(stays) && !out.contains("gets the sites"), "{out}");
}

/// The server that is out still has the key of the account at the certificate authority. RED when the removal waits for the authority, or when nobody learns that
/// the old key is good still.
#[test]
fn a_removal_holds_when_the_authority_is_away_and_the_old_account_is_named_until_it_is_ended() {
    use crate::{acme, acme_change};
    let (servers, home) = Servers::new(&["one", "three", "two"]);
    servers.found(&home, "main", &["one", "three", "two"]);
    let (out, err) = done(&servers, &home, "remove three");
    assert!(!out.contains("ACME") && !err.contains("another computer"), "no certificate was asked for yet: {out}{err}");
    let scope = azlin_sdt::text::hex(&serverlist::origin_of(&home, "main").unwrap());
    // Nobody listens there.
    let directory = "https://127.0.0.1:1/dir";
    let (old, _) = acme::account_key(&home, &scope, directory, &mut OsRng, false).unwrap();
    let account = acme::AccountName::of(&scope, directory).unwrap();
    crate::acme_site::keep_account(&servers.store("one"), &account, &acme::key_pem(&old), &acme::thumbprint(&old)).unwrap();
    let (status, out, err) = typed(&servers, &home, "remove two");
    assert_eq!((status.unwrap(), kept(&home).unwrap().1), (exit::TRY_LATER, names(&["one"])), "{out}{err}");
    assert!(err.contains("is not ended yet") && err.contains("azproxy acme go-on"), "{err}");
    assert!(out.contains("The ACME account of the network main is on one\n"), "{out}");
    let new = acme::read_key(&acme::account_file(&home, &scope, directory).unwrap(), "the new key").unwrap();
    assert_ne!(acme::thumbprint(&new), acme::thumbprint(&old));
    let there = std::fs::read_to_string(servers.store("one").acme_thumbprint_file(&account)).unwrap();
    assert_eq!(there.trim(), acme::thumbprint(&new));
    let rests = acme_change::open(&home).unwrap();
    assert!(matches!(rests.as_slice(), [rest] if rest.waits.is_empty() && rest.line("the network main").contains("the old account is not ended")));
}

/// The account of a network at an authority where nobody listens, so that an old account is never ended here.
struct Account {
    name: crate::acme::AccountName,
    scope: String,
    file: std::path::PathBuf,
}

impl Account {
    /// This computer made it for `network`, and the servers `there` have its key.
    fn of(servers: &Servers, home: &Home, network: &str, there: &[&str]) -> Account {
        use crate::acme;
        let (scope, directory) = (azlin_sdt::text::hex(&serverlist::origin_of(home, network).unwrap()), "https://127.0.0.1:1/dir");
        let (key, _) = acme::account_key(home, &scope, directory, &mut OsRng, false).unwrap();
        let name = acme::AccountName::of(&scope, directory).unwrap();
        for server in there {
            crate::acme_site::keep_account(&servers.store(server), &name, &acme::key_pem(&key), &acme::thumbprint(&key)).unwrap();
        }
        Account { file: acme::account_file(home, &scope, directory).unwrap(), name, scope }
    }

    /// The thumbprint of the key that this computer has.
    fn here(&self) -> Option<String> {
        self.file.exists().then(|| crate::acme::thumbprint(&crate::acme::read_key(&self.file, "the key").unwrap()))
    }

    /// The thumbprint of the key that a server has in the network of now.
    fn on(&self, servers: &Servers, server: &str) -> Option<String> {
        std::fs::read_to_string(servers.store(server).acme_thumbprint_file(&self.name)).ok().map(|text| text.trim().to_string())
    }

    /// The servers that wait for the new key. `None` when nothing is open: every old account is ended.
    fn open(&self, home: &Home) -> Option<Vec<String>> {
        crate::acme_change::open(home).unwrap().into_iter().find(|rest| rest.account == self.name).map(|rest| rest.waits)
    }
}

/// `two` goes from `main` to `shop`, back to `main`, and is taken out. RED when it knows a good key of a network that it is not in, at any of these moments.
#[test]
fn a_network_gets_a_new_account_each_time_a_server_leaves_it() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    let main = Account::of(&servers, &home, "main", &["one", "two"]);
    let first = main.here();
    done(&servers, &home, "create shop");
    let (status, out, err) = typed(&servers, &home, "move two shop");
    assert_eq!((status.unwrap(), servers.joined("two")), (exit::TRY_LATER, is_in("shop")), "the authority is away: {out}{err}");
    let second = main.here();
    assert!(second.is_some() && second != first && main.on(&servers, "one") == second, "{out}{err}");
    assert_eq!(main.on(&servers, "two"), first, "it stays with the old key, which is good for nothing when the account is ended");
    assert_eq!(main.open(&home), Some(Vec::new()), "the old account has to be ended");
    let shop = Account::of(&servers, &home, "shop", &["two"]);
    let _open = typed(&servers, &home, "move two main");
    assert_eq!((shop.here(), shop.open(&home), main.here()), (None, Some(Vec::new()), second.clone()), "nobody is in shop any more, and nobody left main");
    let (_, out, _) = typed(&servers, &home, "remove two");
    assert!(out.contains("What two still shows of the websites from before gets no new certificate there"), "{out}");
    assert!(main.here().is_some() && main.here() != second && main.on(&servers, "one") == main.here());
    assert!(crate::acme_change::leaving(&home).unwrap().is_empty());
}

/// The entry of a note about `name`, which a list names by the key that it has now.
fn gone(servers: &Servers, name: &str) -> crate::acme_change::Gone {
    crate::acme_change::Gone { name: name.to_string(), link: Some(servers.record(name).link) }
}

/// `three` was taken out while `two` was off. By its old list `two` still takes `three` for a member. RED when `two` has the new key before it has the list
/// without `three`: whatever a server gives to a member goes to `three` then.
#[test]
fn a_server_that_was_off_gets_the_list_before_the_new_key() {
    let (servers, home) = Servers::new(&["one", "three", "two"]);
    servers.found(&home, "main", &["one", "three", "two"]);
    let account = Account::of(&servers, &home, "main", &["one", "three", "two"]);
    let old = account.here();
    servers.silence("two", true);
    let _open = typed(&servers, &home, "remove three");
    let new = account.here();
    assert!(new != old && account.on(&servers, "one") == new && account.on(&servers, "two") == old);
    assert_eq!((account.open(&home), servers.held("two")), (Some(names(&["two"])), listed(1, &["one", "three", "two"])));
    servers.silence("two", false);
    servers.given();
    let _open = account::go_on(&env_of(&home), &servers, &home, &mut Vec::new(), &mut Vec::new());
    assert_eq!((servers.given(), servers.held("two")), (names(&["two"]), listed(2, &["one", "two"])));
    assert_eq!((account.on(&servers, "two"), account.open(&home)), (new, Some(Vec::new())));
}

/// The same, and `two` takes no list of this computer any more. RED when it gets the key all the same.
#[test]
fn a_server_that_does_not_take_the_list_gets_no_key() {
    let (servers, home) = Servers::new(&["one", "three", "two"]);
    servers.found(&home, "main", &["one", "three", "two"]);
    let account = Account::of(&servers, &home, "main", &["one", "three", "two"]);
    let old = account.here();
    servers.silence("two", true);
    let _open = typed(&servers, &home, "remove three");
    servers.silence("two", false);
    let stranger = Home::new(home.dir().with_file_name("stranger"));
    stranger.control_keys(true).unwrap();
    servers.trusts("two", &stranger);
    let mut err = Vec::new();
    let left = account::go_on(&env_of(&home), &servers, &home, &mut Vec::new(), &mut err);
    assert_eq!((left, account.on(&servers, "two"), account.open(&home)), (Left::Something, old, Some(names(&["two"]))), "{}", String::from_utf8_lossy(&err));
}

/// `name` still knows a key of the account of `main` that another computer made: what `azproxy status` says on `home`.
fn is_open_elsewhere(home: &Home, name: &str) -> bool {
    let next = format!("another computer of yours made, and {name} still knows its key. On that computer: azproxy acme new-account --network main");
    account::open_lines(home).iter().any(|line| line.contains(&next))
}

/// The servers `all` in `main`, the account of the first computer on the servers `there`, and the second computer.
fn two_computers(all: &[&str], there: &[&str]) -> (Servers, Home, Account, Home) {
    let mut every = vec!["four"];
    every.extend(all);
    let (servers, first) = Servers::new(&every);
    servers.found(&first, "main", all);
    let account = Account::of(&servers, &first, "main", there);
    let second = second(&servers, &first, &every, all[0]);
    (servers, first, account, second)
}

/// The first computer made the account, and the second one takes `three` out. RED when nobody ends the account that `three` knows, because the computer that
/// has the key never compares the lists, or when the second one says nothing of it. The removal itself is done.
#[test]
fn a_server_that_another_computer_took_out_ends_the_account_too() {
    let all = ["one", "three", "two"];
    let (servers, first, account, second) = two_computers(&all, &all);
    let old = account.here();
    let (_, err) = done(&servers, &second, "remove three");
    assert!(err.contains("three still knows its key") && is_open_elsewhere(&second, "three"), "{err}");
    // Another command before the first computer did its part.
    done(&servers, &second, "move one main");
    assert!(is_open_elsewhere(&second, "three") && account.here() == old);

    let (_, out, err) = typed(&servers, &first, "move one main");
    let new = account.here();
    assert!(new.is_some() && new != old, "{out}{err}");
    assert_eq!((account.on(&servers, "one"), account.on(&servers, "two"), account.open(&first)), (new.clone(), new, Some(Vec::new())), "{out}{err}");
    done(&servers, &second, "move one main");
    assert_eq!(account::open_lines(&second), Vec::<String>::new());
}

/// The first computer changed the account after `three` went, and then `two` goes. RED when the second computer compares with the key that `three` knew: the servers
/// show another one already, and nobody says that `two` knows it.
#[test]
fn each_leaving_is_compared_with_the_key_of_its_own_moment() {
    let all = ["one", "three", "two"];
    let (servers, first, account, second) = two_computers(&all, &all);
    done(&servers, &second, "remove three");
    let _open = typed(&servers, &first, "move one main");
    let next = account.here();
    done(&servers, &second, "remove two");
    done(&servers, &second, "move one main");
    assert!(is_open_elsewhere(&second, "two") && !is_open_elsewhere(&second, "three"), "{:?}", account::open_lines(&second));
    let _open = typed(&servers, &first, "move one main");
    assert!(account.here() != next);
    done(&servers, &second, "move one main");
    assert_eq!(account::open_lines(&second), Vec::<String>::new());
}

/// `four` came in by the second computer and has no key. RED when its word is enough while `one`, which has the old key, is off.
#[test]
fn a_server_that_is_silent_or_has_no_key_does_not_show_another_one() {
    let (servers, _first, _account, second) = two_computers(&["one", "three"], &["one", "three"]);
    done(&servers, &second, "remove three");
    done(&servers, &second, "move four main");
    assert!(is_open_elsewhere(&second, "three"));
    servers.silence("one", true);
    let _open = typed(&servers, &second, "move four main");
    assert!(is_open_elsewhere(&second, "three"), "{:?}", account::open_lines(&second));
}

/// `four` takes the place of `one`, and has no certificate yet. RED when only the servers that stay are asked: `one` alone can say the key that it knows.
#[test]
fn the_server_that_goes_is_asked_before_it_goes() {
    let (servers, _first, account, second) = two_computers(&["one"], &["one"]);
    done(&servers, &second, "move four main");
    done(&servers, &second, "remove one");
    assert!(is_open_elsewhere(&second, "one"), "{:?}", account::open_lines(&second));
    // A server that has the settings from another one has the thumbprint without the key.
    crate::acme_site::keep_thumbprint(servers.store("four"), &account.name, &account.here().unwrap()).unwrap();
    done(&servers, &second, "remove four");
    assert!(is_open_elsewhere(&second, "one") && is_open_elsewhere(&second, "four"));
}

/// RED when nobody says that the last server knows the key, or when a network that never had an account gets a note.
#[test]
fn with_no_server_left_the_note_stays_until_the_network_is_deleted() {
    let (servers, _first, _account, second) = two_computers(&["one"], &["one"]);
    done(&servers, &second, "remove one");
    let _open = account::go_on(&env_of(&second), &servers, &second, &mut Vec::new(), &mut Vec::new());
    assert!(is_open_elsewhere(&second, "one"));
    let (out, _) = done(&servers, &second, "delete main");
    assert!(out.contains("these still know its key: one. On that computer: azproxy acme new-account --network main"), "{out}");
    assert_eq!(account::open_lines(&second), Vec::<String>::new());

    let (servers, home) = Servers::new(&["one"]);
    servers.found(&home, "main", &["one"]);
    done(&servers, &home, "remove one");
    assert_eq!(account::open_lines(&home), Vec::<String>::new());
}

/// `two` was off when `three` went, and nobody else had a key. RED when that counts as no account, or when the word of the owner does not end it.
#[test]
fn what_nobody_could_say_is_open_until_the_owner_says_that_it_is_done() {
    let (servers, _first, _account, second) = two_computers(&["one", "three", "two"], &["two"]);
    servers.silence("two", true);
    let _late = typed(&servers, &second, "remove three");
    servers.silence("two", false);
    done(&servers, &second, "move one main");
    let lines = account::open_lines(&second);
    assert!(matches!(lines.as_slice(), [line] if line.contains("not every server answered when three went out") && line.ends_with("azproxy acme done --network main")), "{lines:?}");
    let words: Vec<String> = ["done", "--network", "main"].iter().map(ToString::to_string).collect();
    let parsed = args::parse(help::find("acme").unwrap(), &words).unwrap();
    let mut out = Vec::new();
    assert_eq!(account::command(&parsed, &env_of(&second), "done", &mut out, &mut Vec::new()).unwrap(), exit::OK);
    assert!(String::from_utf8(out).unwrap().contains("three"));
    assert_eq!(account::open_lines(&second), Vec::<String>::new());
}

/// The first computer changed the account while `two` was off, so `two` alone has the old key. Then the second computer takes `three` out and hears nobody but
/// `two`. RED when the note goes as soon as `one` and `two` show the key that `three` knows.
#[test]
fn a_leaving_is_not_over_when_the_servers_that_were_silent_show_the_key_that_went_with_it() {
    let all = ["one", "three", "two"];
    let (servers, first, account, second) = two_computers(&all, &all);
    let old = account.here().unwrap();
    let (key, _) = crate::acme::account_key(&first, &account.scope, "https://127.0.0.1:1/dir", &mut OsRng, true).unwrap();
    let new = crate::acme::thumbprint(&key);
    let give = |server: &str| crate::acme_site::keep_account(&servers.store(server), &account.name, &crate::acme::key_pem(&key), &new).unwrap();
    give("one");
    give("three");
    servers.silence("one", true);
    servers.silence("three", true);
    let _late = typed(&servers, &second, "remove three");
    servers.silence("one", false);
    servers.silence("three", false);
    give("two");
    assert!(old != new && account.on(&servers, "one") == account.on(&servers, "two"));
    let _late = typed(&servers, &second, "move one main");
    let _late = typed(&servers, &second, "move one main");
    let lines = account::open_lines(&second);
    assert!(lines.iter().any(|line| line.contains("three may still know its key: not every server answered") && line.ends_with("azproxy acme done --network main")), "{lines:?}");

    // The first computer hears that three is out and changes the account again.
    let _open = typed(&servers, &first, "move one main");
    assert!(account.here().is_some_and(|key| key != new && key != old));
    let _late = typed(&servers, &second, "move one main");
    assert_eq!(account::open_lines(&second), Vec::<String>::new());
}

/// The list of the second computer is damaged and nobody answers when it takes `three` out. RED when no note is left, so that nobody ever says that `three` may
/// know a key.
#[test]
fn a_leaving_without_a_list_and_without_answers_is_noted_when_a_list_comes() {
    let all = ["one", "three", "two"];
    let (servers, _first, _account, second) = two_computers(&all, &all);
    std::fs::write(second.dir().join("lists/main.txt"), "torn").unwrap();
    all.iter().for_each(|server| servers.silence(server, true));
    let _late = typed(&servers, &second, "remove three");
    all.iter().for_each(|server| servers.silence(server, false));
    let _late = typed(&servers, &second, "move one main");
    let lines = account::open_lines(&second);
    assert!(lines.iter().any(|line| line.contains("three") && line.contains("azproxy acme new-account --network main")), "{lines:?}");
}

/// The first computer let go of `main` and has the key still. Then the second one took `three` out. RED when the first one takes the network back and gives the old key
/// to everybody again.
#[test]
fn a_network_that_was_forgotten_and_comes_back_gets_a_new_account() {
    let all = ["one", "three", "two"];
    let (servers, first, account, second) = two_computers(&all, &all);
    let old = account.here();
    let ((status, out, err), _) = typed_by(&servers, &first, &["delete", "main", "--forget", "--yes"], false);
    assert_eq!((status.unwrap(), account.here()), (exit::OK, old.clone()), "{out}{err}");
    done(&servers, &second, "remove three");
    done(&servers, &first, "create main");
    let (_, out, err) = typed(&servers, &first, "move one main");
    let new = account.here();
    assert!(new.is_some() && new != old, "{out}{err}");
    assert_eq!((account.on(&servers, "one"), account.on(&servers, "two")), (new.clone(), new), "{out}{err}");
}

/// RED when the sentence about a server that only the second computer reaches names a command that does nothing there.
#[test]
fn a_server_without_a_login_here_gets_its_key_by_the_command_on_the_other_computer() {
    let (servers, first, account, second) = two_computers(&["one"], &["one"]);
    done(&servers, &second, "move four main");
    forgets(&first, "four");
    let (_, _, err) = typed(&servers, &first, "move one main");
    assert!(err.contains("On that one: azproxy cert HOST --acme --new-account"), "{err}");
    assert_eq!(account.open(&first), Some(names(&["four"])));
}

/// The list of the first computer is damaged, so it cannot compare. RED when the account goes on that `three` knows.
#[test]
fn with_a_damaged_list_every_server_that_was_ever_taken_out_counts() {
    let (servers, first) = Servers::new(&["one", "three", "two"]);
    servers.found(&first, "main", &["one", "three", "two"]);
    let account = Account::of(&servers, &first, "main", &["one", "three", "two"]);
    let old = account.here();
    let second = second(&servers, &first, &["one", "three", "two"], "one");
    let _open = typed(&servers, &second, "remove three");
    std::fs::write(first.dir().join("lists/main.txt"), "torn").unwrap();
    let (_, out, err) = typed(&servers, &first, "move one main");
    let new = account.here();
    assert!(new.is_some() && new != old && account.on(&servers, "two") == new, "{out}{err}");
}

/// A move of `two` out of `main` stopped after it was noted, so the list still names `two`. Then `three` is taken out. RED when the account waits for the end of the
/// move although `three` is out, or when nothing is known of `two` any more.
#[test]
fn a_removal_changes_the_account_although_an_earlier_move_stopped() {
    let (servers, home) = Servers::new(&["one", "three", "two"]);
    servers.found(&home, "main", &["one", "three", "two"]);
    let account = Account::of(&servers, &home, "main", &["one", "three", "two"]);
    let first = account.here();
    crate::acme_change::went_out(&home, &account.scope, Some("main"), &[gone(&servers, "two")]).unwrap();
    let _open = typed(&servers, &home, "remove three");
    let second = account.here();
    assert!(second != first && account.on(&servers, "two") == second);
    assert_eq!(crate::acme_change::leaving_of(&home, &account.scope).unwrap().unwrap().servers, [gone(&servers, "two")]);
    let _open = typed(&servers, &home, "remove two");
    assert!(account.here() != second && account.on(&servers, "one") == account.here());
    assert_eq!(crate::acme_change::leaving_of(&home, &account.scope).unwrap(), None);
}

/// The note about `blog` was cut off. RED when `two` stays in `main` because of it, or `main` keeps its account.
#[test]
fn a_torn_note_of_one_network_keeps_no_server_in_another_one() {
    let (servers, home) = Servers::new(&["far", "one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    done(&servers, &home, "create blog");
    done(&servers, &home, "move far blog");
    let (main, blog) = (Account::of(&servers, &home, "main", &["one", "two"]), Account::of(&servers, &home, "blog", &["far"]));
    let (old, other) = (main.here(), blog.here());
    crate::acme_change::went_out(&home, &blog.scope, Some("blog"), &[gone(&servers, "one")]).unwrap();
    std::fs::write(home.dir().join("acme/leaves").join(&blog.scope), "network bl").unwrap();
    let (status, out, err) = typed(&servers, &home, "remove two");
    assert_eq!((status.unwrap(), kept(&home).unwrap().1), (exit::TRY_LATER, names(&["one"])), "{out}{err}");
    assert!(main.here() != old && main.on(&servers, "one") == main.here(), "{out}{err}");
    assert_eq!((blog.here(), blog.open(&home)), (other, None), "its own change does not go on");
    assert!(err.contains("Next: azproxy acme new-account --network blog"), "{err}");
    assert!(account::open_lines(&home).iter().any(|line| line.contains("the network blog") && line.contains("which one is not known")));
}

/// `three` was taken out while the authority was away. RED when this computer lets go of the network without a word that nobody ends the account that `three` knows,
/// when `--yes` alone answers that, or when a later command ends the account that `one` and `two` go on with.
#[test]
fn a_network_is_forgotten_with_an_open_leaving_only_after_the_person_heard_of_it() {
    let (servers, home) = Servers::new(&["one", "three", "two"]);
    servers.found(&home, "main", &["one", "three", "two"]);
    let account = Account::of(&servers, &home, "main", &["one", "three", "two"]);
    servers.silence("two", true);
    let _open = typed(&servers, &home, "remove three");
    let now = account.here();
    assert_eq!(account.open(&home), Some(names(&["two"])));
    servers.silence("two", false);
    let ((status, out, _), _) = typed_by(&servers, &home, &["delete", "main", "--forget", "--yes"], false);
    let failure = status.unwrap_err();
    assert!(failure.code == "not-agreed" && failure.message.ends_with("azproxy network delete main --forget --yes --leave-open"), "{}", failure.message);
    assert_eq!((account.on(&servers, "two"), account.open(&home)), (now.clone(), Some(Vec::new())), "what was open was tried before the question");
    assert!(out.contains("so three can still use its key") && out.contains("nobody does the rest"), "{out}");
    assert_eq!(home.network_names(), ["main"]);
    let ((status, ..), _) = typed_by(&servers, &home, &["delete", "main", "--forget", "--yes", "--leave-open"], false);
    assert_eq!((status.unwrap(), home.network_names()), (exit::OK, Vec::new()));
    assert_eq!((account.here(), account.open(&home)), (now, None));
    assert_eq!(fails(&servers, &home, "delete main --leave-open").exit, exit::USAGE);
}

/// RED when the account of a network goes on although no server is in it and nobody has the network any more.
#[test]
fn a_network_that_is_deleted_ends_its_account() {
    let (servers, home) = Servers::new(&["one"]);
    servers.found(&home, "main", &["one"]);
    done(&servers, &home, "remove one");
    let account = Account::of(&servers, &home, "main", &[]);
    let (status, out, err) = typed(&servers, &home, "delete main");
    assert_eq!((status.unwrap(), home.network_names()), (exit::TRY_LATER, Vec::new()), "the authority is away: {out}{err}");
    assert_eq!((account.here(), account.open(&home)), (None, Some(Vec::new())));
}

/// RED when a network goes while a server of it, or one that was taken out and has not heard of it, still goes by its list.
#[test]
fn a_network_is_deleted_only_when_nobody_goes_by_its_list_any_more() {
    let (servers, home) = Servers::new(&["one"]);
    servers.found(&home, "main", &["one"]);
    let is_refused = |why: &str| {
        let failure = fails(&servers, &home, "delete main");
        assert_eq!((failure.code.as_str(), failure.exit), ("network-not-empty", exit::REFUSED), "{why}");
        assert!(failure.message.ends_with("azproxy network remove one"), "{why}: {}", failure.message);
        assert_eq!((home.network_names(), kept(&home)), (names(&["main"]), listed(1, &["one"])), "{why}");
    };
    is_refused("it has a server");
    servers.silence("one", true);
    assert_eq!(fails(&servers, &home, "remove one").code, "nobody-says");
    assert!(home.network("main").unwrap().members.is_empty());
    is_refused("one does not know that it is out");
    servers.silence("one", false);
    done(&servers, &home, "remove one");
    folders::write(&home, &folders::Binding { host: "www.example.org".to_string(), network: "main".to_string(), folder: home.dir().join("www"), staging: folders::Staging::New }).unwrap();
    let list = home.dir().join("lists/main.txt");
    let text = std::fs::read(&list).unwrap();
    std::fs::write(&list, "torn").unwrap();
    let failure = fails(&servers, &home, "delete main");
    assert_eq!((failure.code.as_str(), failure.exit), ("list-damaged", exit::CONFIG), "it may name somebody");
    std::fs::write(&list, text).unwrap();
    let (out, _) = done(&servers, &home, "delete main");
    assert!(out.contains("network main: deleted\n") && out.contains("--network NAME: www.example.org\n"), "{out}");
    // `one` was away when it was taken out, so nobody knows whether it has the key of an account that another computer made. The last word about it is here.
    assert!(out.starts_with("When another computer of yours made an ACME account of main, these still know its key: one."), "{out}");
    assert!(home.network_names().is_empty() && !list.exists());
    assert_eq!(fails(&servers, &home, "delete main").code, "unknown-network");
    // One of the same name is another network, and begins anew.
    done(&servers, &home, "create main");
    done(&servers, &home, "move one main");
    assert_eq!((kept(&home), servers.joined("one")), (listed(1, &["one"]), is_in("main")));
}

/// The first computer founded `main` with `one` and `thief`. The person hears that somebody took over `thief`, sits at the second computer, takes both out, deletes
/// `main` and founds it again with `one`. RED when a command on the first computer signs its old list on, which names `thief`, or gives anybody a list.
#[test]
fn a_computer_that_has_the_network_from_before_signs_nothing_and_the_servers_that_were_thrown_out_stay_out() {
    let (servers, first) = Servers::new(&["one", "thief", "two"]);
    servers.found(&first, "main", &["one", "thief"]);
    let text = |home: &Home| std::fs::read_to_string(home.dir().join("lists/main.txt")).unwrap();
    let old = text(&first);
    let second = second(&servers, &first, &["one", "thief"], "one");
    // The thief shows the old list again, whatever it is told.
    let theirs = serverlist::file(&servers.store("thief"), "main");
    let shown = std::fs::read(&theirs).unwrap();
    for line in ["remove thief", "remove one", "delete main", "create main", "move one main"] {
        std::fs::write(&theirs, &shown).unwrap();
        // It stands among the logins of the second computer until the network is empty, and says that there is another `main`.
        if line == "create main" {
            forgets(&second, "thief");
        }
        done(&servers, &second, line);
    }
    std::fs::write(&theirs, &shown).unwrap();
    let new = text(&second);
    assert_eq!((servers.held("one"), servers.held("thief")), (listed(1, &["one"]), listed(1, &["one", "thief"])));
    servers.given();
    for line in ["move two main", "move one main"] {
        let failure = fails(&servers, &first, line);
        assert_eq!((failure.code.as_str(), failure.exit), ("list-founded-again", exit::REFUSED), "{line}: {}", failure.message);
        assert!(failure.message.contains("main was founded again on another computer, and one is in the new one") && failure.message.contains("azproxy network delete main --forget"), "{line}: {}", failure.message);
        assert_eq!((text(&first), first.network("main").unwrap().members, servers.given()), (old.clone(), names(&["one", "thief"]), Vec::new()), "{line}");
    }
    assert_eq!(std::fs::read_to_string(serverlist::file(&servers.store("one"), "main")).unwrap(), new);
    // The way out that the refusal names. The thief shows the other network, and nobody guesses which one is meant.
    let (out, _) = done(&servers, &first, "delete main --forget");
    assert!(out.contains("this computer does not know it any more") && out.contains("one, thief"), "{out}");
    assert!(first.network_names().is_empty() && kept(&first).is_none() && servers.given().is_empty());
    done(&servers, &first, "create main");
    let failure = fails(&servers, &first, "move one main");
    assert_eq!(failure.code, "list-founded-again");
    assert!(failure.message.contains("one / thief") && failure.message.contains("azproxy remove NAME --forget"), "{}", failure.message);
    forgets(&first, "thief");
    done(&servers, &first, "move one main");
    done(&servers, &first, "move two main");
    assert_eq!((servers.held("one"), servers.held("two"), servers.held("thief")), (listed(2, &["one", "two"]), listed(2, &["one", "two"]), listed(1, &["one", "thief"])));
}

/// `one` shows a site. RED when it goes into the other network before the person heard that the site gets nothing new there until it is published again.
#[test]
fn a_server_with_sites_is_moved_after_the_person_agreed() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one"]);
    servers.found(&home, "blog", &["two"]);
    crate::peers::takes::tests::deploy(&azul_storage::testing::TempDir::new("azproxy-moved"), servers.store("one"), &crate::fixtures::keyset(), 1, b"<h1>one</h1>");
    let ((status, out, _), _) = typed_by(&servers, &home, &["move", "one", "blog"], false);
    let failure = status.unwrap_err();
    assert!(failure.code == "not-agreed" && failure.message.contains("azproxy network move one blog --yes"), "{}", failure.message);
    assert!(out.contains(&format!("one shows these sites: {}\n", crate::fixtures::HOST)) && out.contains("until it is published there"), "{out}");
    assert_eq!((servers.joined("one"), home.network("blog").unwrap().members, servers.given()), (is_in("main"), names(&["two"]), Vec::new()));
    let ((status, ..), _) = typed_by(&servers, &home, &["move", "one", "blog", "--yes"], false);
    assert_eq!((status.unwrap(), servers.joined("one")), (exit::OK, is_in("blog")));
}

/// `three` was taken out while `two` was off, so `two` still lets it in. RED when the only computer that knows this forgets it without a word.
#[test]
fn a_network_with_servers_is_forgotten_after_the_person_heard_what_goes_on() {
    let (servers, home) = Servers::new(&["one", "three", "two"]);
    servers.found(&home, "main", &["one", "three", "two"]);
    servers.silence("two", true);
    let _open = typed(&servers, &home, "remove three");
    let words = ["delete", "main", "--forget"];
    let ((status, out, _), _) = typed_by(&servers, &home, &words, false);
    let failure = status.unwrap_err();
    assert!(failure.code == "not-agreed" && failure.message.contains("azproxy network delete main --forget --yes"), "{}", failure.message);
    assert!(out.contains("three was taken out, and two did not hear of it") && out.contains("azproxy network remove three") && out.contains("let each other in: one, two\n"), "{out}");
    assert_eq!(home.network_names(), ["main"]);
    // Nor did `two` say whose account it has when `three` went, so the person says that this may stay open too.
    let ((status, ..), _) = typed_by(&servers, &home, &["delete", "main", "--forget", "--yes", "--leave-open"], false);
    assert_eq!((status.unwrap(), home.network_names()), (exit::OK, Vec::new()));
}

/// A stranger took over `two`, which still has the list of a `main` from before. RED when that list keeps it in the network of today.
#[test]
fn a_server_that_shows_the_network_from_before_does_not_hold_up_its_own_removal() {
    let (servers, home) = Servers::new(&["one", "two"]);
    servers.found(&home, "main", &["one", "two"]);
    let theirs = serverlist::file(&servers.store("two"), "main");
    let shown = std::fs::read(&theirs).unwrap();
    for line in ["remove two", "remove one", "delete main", "create main", "move one main", "move two main"] {
        done(&servers, &home, line);
    }
    std::fs::write(&theirs, &shown).unwrap();
    assert_eq!(fails(&servers, &home, "move one main").code, "list-founded-again");
    let (_, err) = done(&servers, &home, "remove two");
    assert!(err.contains("two is in another network with the name main"), "{err}");
    assert_eq!((servers.held("one"), kept(&home)), (listed(3, &["one"]), listed(3, &["one"])));
    done(&servers, &home, "move one main");
}

/// `azproxy install` without `--network`. RED when a server that another computer put into `main` is taken for one in no network and goes into `default`.
#[test]
fn an_install_without_a_network_asks_the_server_where_it_is() {
    let (servers, first) = Servers::new(&["one", "two"]);
    servers.found(&first, "main", &["one"]);
    let second = servers.computer("second", &first, &["one", "two"]);
    let asked = |network: Option<&str>| Request { network: network.map(str::to_string), ..Request::default() };
    let goes = |home: &Home, server: &str, network: Option<&str>| of_install(&servers, home, server, asked(network)).map(|request| request.network);
    assert_eq!(goes(&second, "one", None).unwrap().as_deref(), Some("main"));
    assert_eq!(goes(&second, "one", Some("main")).unwrap().as_deref(), Some("main"));
    assert_eq!(goes(&second, "two", None).unwrap().as_deref(), Some(networks::DEFAULT));
    assert_eq!(goes(&second, "two", Some("shop")).unwrap().as_deref(), Some("shop"));
    let failure = goes(&second, "one", Some("shop")).unwrap_err();
    assert_eq!((failure.code.as_str(), failure.exit), ("in-network", exit::REFUSED));
    assert!(failure.message.ends_with("azproxy network move one shop"), "{}", failure.message);
    // The server cannot say it: nobody guesses, and a person can.
    servers.loses_its_list("one");
    let failure = goes(&second, "one", None).unwrap_err();
    assert_eq!((failure.code.as_str(), failure.exit), ("list-damaged", exit::CONFIG));
    assert!(failure.message.contains("--network NAME"), "{}", failure.message);
    assert_eq!(goes(&second, "one", Some("main")).unwrap().as_deref(), Some("main"));
    servers.silence("one", true);
    assert_eq!(goes(&second, "one", None).unwrap_err().exit, exit::TRY_LATER);
    // A computer that has it in a network needs no answer.
    assert_eq!(goes(&first, "one", None).unwrap(), None);
    assert_eq!(goes(&first, "one", Some("shop")).unwrap_err().code, "in-network");
}
