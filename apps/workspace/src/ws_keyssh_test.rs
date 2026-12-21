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
