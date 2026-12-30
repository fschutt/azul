use azul_storage::testing::TempDir;

use super::*;
use crate::{home::ProxyRecord, outcome};

fn home_with(names: &[&str]) -> (TempDir, Home) {
    let dir = TempDir::new("azproxy-networks");
    let home = Home::new(dir.path().join("home"));
    for name in names {
        home.save_record(&ProxyRecord { name: (*name).to_string(), login: format!("deploy@{name}.example.org"), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![name.len() as u8; 32], link: crate::fixtures::link(name.len() as u8), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
    }
    (dir, home)
}

/// Makes the network `name` on this computer, with these servers, as a command leaves it.
fn made(home: &Home, name: &str, members: &[&str]) {
    home.save_network(&Network { name: name.to_string(), epoch: 0, members: names(members) }).unwrap();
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

/// RED when a deploy to a network without servers ends as if it had put the page somewhere.
#[test]
fn a_network_without_servers_is_refused_where_a_server_is_needed() {
    let (_dir, home) = home_with(&["one"]);
    made(&home, "later", &[]);
    let refused = members_of(&home, "later").unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (exit::REFUSED, "network-empty"));
    assert!(refused.message.ends_with("azproxy network move SERVER later"), "{}", refused.message);
    assert_eq!(members_of(&home, "none").unwrap_err().code, "unknown-network");
    made(&home, "later", &["one"]);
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

/// The signed list of the network `blog`: `three`, which this computer knows, and `two`, which another computer of the owner put in.
#[cfg(feature = "install")]
fn blog_of_two_computers(home: &Home) {
    use crate::serverlist::{Member, ServerList};
    let member = |name: &str, byte: u8| Member { name: name.to_string(), id: azlin_sdt::text::hex(&[byte; 16]), link: crate::fixtures::link(byte), addresses: vec![format!("203.0.113.{byte}").parse().unwrap()], place: None, port: None };
    let list = ServerList { network: "blog".to_string(), origin: crate::fixtures::ORIGIN, serial: 2, issued: 1_800_000_000, members: vec![member("three", 5), member("two", 7)] };
    let owner = crate::records::generate_control_key(&mut azul_crypto::rng::OsRng).unwrap().1;
    crate::fixtures::keep_list(home, &list, &owner);
}

/// Another computer may have made websites on them, with a key that is not here. RED when such a server is left out, and when one that was taken out is still counted.
#[cfg(feature = "install")]
#[test]
fn a_server_that_only_the_list_of_a_network_names_cannot_be_asked() {
    let (_dir, home) = home_with(&["one", "three"]);
    made(&home, "main", &["one"]);
    made(&home, "blog", &["three"]);
    assert!(cannot_be_asked(&home).unwrap().is_empty());
    blog_of_two_computers(&home);
    assert_eq!(cannot_be_asked(&home).unwrap(), ["two"]);
    crate::serverlist::will_leave(&crate::scripted::Scripted::new(1), &home, "blog", &["two"]).unwrap();
    assert!(cannot_be_asked(&home).unwrap().is_empty());
}

/// RED when a certificate, or a list of the sites, is made for the servers of this computer only, while the network has more.
#[cfg(feature = "install")]
#[test]
fn the_servers_of_a_network_are_the_ones_here_and_the_ones_of_its_list() {
    let (_dir, home) = home_with(&["one", "three"]);
    made(&home, "main", &["one"]);
    made(&home, "blog", &["three"]);
    blog_of_two_computers(&home);
    assert_eq!(all_servers(&home, "main").unwrap(), ["one"]);
    assert_eq!(all_servers(&home, "blog").unwrap(), ["three", "two"]);
    assert_eq!(all_servers(&home, "shop").unwrap_err().code, "unknown-network");
}

/// A damaged list may have named somebody. RED when it counts as one that names nobody.
#[cfg(feature = "install")]
#[test]
fn a_damaged_list_is_no_answer_to_who_is_in_the_network() {
    let (_dir, home) = home_with(&["three"]);
    made(&home, "blog", &["three"]);
    blog_of_two_computers(&home);
    std::fs::write(home.dir().join("lists/blog.txt"), "no list").unwrap();
    for failure in [cannot_be_asked(&home).unwrap_err(), all_servers(&home, "blog").unwrap_err()] {
        assert_eq!((failure.exit, failure.code.as_str()), (exit::CONFIG, "list-damaged"));
    }
}
