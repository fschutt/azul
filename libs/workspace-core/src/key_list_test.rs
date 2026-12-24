//! The list of the keys, put together from a workspace and a report that the tests make: keys made here, no file, no keychain.

use super::*;
use crate::{
    admin_model,
    key_store::MemoryKeyStore,
    ssh_audit::AuditedKey,
    ssh_keys::generate_in_store,
    ssh_move::Progress,
    ssh_vault::{Listed, MovedKey, Name},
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
    assert_eq!(ws.ssh.keep(&key, Name::Fixed("web".to_string()), Some(1_600_000_000)), Listed::New);
    let report = AuditReport { keys: vec![seen("/home/a/.ssh/web_key", &key, &["WEB", "web.example.com", "build", "*.lan", "*"], &[])], ..AuditReport::default() };

    let list = keys(&ws, Some(&report));
    assert_eq!(list.len(), 1);
    let line = &list[0];
    assert_eq!(line.name, "web");
    assert_eq!(line.places, vec![Place::Keychain, Place::File("/home/a/.ssh/web_key".to_string())]);
    assert_eq!(line.made, Made::At(1_600_000_000), "the day it was made here, not the day of a copy");
    // the config names the server by its name and by its address: that is the server, once
    let id = ws.servers[0].id.clone();
    let shown: Vec<UsedOn> = line.shown_on().cloned().collect();
    assert_eq!(shown, vec![UsedOn::Server { id, name: "web".to_string(), role: Role::SignsIn }, UsedOn::Host("build".to_string()), UsedOn::Rule("*.lan".to_string()), UsedOn::AnyHost]);
    // replaced in one place, the other one would still have the old key
    assert_eq!(line.replaced_on(), Err(NotReplaced::TwoPlaces));
    assert_eq!(line.may_be_deleted(), Err(NotDeleted::SignsIn(vec!["web".to_string()])));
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
    assert_eq!((line.may_be_deleted(), line.replaced_on()), (Err(NotDeleted::StillOn("web".to_string())), Err(NotReplaced::HasNewer)));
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
    assert_eq!(list[1].replaced_on(), Err(NotReplaced::NoServer), "no host is named");
    assert_eq!((list[1].may_be_deleted(), list[0].may_be_deleted()), (Ok(()), Err(NotDeleted::OtherProgram)));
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
    assert_eq!(keys(&ws, Some(&there))[0].replaced_on(), Ok(vec![Spot::Host("build".to_string()), Spot::Host("vps".to_string())]), "a pattern and a Match block are no host");
    let held = AuditReport { keys: vec![seen("", &key, &hosts, &[])], ..AuditReport::default() };
    assert_eq!(keys(&ws, Some(&held))[0].replaced_on(), Err(NotReplaced::OtherProgram), "it is no file");
}

#[test]
fn a_key_of_the_keychain_is_in_the_list_before_and_after_it_has_a_server() {
    let store = MemoryKeyStore::new();
    let mut ws = no_keys();
    let key = generate_in_store(&store, "azlin-server").unwrap();
    assert_eq!(ws.ssh.keep(&key, Name::ForNow(String::new()), Some(7)), Listed::New);
    let list = keys(&ws, None);
    assert_eq!((list.len(), list[0].name.as_str(), list[0].made), (1, "azlin-server", Made::At(7)));
    assert_eq!((list[0].may_be_deleted(), list[0].replaced_on()), (Ok(()), Err(NotReplaced::NoServer)));

    let server = ws.servers[0].id.clone();
    ws.servers[0].key = Some(key.clone());
    assert_eq!(keys(&ws, None)[0].may_be_deleted(), Err(NotDeleted::SignsIn(vec!["web".to_string()])));
    // the server goes, its key is still in the keychain: it stands there, by the name of its server, and can be deleted
    assert!(ws.remove_server(&server));
    let list = keys(&ws, None);
    assert_eq!((list.len(), list[0].name.as_str(), list[0].may_be_deleted()), (1, "web", Ok(())));
}

#[test]
fn a_key_is_put_only_where_the_app_signs_in() {
    let store = MemoryKeyStore::new();
    let mut ws = no_keys();
    let (own, laptop) = (generate_in_store(&store, "web").unwrap(), generate_in_store(&store, "laptop").unwrap());
    assert_eq!(ws.ssh.keep(&laptop, Name::Fixed("laptop".to_string()), Some(7)), Listed::New);
    let line = |ws: &Workspace| keys(ws, None).into_iter().find(|line| line.name == "laptop").unwrap();
    assert_eq!(can_be_put(&line(&ws), &ws.servers[0]), Err(NotPut::NoSignIn));
    ws.servers[0].key = Some(own);
    assert_eq!(can_be_put(&line(&ws), &ws.servers[0]), Ok(()));
    let server = ws.servers[0].id.clone();
    ws.ssh.note_put(&id_of(&laptop), &server);
    let there = line(&ws);
    assert!(there.opens(&server));
    // the person's own way in: the app does not need it, so it can be deleted
    assert_eq!((there.used_on.clone(), there.may_be_deleted()), (vec![UsedOn::Server { id: server, name: "web".to_string(), role: Role::Opens }], Ok(())));
}

/// A server that came from azproxy names the file of its key and nothing else. The look at the disk knows the key in it: that is one line,
/// and it can not be deleted, or replaced without the server.
#[test]
fn a_file_that_a_server_signs_in_with_is_one_line_with_the_server() {
    let store = MemoryKeyStore::new();
    let (key, before) = (generate_in_store(&store, "k").unwrap(), generate_in_store(&store, "k").unwrap());
    let by_file = |path: &str| KeyRef { path: path.to_string(), algorithm: String::new(), public_line: None, fingerprint: None, key_id: None, generated: false, ..key.clone() };
    let there = AuditReport { keys: vec![seen("/home/a/.ssh/k", &key, &["build"], &[])], ..AuditReport::default() };
    // the server knows the file only, writes it with `~`, or knows the key that lay there before
    for named in [by_file("/home/a/.ssh/k"), by_file("~/.ssh/k"), KeyRef { path: "/home/a/.ssh/k".to_string(), ..before }] {
        let mut ws = no_keys();
        ws.servers[0].key = Some(named.clone());
        let list = keys(&ws, Some(&there));
        assert_eq!(list.len(), 1, "{list:?}");
        let line = &list[0];
        assert_eq!((&line.id, &line.fingerprint, &line.public_line), (&id_of(&named), &key.fingerprint, &key.public_line), "what lies in the file now");
        assert_eq!(line.algorithm, key.algorithm);
        assert_eq!(line.may_be_deleted(), Err(NotDeleted::SignsIn(vec!["web".to_string()])));
        let spots = line.replaced_on().unwrap();
        assert!(spots.contains(&Spot::Host("build".to_string())) && spots.contains(&Spot::Server { id: ws.servers[0].id.clone(), name: "web".to_string() }), "{spots:?}");
    }
    assert!(!same_file("/home/a/.ssh/k", "/home/a/.ssh/k2") && !same_file("", "") && !same_file("~", "/home/a"));
}
