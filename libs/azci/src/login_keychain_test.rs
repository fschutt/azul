use super::*;

/// "Not there" is said for one answer only. Any other answer that was taken for it would make a second key.
#[test]
fn only_one_answer_of_the_system_says_that_there_is_no_entry() {
    assert_eq!(meaning(-25300), None);
    for status in REFUSED {
        assert_eq!(meaning(status), Some(KeyringError::Denied), "{status}");
    }
    for status in NO_KEYCHAIN {
        assert_eq!(meaning(status), Some(KeyringError::Unavailable), "{status}");
    }
    for status in [0, -50, -67671, -34018, 1] {
        assert!(matches!(meaning(status), Some(KeyringError::Failed(why)) if why.contains(&status.to_string())), "{status}");
    }
}

/// A real entry of a service of its own in the login keychain of this Mac, quietly: written, read, replaced and removed. It is ignored
/// because it needs a session with an open login keychain.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "writes one entry of its own service into the login keychain"]
fn an_entry_goes_into_the_login_keychain_and_comes_back() {
    let keychain = LoginKeychain::new("io.azlin.azci-test", true);
    let key = format!("test/{}", std::process::id());
    assert_eq!(keychain.get(&key), Ok(None));
    for secret in ["one", "two"] {
        keychain.set(&key, secret).unwrap();
        assert_eq!(keychain.get(&key), Ok(Some(secret.to_string())));
    }
    keychain.delete(&key).unwrap();
    assert_eq!(keychain.get(&key), Ok(None));
    keychain.delete(&key).unwrap();
}
