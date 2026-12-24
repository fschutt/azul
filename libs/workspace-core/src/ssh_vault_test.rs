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
fn the_day_of_a_key_is_kept_and_the_oldest_goes_first() {
    let store = MemoryKeyStore::new();
    let mut vault = SshVault::default();
    let key = generate_in_store(&store, "k").unwrap();
    vault.note_made(&KeyRef { fingerprint: None, ..key.clone() }, 5);
    assert!(vault.is_empty());
    for i in 0..=MAX_MADE {
        vault.note_made(&KeyRef { fingerprint: Some(format!("SHA256:{i}")), ..key.clone() }, 100 + i as u64);
    }
    assert_eq!(vault.made.len(), MAX_MADE);
    assert!(!vault.made.contains_key("SHA256:0") && vault.made.contains_key("SHA256:1"));
    assert!(!vault.is_empty());
    let read: SshVault = serde_json::from_str(&serde_json::to_string(&vault).unwrap()).unwrap();
    assert_eq!(read, vault);
}
