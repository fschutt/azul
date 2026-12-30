use azul_storage::testing::TempDir;

use super::*;
use crate::{args, help, home::ProxyRecord, outcome};

fn home_with(names: &[&str]) -> (TempDir, Home) {
    let dir = TempDir::new("azproxy-networks");
    let home = Home::new(dir.path().join("home"));
    for name in names {
        home.save_record(&ProxyRecord { name: (*name).to_string(), login: format!("deploy@{name}.example.org"), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![name.len() as u8; 32], link: crate::fixtures::link(name.len() as u8), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
    }
    (dir, home)
}

fn parsed(words: &[&str]) -> Parsed {
    let words: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
    args::parse(help::find("network").unwrap(), &words).unwrap()
}

fn go(home: &Home, words: &[&str]) -> (Result<i32, Failure>, String) {
    let mut out = Vec::new();
    let result = run(&parsed(words), home, &mut out);
    (result, String::from_utf8(out).unwrap())
}

#[test]
fn a_network_is_made_with_its_proxies_and_listed_and_shown() {
    let (_dir, home) = home_with(&["two", "one"]);
    let (result, out) = go(&home, &["create", "main", "two", "one"]);
    assert_eq!(result.unwrap(), 0);
    assert!(out.starts_with("network main: made, epoch 0, 2 proxies: one, two\n"), "{out}");
    assert!(out.contains("Next: azproxy deploy FOLDER --site HOST --network main"), "{out}");
    assert_eq!(std::fs::read_to_string(home.networks_dir().join("main")).unwrap(), "azproxy-network 1\nepoch 0\nmember one\nmember two\n");
    let (_, listed) = go(&home, &["list"]);
    assert_eq!(listed, "main             epoch 0  2 proxies: one, two\n");
    let (_, shown) = go(&home, &["show", "main"]);
    assert!(shown.starts_with("network main\nepoch 0\nproxies 2 of at most 15\n"), "{shown}");
    assert!(shown.contains("  one              deploy@one.example.org:22  http://one.example.org:8080/  not connected\n"), "{shown}");
}

#[test]
fn a_network_may_start_empty_and_says_what_comes_next() {
    let (_dir, home) = home_with(&[]);
    let (result, out) = go(&home, &["create", "later"]);
    assert_eq!(result.unwrap(), 0);
    assert!(out.starts_with("network later: made, epoch 0, 0 proxies\n") && out.contains("Next: azproxy network add later PROXY..."), "{out}");
    assert_eq!(go(&home, &["list"]).1, "later            epoch 0  0 proxies\n");
    assert_eq!(go(&home, &["create", "later"]).0.unwrap_err().code, "network-exists");
}

#[test]
fn no_network_yet_says_how_to_make_one() {
    let (_dir, home) = home_with(&[]);
    assert_eq!(go(&home, &["list"]).1, "no networks yet. Make one: azproxy network create NAME PROXY...\n");
    let error = go(&home, &["show", "main"]).0.unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (2, "unknown-network"));
    assert!(error.message.contains("azproxy network create main"), "{}", error.message);
}

#[test]
fn a_proxy_without_a_record_makes_no_network_and_changes_none() {
    let (_dir, home) = home_with(&["one"]);
    let error = go(&home, &["create", "main", "one", "ghost"]).0.unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (2, "unknown-proxy"));
    assert!(!home.networks_dir().join("main").exists(), "nothing is made for a name that means nothing");
    go(&home, &["create", "main", "one"]).0.unwrap();
    let before = std::fs::read_to_string(home.networks_dir().join("main")).unwrap();
    assert_eq!(go(&home, &["add", "main", "ghost"]).0.unwrap_err().code, "unknown-proxy");
    assert_eq!(std::fs::read_to_string(home.networks_dir().join("main")).unwrap(), before);
}

#[test]
fn a_name_that_cannot_name_a_network_is_a_usage_failure() {
    let (_dir, home) = home_with(&["one"]);
    for bad in ["", ".x", "x*", "a b", "a/b", "../x", "a@b", "a:b"] {
        let error = go(&home, &["create", bad, "one"]).0.unwrap_err();
        assert_eq!(error.exit, 64, "{bad:?}");
    }
    assert!(!home.networks_dir().exists() || std::fs::read_dir(home.networks_dir()).unwrap().next().is_none());
}

