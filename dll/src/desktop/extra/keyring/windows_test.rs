//! These tests write into the Credential Manager of the user who runs them, under a service of their own, and take their entries away again.
//!
//! A sign-in over the network, such as one with ssh, has no Credential Manager. The tests end early there and print it, which `cargo test` shows
//! only with `-- --show-output`. They have looked at something only in a session at the screen.

use super::*;

const PLAIN: KeyringProtection = KeyringProtection::DeviceUnlocked;

/// `ERROR_NO_SUCH_LOGON_SESSION`: a sign-in over the network, such as one with ssh, has no Credential Manager.
const NO_CREDENTIAL_MANAGER: i32 = 1312;

/// The service of one test in this run.
fn service_of_test(name: &str) -> String {
    format!("azul-test-{}-{name}", std::process::id())
}

/// Whether this sign-in has a Credential Manager. Every other refusal is a fault.
fn has_credential_manager(service: &str) -> bool {
    match store(service, "probe", b"1", PLAIN, None) {
        Ok(()) => {
            let gone = delete(service, "probe").expect("removed");
            assert!(matches!(gone, Before::Gone), "{gone:?}");
            true
        }
        Err(why) => {
            assert_eq!(why.raw_os_error(), Some(NO_CREDENTIAL_MANAGER), "{why}");
            eprintln!("this sign-in has no Credential Manager: run the test from a session at the screen");
            false
        }
    }
}

#[test]
fn windows_s1175_the_system_finds_the_pieces_of_a_secret_by_their_name() {
    let service = service_of_test("pieces");
    if !has_credential_manager(&service) {
        return;
    }
    // a star in the name of a key stands for itself
    for key in ["long", "st*ar"] {
        let start = format!("{}{}", target_of(&service, key), parts::PART);
        store(&service, key, &[b'a'; 6000], PLAIN, None).expect("kept");
        let first = names_of(&start).expect("a list");
        assert_eq!(first.len(), 2, "{first:?}");
        store(&service, key, &[b'b'; 9000], PLAIN, None).expect("kept");
        let second = names_of(&start).expect("a list");
        assert!(second.len() == 3 && first.iter().all(|name| !second.contains(name)), "{first:?} {second:?}");
        assert_eq!(read(&service, key).expect("read").map(|record| record.blob), Some(vec![b'b'; 9000]));
        // a piece that no first entry names, as a program leaves it that ends too early
        write_entry(&format!("{start}1-1:1"), b"old", None).expect("written");
        let gone = delete(&service, key).expect("removed");
        assert!(matches!(gone, Before::Gone), "{gone:?}");
        assert_eq!(names_of(&target_of(&service, key)).expect("a list"), Vec::<String>::new());
        assert!(read(&service, key).expect("read").is_none());
    }
}

/// An app that stores and removes the same secret in one callback has both at work at once. Which comes last is open, but no half of a secret stays.
#[test]
fn windows_s1175_a_store_and_a_removal_at_once_leave_the_secret_whole_or_gone() {
    let service = service_of_test("at-once");
    if !has_credential_manager(&service) {
        return;
    }
    for round in 0..8 {
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| store(&service, "key", &[b'c'; 9000], PLAIN, None).expect("kept"));
                scope.spawn(|| delete(&service, "key").map(|gone| assert!(matches!(gone, Before::Gone), "{gone:?}")).expect("removed"));
            }
        });
        let left = read(&service, "key").expect("whole or gone").map(|record| record.blob);
        assert!(left.as_ref().is_none_or(|blob| *blob == vec![b'c'; 9000]), "round {round}");
    }
    let gone = delete(&service, "key").expect("removed");
    assert!(matches!(gone, Before::Gone), "{gone:?}");
    assert_eq!(names_of(&format!("{service}:")).expect("a list"), Vec::<String>::new());
}
