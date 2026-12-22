use std::{fs, path::Path, sync::Mutex};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    relay::remote::tests::{home_with, server, LocalServer},
    scripted::Scripted,
};

const SITE: &str = "wp.example.org";

fn proxy(name: &str, epoch: u64, primary_up: bool) -> OnServer<Json> {
    OnServer { proxy: name.to_string(), result: Ok(json!({ "epoch": epoch, "nodes": [{ "name": "a1", "shard": "a", "role": "primary", "up": primary_up }, { "name": "a2", "shard": "a", "role": "replica", "up": true }, { "name": "b1", "shard": "b", "role": "primary", "up": true }] })) }
}

fn silent(name: &str) -> OnServer<Json> {
    OnServer { proxy: name.to_string(), result: Err(Failure::new(exit::TRY_LATER, "x", "no route")) }
}

fn main() -> Servers {
    Servers::Network("main".to_string())
}

#[test]
fn a_switch_starts_only_when_no_proxy_can_be_left_behind() {
    may_switch(&[proxy("one", 3, true), proxy("two", 3, true)], &main(), "a2", false).unwrap();
    may_switch(&[proxy("one", 3, false), proxy("two", 3, false)], &main(), "a2", true).unwrap();
    let said = |seen: &[OnServer<Json>], lost| may_switch(seen, &main(), "a2", lost).unwrap_err().message;
    assert!(said(&[proxy("one", 3, true), silent("two")], false).contains("azproxy network remove main two"), "the way out has a name");
    assert!(said(&[proxy("one", 3, true), proxy("two", 2, true)], false).contains("two has another topology"));
    assert!(said(&[proxy("one", 3, false), proxy("two", 3, true)], true).contains("two still reaches the primary"), "a cut link of one proxy is no dead primary");
    // The primary of the other shard is up, and says nothing about this one.
    assert!(may_switch(&[proxy("one", 3, false)], &main(), "b1", true).unwrap_err().message.contains("not lost"));
    assert!(may_switch(&[proxy("one", 3, true)], &main(), "nobody", false).unwrap_err().message.contains("knows no server"));
    let mut stale = proxy("one", 3, true);
    stale.result.as_mut().unwrap()["trouble"] = json!("the file is not text");
    assert!(may_switch(&[stale], &main(), "a2", false).unwrap_err().message.contains("the file is not text"));
}

/// Two servers whose azproxy answers `nodes`, `promote` and `topology set` as the real one does; `two` ends `topology set` with `code`.
fn network(dir: &TempDir, code: i32) -> (LocalServer, Home) {
    let keys = Scripted::new(1);
    let home = home_with(dir, &["one", "two"], &keys);
    let homes: Vec<(String, std::path::PathBuf)> = ["one", "two"].iter().map(|name| server(dir, name, "{}", 0)).collect();
    let mut topology = Topology::default();
    topology.kind = super::super::config::Kind::Replicas;
    topology.epoch = 4;
    for (at, role) in [super::super::config::Role::Replica, super::super::config::Role::Primary].into_iter().enumerate() {
        topology.nodes.push(super::super::config::Node { role, ..super::super::config::Node::new(&format!("db{at}"), &format!("mysql://shop@db{at}:3306/shop"), "DB") });
    }
    let switched = json!({ "toml": topology.to_toml(), "notes": ["db0 is closed"] });
    for (name, folder) in &homes {
        let set = if name == "two" { code } else { 0 };
        let program = format!(
            "#!/bin/sh\necho \"$*\" >> \"$HOME/calls\"\ncase \"$2\" in\nnodes) echo '{}';;\npromote) cat <<'END'\n{switched}\nEND\n;;\ntopology) [ \"$3\" = remove ] && {{ echo '{{\"ok\":true}}'; exit 0; }}; [ \"$3\" = set ] || {{ cat \"$HOME/topology.json\"; exit 0; }}; cat > \"$HOME/stdin\"; [ {set} = 0 ] || {{ echo 'the disk is full' >&2; exit {set}; }}; echo '{{\"ok\":true,\"warning\":\"db0 takes writes\"}}';;\nesac\n",
            json!({ "epoch": 3, "kind": "replicas", "nodes": [{ "name": "db0", "shard": "", "role": "primary", "up": true }, { "name": "db1", "shard": "", "role": "replica", "up": true }] })
        );
        fs::write(folder.join(".local/bin/azproxy"), program).unwrap();
        fs::write(folder.join("topology.json"), json!({ "epoch": 3, "kind": "replicas", "nodes": [{ "name": "db0", "role": "primary" }] }).to_string()).unwrap();
    }
    (LocalServer { keys, homes, scripts: Mutex::new(Vec::new()) }, home)
}

fn calls(server: &LocalServer, at: usize) -> String {
    fs::read_to_string(server.homes[at].1.join("calls")).unwrap_or_default()
}

fn stdin(folder: &Path) -> String {
    fs::read_to_string(folder.join("stdin")).unwrap_or_default()
}

#[test]
fn one_server_switches_and_every_other_one_gets_its_topology() {
    let dir = TempDir::new("topology-remote");
    let (ssh, home) = network(&dir, 0);
    let done = promote(&ssh, &home, &Servers::Network("main".to_string()), SITE, "db1", false, None).unwrap();
    assert_eq!((done.topology.epoch, done.notes.as_slice(), done.missed.len()), (4, &["db0 is closed".to_string(), "db0 takes writes".to_string()][..], 0));
    assert!(calls(&ssh, 0).starts_with("relay nodes") && calls(&ssh, 0).contains("promote db1") && !calls(&ssh, 0).contains("topology set"));
    assert!(calls(&ssh, 1).starts_with("relay nodes") && calls(&ssh, 1).contains("topology set --moved") && !calls(&ssh, 1).contains("promote"), "the switch is made once");
    assert_eq!(Topology::parse(&stdin(&ssh.homes[1].1)), Ok(done.topology));
}