#[test]
fn proxies_are_added_once_and_the_epoch_stays() {
    let (_dir, home) = home_with(&["one", "two", "three"]);
    go(&home, &["create", "main", "one"]).0.unwrap();
    let (result, out) = go(&home, &["add", "main", "three", "one", "two"]);
    assert_eq!(result.unwrap(), 0);
    assert!(out.starts_with("network main: added three, two. Members already: one. 3 proxies now, epoch 0.\n"), "{out}");
    assert!(out.contains("The next deploy to the network puts the file on the proxies that were added too"), "{out}");
    assert_eq!(home.network("main").unwrap().members, ["one", "three", "two"]);
    let (_, again) = go(&home, &["add", "main", "two"]);
    assert!(again.starts_with("network main: Members already: two. 3 proxies now, epoch 0.\n") && !again.contains("The next deploy to the network"), "{again}");
}

#[test]
fn a_network_has_at_most_fifteen_proxies_and_says_why() {
    let names: Vec<String> = (1..=16).map(|n| format!("p{n:02}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let (_dir, home) = home_with(&refs);
    let mut create = vec!["create", "big"];
    create.extend(&refs[..15]);
    go(&home, &create).0.unwrap();
    assert_eq!(home.network("big").unwrap().members.len(), 15);
    let before = std::fs::read_to_string(home.networks_dir().join("big")).unwrap();
    let error = go(&home, &["add", "big", "p16"]).0.unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (2, "sdt-network-full"));
    assert!(error.message.contains("15") && error.message.contains("16 key slots"), "{}", error.message);
    assert_eq!(std::fs::read_to_string(home.networks_dir().join("big")).unwrap(), before, "a network that is full is not changed");
    let mut sixteen = vec!["create", "bigger"];
    sixteen.extend(&refs[..16]);
    let error = go(&home, &sixteen).0.unwrap_err();
    assert_eq!(error.code, "sdt-network-full");
    assert!(!home.networks_dir().join("bigger").exists());
}

#[test]
fn taking_a_proxy_out_raises_the_epoch_and_says_what_the_proxy_keeps() {
    let (_dir, home) = home_with(&["one", "two", "three"]);
    go(&home, &["create", "main", "one", "two", "three"]).0.unwrap();
    let (result, out) = go(&home, &["remove", "main", "two"]);
    assert_eq!(result.unwrap(), 0);
    assert!(out.starts_with("network main: took out two. 2 proxies now, epoch 1.\n"), "{out}");
    assert!(out.contains("It keeps the files it has and still answers with them") && out.contains("azproxy site remove HOST --proxy NAME"), "{out}");
    assert!(!out.contains("--new-account"), "a computer that has asked no authority for anything has no account key to give up: {out}");
    let network = home.network("main").unwrap();
    assert_eq!((network.epoch, network.members), (1, vec!["one".to_string(), "three".to_string()]));
    let error = go(&home, &["remove", "main", "two"]).0.unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (2, "not-a-member"));
    assert!(error.message.contains("its members: one, three"), "{}", error.message);
    let error = go(&home, &["remove", "main", "one", "ghost"]).0.unwrap_err();
    assert_eq!(error.code, "not-a-member");
    assert_eq!(home.network("main").unwrap().members, ["one", "three"], "a name that is no member changes nothing, not even for the one before it");
    go(&home, &["remove", "main", "one", "three"]).0.unwrap();
    let network = home.network("main").unwrap();
    assert_eq!((network.epoch, network.members.len()), (3, 0));
}

#[test]
fn a_proxy_that_is_taken_out_still_holds_the_account_key_and_the_next_line_says_how_to_make_it_good_for_nothing() {
    let (_dir, home) = home_with(&["one", "two", "three"]);
    go(&home, &["create", "main", "one", "two", "three"]).0.unwrap();
    std::fs::create_dir_all(crate::acme::acme_dir(&home)).unwrap();
    let (result, out) = go(&home, &["remove", "main", "two", "three"]);
    assert_eq!(result.unwrap(), 0);
    let last = out.lines().last().unwrap();
    assert!(last.starts_with("Next: azproxy cert HOST --acme --network main --new-account"), "{out}");
    assert!(last.contains("the account key of the certificate authority is still on two, three"), "{out}");
}

