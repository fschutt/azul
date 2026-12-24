//! The list of the keys, put together from a workspace and a report that the tests make: keys made here, no file, no keychain.

use super::*;
use crate::{
    admin_model,
    key_store::MemoryKeyStore,
    ssh_audit::AuditedKey,
    ssh_keys::generate_in_store,
    ssh_move::Progress,
    ssh_vault::MovedKey,
};

fn no_keys() -> Workspace {
    let mut ws = admin_model::sample();
    for server in &mut ws.servers {
        server.key = None;
        server.classical_key = None;
    }
    ws.servers[0].name = "web".to_string();
    ws.servers[0].host = "web.example.com".to_string();
    ws
}

fn seen(path: &str, key: &KeyRef, hosts: &[&str], issues: &[KeyIssue]) -> AuditedKey {
    AuditedKey {
        path: path.to_string(),
        algorithm: key.algorithm.clone(),
        fingerprint: key.fingerprint.clone(),
        public_line: key.public_line.clone(),
        modified: 1_700_000_000,
        hosts: hosts.iter().map(|h| (*h).to_string()).collect(),
        issues: issues.to_vec(),
        ..AuditedKey::default()
    }
}

#[test]
fn a_key_that_is_known_from_two_sides_is_one_line() {
    let store = MemoryKeyStore::new();
    let mut ws = no_keys();
    let key = generate_in_store(&store, "web").unwrap();
    ws.servers[0].key = Some(key.clone());
    ws.ssh.note_made(&key, 1_600_000_000);
    let report = AuditReport { keys: vec![seen("/home/a/.ssh/web_key", &key, &["WEB", "web.example.com", "build", "*.lan", "*"], &[])], ..AuditReport::default() };

    let list = keys(&ws, Some(&report));
    assert_eq!(list.len(), 1);
    let line = &list[0];
    assert_eq!(line.name, "web");
    assert_eq!(line.places, vec![Place::Keychain, Place::File("/home/a/.ssh/web_key".to_string())]);
    assert_eq!(line.made, Made::At(1_600_000_000), "the day it was made here, not the day of a copy");
    // the config names the server by its name and by its address: that is the server, once
    let id = ws.servers[0].id.clone();
    assert_eq!(line.used_on, vec![UsedOn::Server { id, name: "web".to_string() }, UsedOn::Host("build".to_string()), UsedOn::Rule("*.lan".to_string()), UsedOn::AnyHost]);
    // a server of the workspace signs in with it: its file is not changed for the other hosts alone
    assert_eq!(line.replaced_on(), None);
    assert!(line.opens(&ws.servers[0].id) && !line.opens("another"));
    assert_eq!(line.todo, vec![]);
}

#[test]
fn an_old_key_of_a_server_says_which_server_it_still_opens() {
    let store = MemoryKeyStore::new();
    let mut ws = no_keys();
    let (new, old) = (generate_in_store(&store, "web").unwrap(), generate_in_store(&store, "web").unwrap());
    ws.servers[0].key = Some(new.clone());
    ws.servers[0].classical_key = Some(old.clone());
    let list = keys(&ws, None);
    assert_eq!(list.len(), 2);
    let line = list.iter().find(|line| line.fingerprint == old.fingerprint).unwrap();
    assert_eq!(line.todo, vec![Todo::StillOn { server: ws.servers[0].id.clone(), name: "web".to_string() }]);
    assert_eq!(list.iter().find(|line| line.fingerprint == new.fingerprint).unwrap().todo, vec![]);
    assert_eq!(line.made, Made::NotKnown);
}

#[test]
fn a_key_of_the_disk_is_named_by_its_file_and_one_of_a_program_by_its_comment() {
    let store = MemoryKeyStore::new();
    let ws = no_keys();
    let (disk, held) = (generate_in_store(&store, "a").unwrap(), generate_in_store(&store, "b").unwrap());
    let report = AuditReport {
        keys: vec![
            seen("/home/a/.ssh/id_ed25519", &disk, &["*"], &[KeyIssue::NoPassword]),
            AuditedKey { path: String::new(), comment: "anna@laptop".to_string(), modified: 0, in_agent: true, ..seen("", &held, &[], &[]) },
            AuditedKey { path: r"C:\Users\a\.ssh\old".to_string(), algorithm: "pkcs8".to_string(), ..AuditedKey::default() },
        ],
        ..AuditReport::default()
    };
    let list = keys(&ws, Some(&report));
    let names: Vec<&str> = list.iter().map(|line| line.name.as_str()).collect();
    assert_eq!(names, ["anna@laptop", "id_ed25519", "old"]);
    assert_eq!(list[0].places, vec![Place::OtherProgram]);
    assert_eq!(list[1].todo, vec![Todo::Issue(KeyIssue::NoPassword)]);
    assert_eq!(list[1].file(), Some("/home/a/.ssh/id_ed25519"));
    assert_eq!(list[1].replaced_on(), None, "no host is named");
    assert_eq!(list[2].id, r"C:\Users\a\.ssh\old", "a key without a known public half is known by its file");
}

#[test]
fn a_moved_key_says_what_is_left_to_do() {
    let store = MemoryKeyStore::new();
    let mut ws = no_keys();
    let key = generate_in_store(&store, "id_ed25519").unwrap();
    let moved = MovedKey { key: key.clone(), file: "/home/a/.ssh/id_ed25519".to_string(), hosts: vec!["build".to_string()], moved_at: 1, progress: Progress { kept: true, ..Progress::default() } };
    assert!(ws.ssh.put_moved(moved.clone()));
    let there = AuditReport { keys: vec![seen("/home/a/.ssh/id_ed25519", &key, &["build"], &[KeyIssue::Readable { mode: 0o644 }, KeyIssue::NoPassword])], ..AuditReport::default() };
    assert_eq!(keys(&ws, Some(&there))[0].todo, vec![Todo::FileStillThere, Todo::Issue(KeyIssue::Readable { mode: 0o644 })]);
    assert_eq!(keys(&ws, None)[0].todo, vec![Todo::FileStillThere]);
    // the file was taken away by hand
    assert_eq!(keys(&ws, Some(&AuditReport::default()))[0].todo, vec![Todo::NotForTerminal]);
    ws.ssh.moved[0].progress.deleted = true;
    assert_eq!(keys(&ws, None)[0].todo, vec![Todo::NotForTerminal]);
    // a move that did not get the key into the keychain is no key of the keychain
    ws.ssh.moved[0].progress = Progress::default();
    assert!(keys(&ws, None).is_empty());
}

#[test]
fn a_key_file_is_replaced_on_the_hosts_that_name_it() {
    let store = MemoryKeyStore::new();
    let ws = no_keys();
    let key = generate_in_store(&store, "k").unwrap();
    let hosts = ["build", "*.lan", "Match user ci", "vps"];
    let there = AuditReport { keys: vec![seen("/home/a/.ssh/k", &key, &hosts, &[])], ..AuditReport::default() };
    assert_eq!(keys(&ws, Some(&there))[0].replaced_on(), Some(vec!["build".to_string(), "vps".to_string()]), "a pattern and a Match block are no host");
    let held = AuditReport { keys: vec![seen("", &key, &hosts, &[])], ..AuditReport::default() };
    assert_eq!(keys(&ws, Some(&held))[0].replaced_on(), None, "it is no file");
}
