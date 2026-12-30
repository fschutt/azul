use azlin_sdt::network::Network;
use azul_storage::testing::TempDir;

use super::*;
use crate::{home::ProxyRecord, sitelist::ProxySites};

fn server(home: &Home, name: &str) {
    let record = ProxyRecord { name: name.to_string(), login: format!("deploy@{name}.example.org"), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![7; 32], link: crate::fixtures::link(7), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System };
    home.save_record(&record).unwrap();
}

fn network(home: &Home, name: &str, members: &[&str]) {
    let mut network = Network::new(name).unwrap();
    members.iter().for_each(|member| {
        network.add(member).unwrap();
    });
    home.save_network(&network).unwrap();
}

fn bench(servers: &[&str]) -> (TempDir, Home) {
    let dir = TempDir::new("azproxy-overview");
    let home = Home::new(dir.path().join("home"));
    servers.iter().for_each(|name| server(&home, name));
    (dir, home)
}

/// Each server of `home` answers, but for those in `silent`.
fn listing(home: &Home, silent: &[&str]) -> Listing {
    let one = |name: String| {
        let sites = if silent.contains(&name.as_str()) { Err("no route to it".to_string()) } else { Ok(Vec::new()) };
        ProxySites { address: format!("{name}.example.org"), proxy: name, sites, memory: None, peers: None, disk: None, before: Ok(Vec::new()) }
    };
    Listing { proxies: home.names().into_iter().map(one).collect() }
}

fn shown(home: &Home, silent: &[&str]) -> Overview {
    Overview::of(home, &listing(home, silent), &|_| Ok(Vec::new()))
}

#[test]
fn default_stands_first_and_a_server_that_is_silent_says_why() {
    let (_dir, home) = bench(&["web1", "web2", "web3"]);
    network(&home, "apps", &["web3"]);
    network(&home, "default", &["web1", "web2"]);
    assert_eq!(names(&home), ["default", "apps"]);
    let overview = shown(&home, &["web2"]);
    let expected = "default: 2 servers
  web1   answers           web1.example.org
  web2   does not answer   web2.example.org (no route to it)
apps: 1 server
  web3   answers           web3.example.org
Next: azproxy deploy FOLDER
";
    assert_eq!((overview.text().as_str(), overview.reach()), (expected, Reach::NotAll));
    assert_eq!(shown(&home, &[]).reach(), Reach::All);
}

#[test]
fn a_server_in_no_network_stands_at_the_end_with_the_command_that_puts_it_into_default() {
    let (_dir, home) = bench(&["web1", "web2", "web3"]);
    network(&home, "apps", &["web1"]);
    let overview = shown(&home, &[]);
    assert!(overview.text().ends_with("in no network:\n  web2   answers   web2.example.org\n  web3   answers   web3.example.org\nNext: azproxy network move web2 default\n"), "{}", overview.text());
    network(&home, "default", &["web2"]);
    assert_eq!(shown(&home, &[]).next(), "azproxy network move web3 default");
}

#[test]
fn what_to_type_next_names_a_network_that_is_not_default() {
    let (_dir, home) = bench(&[]);
    assert_eq!(shown(&home, &[]).text(), "no network and no server yet\nNext: azproxy install USER@HOST\n");
    server(&home, "web1");
    network(&home, "apps", &["web1"]);
    assert_eq!(shown(&home, &[]).next(), "azproxy deploy FOLDER --network apps");
}

#[test]
fn a_server_that_another_computer_put_in_is_shown_without_a_question_to_it() {
    let (_dir, home) = bench(&["web1"]);
    network(&home, "default", &["web1"]);
    let overview = Overview::of(&home, &listing(&home, &[]), &|_| Ok(vec!["far".to_string()]));
    assert!(overview.text().starts_with("default: 2 servers\n  web1   answers                     web1.example.org\n  far    no login on this computer\n"), "{}", overview.text());
    assert_eq!(overview.reach(), Reach::All);
    assert_eq!(overview.to_json()["networks"][0]["servers"][1], json!({ "name": "far", "address": "", "answers": null, "why": "no login on this computer" }));
}

#[test]
fn a_network_file_that_is_damaged_is_named_and_nobody_is_sent_into_another_network() {
    let (_dir, home) = bench(&["web1"]);
    network(&home, "default", &["web1"]);
    std::fs::write(home.networks_dir().join("default"), "damaged\n").unwrap();
    let overview = shown(&home, &[]);
    let text = overview.text();
    assert!(text.starts_with("default: it cannot be read: ") && text.contains("in no network that can be read:\n  web1"), "{text}");
    assert!(!text.contains("network move") && !text.contains("network create"), "{text}");
    assert_eq!(overview.reach(), Reach::NotAll);
}

#[test]
fn the_json_has_the_networks_the_servers_outside_and_the_next_command() {
    let (_dir, home) = bench(&["web1", "web2"]);
    network(&home, "default", &["web1"]);
    let expected = json!({
        "networks": [{ "name": "default", "problem": null, "servers": [{ "name": "web1", "address": "web1.example.org", "answers": false, "why": "no route to it" }] }],
        "outside": [{ "name": "web2", "address": "web2.example.org", "answers": true, "why": null }],
        "next": "azproxy network move web2 default",
    });
    assert_eq!(shown(&home, &["web1"]).to_json(), expected);
}