#[test]
fn a_server_that_was_not_told_is_named() {
    let dir = TempDir::new("topology-remote-missed");
    let (ssh, home) = network(&dir, 74);
    let done = promote(&ssh, &home, &Servers::Network("main".to_string()), SITE, "db1", false, None).unwrap();
    assert_eq!((done.missed.len(), done.missed[0].0.as_str(), done.missed[0].1.message.as_str()), (1, "two", "the disk is full"));
}

#[test]
fn a_primary_that_a_server_reaches_is_not_lost_and_nothing_is_switched() {
    let dir = TempDir::new("topology-remote-lost");
    let (ssh, home) = network(&dir, 0);
    assert!(promote(&ssh, &home, &Servers::Network("main".to_string()), SITE, "db1", true, None).unwrap_err().message.contains("not lost"));
    assert!(!calls(&ssh, 0).contains("promote") && !calls(&ssh, 1).contains("promote"));
}

#[test]
fn one_server_of_a_network_is_not_switched_alone() {
    let dir = TempDir::new("topology-remote-one");
    let (ssh, home) = network(&dir, 0);
    let why = promote(&ssh, &home, &Servers::Proxy("one".to_string()), SITE, "db1", false, None).unwrap_err().message;
    assert!(why.contains("--network main") && calls(&ssh, 0).is_empty(), "{why}");
}

#[test]
fn the_password_of_the_administrator_is_on_the_standard_input_only() {
    let dir = TempDir::new("topology-remote-admin");
    let (ssh, home) = network(&dir, 0);
    let admin = Admin { user: "root".to_string(), password: Zeroizing::new("sehr-geheim".to_string()) };
    promote(&ssh, &home, &Servers::Network("main".to_string()), SITE, "db1", false, Some(&admin)).unwrap();
    assert!(calls(&ssh, 0).contains("promote db1") && calls(&ssh, 0).contains("--admin root"), "the whole line is in the file: {}", calls(&ssh, 0));
    assert!(!calls(&ssh, 0).contains("geheim") && !calls(&ssh, 1).contains("geheim"));
    let scripts = ssh.scripts.lock().unwrap();
    let with: Vec<&String> = scripts.iter().filter(|script| script.contains("sehr-geheim")).collect();
    assert!(with.len() == 1 && with[0].contains("--admin"), "one script has it, behind the end mark of the input");
}

/// Each server goes back to the primary of its own file, so one that missed a switch would bring the old one back.
#[test]
fn a_network_goes_back_to_one_database_only_when_every_server_has_the_same_primary() {
    let dir = TempDir::new("topology-remote-remove");
    let (ssh, home) = network(&dir, 0);
    let main = main();
    let removed = |at: usize| calls(&ssh, at).contains("topology remove");
    assert!(remove(&ssh, &home, &Servers::Proxy("two".to_string()), SITE).unwrap_err().message.contains("--network main"));
    let file = ssh.homes[1].1.join("topology.json");
    let same = fs::read_to_string(&file).unwrap();
    fs::write(&file, same.replace("\"epoch\":3", "\"epoch\":2").replace("db0", "db1")).unwrap();
    let why = remove(&ssh, &home, &main, SITE).unwrap_err().message;
    assert!(why.contains("two and one do not have the same topology") && why.contains("set --moved --site wp.example.org --proxy two"), "{why}");
    fs::write(&file, "").unwrap();
    assert!(remove(&ssh, &home, &main, SITE).unwrap_err().message.contains("azproxy network remove main two"));
    assert!(!removed(0) && !removed(1), "nothing was changed");
    fs::write(&file, same).unwrap();
    assert!(remove(&ssh, &home, &main, SITE).unwrap().iter().all(|one| one.result.is_ok()));
    assert!(removed(0) && removed(1));
}

/// What a person is told to do for a server that was not told: the output of `topology` of another one goes into `topology set`.
#[test]
fn the_topology_of_one_server_is_the_file_for_another() {
    let dir = TempDir::new("topology-remote-file");
    let (ssh, home) = network(&dir, 0);
    let topology = promote(&ssh, &home, &Servers::Network("main".to_string()), SITE, "db1", false, None).unwrap().topology;
    fs::write(ssh.homes[0].1.join("topology.json"), super::super::command::to_json(&topology).to_string()).unwrap();
    let line: Vec<String> = ["relay", "topology", "--site", SITE, "--proxy", "one"].map(str::to_string).to_vec();
    let command = crate::help::COMMANDS.iter().find(|command| command.name == "relay").unwrap();
    let parsed = crate::args::parse(command, &line[1..]).unwrap();
    let env = Env { home: None, keychain: crate::keychain::Keychain::files(), exe_dir: None, ssh_dir: None, ssh: None, host_name: None, vars: crate::cli::Vars::default(), resolve: None, now: 1_800_000_000, stdin: None, allow_classical_kex: false, cloudflare_api: None };
    let mut out = Vec::new();
    super::command(&parsed, &env, &ssh, &home, &Servers::Proxy("one".to_string()), "topology", SITE, &mut out).unwrap();
    assert_eq!(Topology::parse(&String::from_utf8(out).unwrap()), Ok(topology));
    assert_eq!(as_file(&json!({ "kind": "single", "epoch": 0, "nodes": [] }), SITE).unwrap(), format!("{SITE} has one database\n"));
}
