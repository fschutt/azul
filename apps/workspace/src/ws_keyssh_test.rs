use azul_storage::keyring::MemoryKeyring;

use super::*;

fn target(key: &str) -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: key.into(), known_hosts: "/nonexistent/known_hosts".into() }
}

#[test]
fn a_kept_key_needs_the_keyring_and_is_never_taken_for_a_file() {
    let none = KeySsh::new(None);
    assert_eq!(none.run(&target("store:web"), "true", Duration::from_secs(1)).unwrap_err().key, "azworkspace-connect-no-keychain");
    let with = KeySsh::new(Some(Arc::new(MemoryKeyring::default())));
    // the keyring has no such key: the call ends there, with no connection and no ssh program
    let missing = with.run(&target("store:web"), "true", Duration::from_secs(1)).unwrap_err();
    assert_ne!(missing.key, "azworkspace-connect-no-keychain");
}

/// Finding 5 of the review of 22 December: a sign-out in the middle of an update took the key away, and with it the way back of the
/// servers that were changed already.
#[test]
fn the_keys_of_a_piece_of_work_outlive_the_sign_out() {
    use azul_storage::keyring::{GatedKeyring, KeyringGate};
    use azworkspace_core::key_store::KeyStore as _;
    let gate = KeyringGate::closed();
    let ring = gate.for_this_session(Arc::new(GatedKeyring::new(MemoryKeyring::default(), gate.clone()).opening_for("a press")));
    let pair = azworkspace_core::ssh_keys::generate("a test").unwrap();
    crate::ws_keystore::KeyringKeys::new(ring.clone()).put("web", &azworkspace_core::stalwart_plan::Secret::new(&pair.private_pem)).unwrap();
    let ssh = KeySsh::new(Some(ring.clone()));
    let work = ssh.holding(&["store:web".into(), "/a/file".into(), "store:web".into()]).unwrap();
    assert_eq!(work.held.keys().collect::<Vec<_>>(), ["web"]);
    gate.close();
    work.held["web"].ready().unwrap();
    assert!(StoreSsh::device(ring, "web".to_string()).ready().is_err(), "work that begins now gets no key");
    assert!(ssh.holding(&["store:web".into()]).is_err());
    assert!(KeySsh::new(None).holding(&["/a/file".into()]).unwrap().held.is_empty());
}