#[test]
fn what_is_missing_or_not_a_verb_is_a_usage_failure() {
    let (_dir, home) = home_with(&["one"]);
    for words in [&[][..], &["make"][..], &["create"][..], &["add", "main"][..], &["remove", "main"][..], &["show"][..], &["list", "main"][..], &["show", "a", "b"][..]] {
        let error = go(&home, words).0.unwrap_err();
        assert_eq!(error.exit, 64, "{words:?}: {}", error.message);
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

fn silent() -> Failure {
    Failure::new(exit::TRY_LATER, outcome::SSH_LOST, "nothing answers")
}

#[test]
fn the_loop_goes_on_after_a_proxy_that_fails_and_has_a_row_for_each() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut seen = Vec::new();
    let answers = for_each(&names(&["a", "b", "c", "d"]), &mut out, &mut err, &mut |name, out, _err| {
        seen.push(name.to_string());
        let _ = writeln!(out, "{name}: asked");
        match name {
            "b" => outcome::failed(&silent()),
            "c" => outcome::failed(&Failure::new(exit::REFUSED, "pin-budget-exceeded", "no room")),
            _ => Answer::Done(()),
        }
    });
    assert_eq!(seen, ["a", "b", "c", "d"], "the proxy after a failure is tried");
    assert_eq!(answers.end().code(), 75, "what is not known wins over what was refused");
    assert_eq!(answers.split().others, ["b", "c"]);
    outcome::say_troubles(&answers, &mut err);
    assert_eq!(String::from_utf8(err).unwrap(), "azproxy: b: no answer, it may be done: nothing answers\nazproxy: c: refused: no room\n");
}

#[test]
fn a_network_with_no_proxy_is_refused_where_a_proxy_is_needed() {
    let (_dir, home) = home_with(&["one"]);
    go(&home, &["create", "later"]).0.unwrap();
    assert_eq!(members_of(&home, "later").unwrap_err().code, "network-empty");
    assert_eq!(members_of(&home, "none").unwrap_err().code, "unknown-network");
    go(&home, &["add", "later", "one"]).0.unwrap();
    assert_eq!(members_of(&home, "later").unwrap().members, ["one"]);
}

#[test]
fn at_once_the_servers_run_together_and_their_lines_come_in_the_order_of_the_network() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (ended, others) = std::sync::mpsc::channel();
    let others = std::sync::Mutex::new(others);
    let answers = for_each_at_once(&names(&["a", "b", "c"]), &mut out, &mut err, &|name, out, _err| {
        // a is the first one, and it ends after the two others: one after the other they would never get there
        if name == "a" {
            let others = others.lock().unwrap();
            for _ in 0..2 {
                others.recv_timeout(std::time::Duration::from_secs(60)).expect("the other two run meanwhile");
            }
        } else {
            ended.send(()).unwrap();
        }
        let _ = writeln!(out, "{name}: done");
        if name == "b" { outcome::failed(&silent()) } else { Answer::Done(()) }
    });
    assert_eq!(answers.split().others, ["b"]);
    assert_eq!(String::from_utf8(out).unwrap(), "a: done\nb: done\nc: done\n");
}

/// Another computer may have made websites on them, with a key that is not here.
#[cfg(feature = "install")]
#[test]
fn a_server_that_only_the_list_of_a_network_names_cannot_be_asked() {
    use crate::proxylist::{sign, Member, ProxyList};
    let (_dir, home) = home_with(&["one", "three"]);
    go(&home, &["create", "main", "one"]).0.unwrap();
    go(&home, &["create", "blog", "three"]).0.unwrap();
    assert!(cannot_be_asked(&home).unwrap().is_empty());
    let member = |name: &str, byte: u8| Member { name: name.to_string(), id: azlin_sdt::text::hex(&[byte; 16]), link: crate::fixtures::link(byte), addresses: vec![format!("203.0.113.{byte}").parse().unwrap()], place: None, port: None };
    let list = ProxyList { network: "blog".to_string(), serial: 2, issued: 1_800_000_000, members: vec![member("three", 5), member("two", 7)] };
    let mut rng = azul_crypto::rng::OsRng;
    let signed = sign(&list, &crate::records::generate_control_key(&mut rng).unwrap().1, 1_800_000_000, &mut rng).unwrap();
    std::fs::create_dir_all(home.dir().join("lists")).unwrap();
    let path = home.dir().join("lists/blog.txt");
    std::fs::write(&path, signed).unwrap();
    assert_eq!(cannot_be_asked(&home).unwrap(), ["two"]);
    std::fs::write(&path, "no list").unwrap();
    assert_eq!(cannot_be_asked(&home).unwrap_err().code, "list-damaged");
}
