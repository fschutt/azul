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

/// A keychain that was open locks itself later: an old answer is asked for again, and a run of calls is one question.
#[test]
fn an_answer_about_the_keychain_holds_for_a_while() {
    for (holds, asked) in [(Duration::from_secs(3600), 1), (Duration::ZERO, 4)] {
        let count = std::sync::atomic::AtomicUsize::new(0);
        let open = Remembered::new(holds, |_: &str| count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) % 2 == 0);
        let answers: Vec<bool> = (0..4).map(|_| open.get("mesh/node/ab12")).collect();
        assert_eq!(answers, if asked == 1 { [true; 4] } else { [true, false, true, false] });
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), asked);
    }
}

/// An entry is found wherever it was made, and "not there" is said only when both say it.
#[test]
fn an_entry_is_found_in_the_own_keychain_or_through_the_tool() {
    use azul_storage::keyring::{GatedKeyring, KeyringGate, MemoryKeyring};
    struct Refuses;
    impl KeyringStore for Refuses {
        fn get(&self, _: &str) -> Result<Option<String>, KeyringError> {
            Err(KeyringError::Denied)
        }
        fn set(&self, _: &str, _: &str) -> Result<(), KeyringError> {
            Err(KeyringError::Denied)
        }
        fn delete(&self, _: &str) -> Result<(), KeyringError> {
            Err(KeyringError::Denied)
        }
        fn protection(&self) -> Protection {
            Protection::Os
        }
    }
    let with = |name: &str| {
        let ring = MemoryKeyring::new();
        ring.set(name, name).unwrap();
        Arc::new(ring) as Arc<dyn KeyringStore>
    };
    let both = OwnThenTool { own: with("own"), tool: with("tool") };
    assert_eq!(both.get("own").unwrap().as_deref(), Some("own"));
    assert_eq!(both.get("tool").unwrap().as_deref(), Some("tool"));
    assert_eq!(both.get("none"), Ok(None));
    both.set("new", "x").unwrap();
    assert_eq!((both.own.get("new").unwrap().as_deref(), both.tool.get("new")), (Some("x"), Ok(None)));
    // an entry of the tool is refused to the program itself
    assert_eq!(OwnThenTool { own: Arc::new(Refuses), tool: with("tool") }.get("tool").unwrap().as_deref(), Some("tool"));
    assert_eq!(OwnThenTool { own: Arc::new(Refuses), tool: with("tool") }.get("none"), Err(KeyringError::Denied));
    assert_eq!(OwnThenTool { own: with("own"), tool: Arc::new(Refuses) }.get("none"), Err(KeyringError::Denied));
    // a gate that nobody opened yet keeps the tool shut as well
    let closed = OwnThenTool { own: Arc::new(GatedKeyring::new(MemoryKeyring::new(), KeyringGate::closed())), tool: with("tool") };
    assert_eq!(closed.get("tool"), Err(KeyringError::Deferred));
}

/// A real entry of a service of its own in the login keychain of this Mac, quietly: written, read, replaced and removed. It is ignored
/// because it needs a session with an open login keychain.
#[cfg(target_os = "macos")]
#[test]
#[cfg_attr(not(feature = "real-keychain"), ignore = "writes one entry of its own service into the login keychain")]
fn an_entry_goes_into_the_login_keychain_and_comes_back() {
    let keychain = LoginKeychain::new("io.azlin.azci-test");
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

/// The same through Apple's tool, with the real one.
#[cfg(target_os = "macos")]
#[test]
#[cfg_attr(not(feature = "real-keychain"), ignore = "writes one entry of its own service into the login keychain")]
fn an_entry_goes_through_the_tool_and_comes_back() {
    let tool = SecurityTool::new("io.azlin.azci-test", Arc::new(|key: &str| is_open("io.azlin.azci-test", key)));
    let key = format!("test/{}", std::process::id());
    assert_eq!(tool.get(&key), Ok(None));
    for secret in ["azci-test 1\nkey=00ff\n", "plain"] {
        tool.set(&key, secret).unwrap();
        assert_eq!(tool.get(&key), Ok(Some(secret.to_string())));
    }
    tool.delete(&key).unwrap();
    assert_eq!(tool.get(&key), Ok(None));
}
