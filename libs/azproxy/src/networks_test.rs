use azul_storage::testing::TempDir;

use super::*;
use crate::{args, help, home::ProxyRecord};

fn home_with(names: &[&str]) -> (TempDir, Home) {
    let dir = TempDir::new("azproxy-networks");
    let home = Home::new(dir.path().join("home"));
    for name in names {
        home.save_record(&ProxyRecord { name: (*name).to_string(), login: format!("deploy@{name}.example.org"), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![name.len() as u8; 32], version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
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

#[test]
fn the_loop_goes_on_after_a_proxy_that_fails_and_answers_with_the_first_failure() {
    let network = Network { name: "main".to_string(), epoch: 0, members: vec!["a".to_string(), "b".to_string(), "c".to_string(), "d".to_string()] };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut seen = Vec::new();
    let status = for_each(&network, "proxies took the file", &mut out, &mut err, &mut |name, out, _err| {
        seen.push(name.to_string());
        let _ = writeln!(out, "{name}: done");
        match name {
            "b" => Err(Failure::new(exit::TRY_LATER, "no-answer", "nothing answers")),
            "c" => Ok(exit::REFUSED),
            _ => Ok(exit::OK),
        }
    });
    assert_eq!(status, exit::TRY_LATER, "the status of the first failure");
    assert_eq!(seen, ["a", "b", "c", "d"], "the proxy after a failure is tried");
    let (out, err) = (String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap());
    assert!(out.ends_with("network main: 2 of 4 proxies took the file; it did not work for b, c\n"), "{out}");
    assert_eq!(err, "azproxy: b: nothing answers\n");
}

#[test]
fn the_loop_says_so_when_every_proxy_did_it() {
    let network = Network { name: "main".to_string(), epoch: 0, members: vec!["a".to_string(), "b".to_string()] };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = for_each(&network, "proxies followed the link", &mut out, &mut err, &mut |_, _, _| Ok(exit::OK));
    assert_eq!(status, exit::OK);
    assert_eq!(String::from_utf8(out).unwrap(), "network main: 2 of 2 proxies followed the link\n");
    assert!(err.is_empty());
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
    let network = Network { name: "main".to_string(), epoch: 0, members: vec!["a".to_string(), "b".to_string(), "c".to_string()] };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let begun = std::time::Instant::now();
    let status = for_each_at_once(&network, "proxies took the file", &mut out, &mut err, &|name, out, _err| {
        // a is the slowest: at once, the three take as long as a; one after the other they would take three times as long.
        std::thread::sleep(std::time::Duration::from_millis(if name == "a" { 600 } else { 300 }));
        let _ = writeln!(out, "{name}: done");
        if name == "b" {
            return Err(Failure::new(exit::TRY_LATER, "no-answer", "nothing answers"));
        }
        Ok(exit::OK)
    });
    assert!(begun.elapsed() < std::time::Duration::from_millis(1100), "{:?}", begun.elapsed());
    assert_eq!(status, exit::TRY_LATER);
    assert_eq!(String::from_utf8(out).unwrap(), "a: done\nb: done\nc: done\nnetwork main: 2 of 3 proxies took the file; it did not work for b\n");
    assert_eq!(String::from_utf8(err).unwrap(), "azproxy: b: nothing answers\n");
}

#[test]
fn the_proxies_that_did_not_do_it_are_read_back_from_the_summary_lines() {
    let text = format!("== web1 ==\nnetwork main: 1 of 3 proxies took the file{}\n1 of 2 proxies took the records{}\n", not_done(&["web2", "web3"]), not_done(&["web3"]));
    assert_eq!(missed_in(&text), ["web2", "web3"]);
    assert_eq!(missed_in(&format!("network main: 2 of 2 proxies took the file{}\n", not_done(&[]))), Vec::<String>::new());
}
