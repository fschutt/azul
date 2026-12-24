use super::*;
use crate::{
    admin_model,
    key_store::MemoryKeyStore,
    ssh_agent_policy::Confirm,
    ssh_keys::generate_in_store,
};

#[test]
fn the_agent_offers_moved_and_server_keys_once_each() {
    let store = MemoryKeyStore::new();
    let mut ws = admin_model::sample();
    for server in &mut ws.servers {
        server.key = None;
        server.classical_key = None;
    }
    let server_key = generate_in_store(&store, "srv").unwrap();
    let moved_key = generate_in_store(&store, "laptop").unwrap();
    let first = ws.servers.first_mut().unwrap();
    first.key = Some(server_key.clone());
    first.host_key = Some("SHA256:host".into());
    // a key file the person points at is not in the store: not offered
    let file_key = KeyRef { path: "/home/a/.ssh/id_ed25519".into(), ..moved_key.clone() };
    if let Some(second) = ws.servers.get_mut(1) {
        second.key = Some(file_key);
    }
    assert!(ws.ssh.put_moved(MovedKey { key: moved_key.clone(), file: "/home/a/.ssh/id_ed25519".into(), hosts: vec!["build".into()], moved_at: 1, progress: Progress { kept: true, ..Progress::default() } }));
    let keys = agent_keys(&ws);
    assert_eq!(keys.len(), 2, "{keys:?}");
    assert_eq!(keys[0].0.fingerprint, moved_key.fingerprint);
    assert_eq!(keys[0].1, KeyPolicy::default());
    assert_eq!(keys[1].1.hosts, vec!["SHA256:host".to_string()]);
    // a policy of its own wins
    let own = KeyPolicy { confirm: Confirm::ForMinutes(10), ..KeyPolicy::default() };
    ws.ssh.policies.insert(server_key.fingerprint.clone().unwrap(), own.clone());
    assert_eq!(agent_keys(&ws)[1].1, own);
    // a move not yet kept is not offered
    ws.ssh.moved[0].progress.kept = false;
    assert_eq!(agent_keys(&ws).len(), 1);
}

#[test]
fn moved_keys_are_capped_and_replaced_by_fingerprint() {
    let store = MemoryKeyStore::new();
    let mut vault = SshVault::default();
    assert!(vault.is_empty());
    let key = generate_in_store(&store, "k").unwrap();
    let moved = MovedKey { key: key.clone(), file: "/a".into(), hosts: Vec::new(), moved_at: 1, progress: Progress::default() };
    assert!(vault.put_moved(moved.clone()));
    assert!(vault.put_moved(MovedKey { moved_at: 2, ..moved.clone() }));
    assert_eq!(vault.moved.len(), 1);
    assert_eq!(vault.moved[0].moved_at, 2);
    for i in 0..MAX_MOVED + 3 {
        let mut other = moved.clone();
        other.key.fingerprint = Some(format!("SHA256:{i}"));
        let _ = vault.put_moved(other);
    }
    assert_eq!(vault.moved.len(), MAX_MOVED);
    // the saved form leaves out what is empty
    assert_eq!(serde_json::to_string(&SshVault::default()).unwrap(), "{\"agent_at_login\":false}");
}

#[test]
fn a_key_is_in_the_list_once_and_a_name_that_a_person_gave_stays() {
    let store = MemoryKeyStore::new();
    let mut vault = SshVault::default();
    let key = generate_in_store(&store, "azlin-server").unwrap();
    let id = id_of(&key);
    // made for a server that is not there yet: it has the name that the key has at the provider
    assert_eq!(vault.keep(&key, Name::ForNow(String::new()), Some(5)), Listed::New);
    assert_eq!(vault.kept_key(&id).unwrap().name, Name::ForNow("azlin-server".to_string()));
    // the first server gives it its name, the second one does not
    assert_eq!(vault.keep(&key, Name::Fixed("web".to_string()), Some(9)), Listed::Known);
    assert_eq!(vault.keep(&key, Name::Fixed("mail".to_string()), None), Listed::Known);
    let kept = vault.kept_key(&id).unwrap();
    assert_eq!((kept.name.text(), kept.made, vault.kept.len()), ("web", Some(5), 1));
    assert!(!vault.is_empty());
    let read: SshVault = serde_json::from_str(&serde_json::to_string(&vault).unwrap()).unwrap();
    assert_eq!(read, vault);
}

#[test]
fn a_full_list_takes_no_key_and_loses_none() {
    let store = MemoryKeyStore::new();
    let mut vault = SshVault::default();
    let key = generate_in_store(&store, "k").unwrap();
    let numbered = |i: usize| KeyRef { fingerprint: Some(format!("SHA256:{i}")), ..key.clone() };
    for i in 0..MAX_KEPT {
        assert_eq!(vault.keep(&numbered(i), Name::Fixed(format!("k{i}")), None), Listed::New);
    }
    assert_eq!(vault.keep(&numbered(MAX_KEPT), Name::Fixed("one more".to_string()), None), Listed::NoRoom);
    assert_eq!(vault.keep(&numbered(0), Name::Fixed("k0".to_string()), None), Listed::Known);
    assert!(vault.kept.len() == MAX_KEPT && !vault.has_room());
    vault.forget("SHA256:0");
    assert!(vault.has_room() && vault.kept_key("SHA256:0").is_none());
}

#[test]
fn a_replaced_key_and_a_server_that_is_gone_open_nothing_more() {
    let store = MemoryKeyStore::new();
    let mut vault = SshVault::default();
    let key = generate_in_store(&store, "k").unwrap();
    let id = id_of(&key);
    assert_eq!(vault.keep(&key, Name::Fixed("k".to_string()), None), Listed::New);
    vault.note_put(&id, "srv-1");
    vault.note_put(&id, "srv-2");
    vault.forget_server("srv-1");
    assert_eq!(vault.put_on[&id].iter().collect::<Vec<_>>(), ["srv-2"]);
    // a server that did not give up the line is still named
    vault.note_replaced(&id);
    assert_eq!((vault.kept[0].standing, vault.put_on.len()), (Standing::Replaced, 1));
    vault.note_off(&id, "srv-2");
    vault.note_off(&id, "srv-2");
    assert!(vault.put_on.is_empty());
}
