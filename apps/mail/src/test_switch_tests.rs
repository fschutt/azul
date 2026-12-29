//! The test switches of AzMail (RF38; LANE-AZ-3): the password to sign in with and the certificate to
//! trust come from the environment of a headless run in a TEST build only (`--features
//! test-hooks`). A shipped AzMail takes neither - the certificate in particular would make the
//! IMAP connection of a user's mail accept a stranger's server.

use crate::{args::MailArgs, dns_servers_of, picture_reach_in, test_ca, test_ca_in, test_secret, test_secret_in};

/// The environment `pairs` describe.
fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
    move |name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| (*value).to_string())
    }
}

/// A headless run with the password and the certificate of a test stack.
const HEADLESS_STACK: &[(&str, &str)] = &[
    ("AZ_BACKEND", "headless"),
    ("AZMAIL_TEST_PASSWORD", "pw-of-the-test-server"),
    ("AZMAIL_TEST_CA", "/tmp/a-stack/ca.pem"),
];

/// A TEST build takes both from a headless run.
#[test]
fn a_test_build_takes_the_password_and_the_certificate_of_a_headless_run() {
    let var = env(HEADLESS_STACK);
    assert_eq!(
        test_secret_in(true, &var).map(|s| s.expose().to_string()),
        Some(String::from("pw-of-the-test-server"))
    );
    assert_eq!(
        test_ca_in(true, &var),
        Some(std::path::PathBuf::from("/tmp/a-stack/ca.pem"))
    );
}

/// LANE-AZ-3: a SHIPPED build takes neither, whatever its environment holds - it used to take
/// both for `AZ_BACKEND=headless` in every build.
#[test]
fn a_shipped_build_takes_no_password_and_no_certificate_from_its_environment() {
    let var = env(HEADLESS_STACK);
    assert!(test_secret_in(false, &var).is_none());
    assert!(test_ca_in(false, &var).is_none());
}

/// A shipped build does not so much as ask for the password variable.
#[test]
fn a_shipped_build_does_not_read_the_variables() {
    let asked = std::cell::RefCell::new(Vec::new());
    let var = |name: &str| {
        asked.borrow_mut().push(name.to_string());
        Some(String::from("headless"))
    };
    assert!(test_secret_in(false, &var).is_none());
    assert!(test_ca_in(false, &var).is_none());
    assert!(asked.borrow().is_empty(), "read: {:?}", asked.borrow());
}

/// A test build still needs the HEADLESS backend: the password of a windowed run is the user's
/// own (the keyring's), and a blank certificate path is none.
#[test]
fn a_test_build_needs_the_headless_backend_and_a_real_path() {
    const WINDOWED: &[(&str, &str)] = &[
        ("AZ_BACKEND", "metal"),
        ("AZMAIL_TEST_PASSWORD", "pw"),
        ("AZMAIL_TEST_CA", "/tmp/ca.pem"),
    ];
    let windowed = env(WINDOWED);
    assert!(test_secret_in(true, &windowed).is_none());
    assert!(test_ca_in(true, &windowed).is_none());

    const NO_BACKEND: &[(&str, &str)] = &[
        ("AZMAIL_TEST_PASSWORD", "pw"),
        ("AZMAIL_TEST_CA", "/tmp/ca.pem"),
    ];
    let none = env(NO_BACKEND);
    assert!(test_secret_in(true, &none).is_none());
    assert!(test_ca_in(true, &none).is_none());

    const BLANK: &[(&str, &str)] = &[
        ("AZ_BACKEND", "headless"),
        ("AZMAIL_TEST_PASSWORD", ""),
        ("AZMAIL_TEST_CA", "  "),
    ];
    let blank = env(BLANK);
    assert!(
        test_secret_in(true, &blank).is_none(),
        "an empty password is none"
    );
    assert!(test_ca_in(true, &blank).is_none(), "a blank path is none");
}

/// The entry points of a build without the test hooks, with the variables really set in the
/// process: the process's own password and certificate are none.
#[cfg(not(feature = "test-hooks"))]
#[test]
fn this_shipped_process_takes_nothing_from_its_environment() {
    std::env::set_var("AZ_BACKEND", "headless");
    std::env::set_var("AZMAIL_TEST_PASSWORD", "pw-of-the-test-server");
    std::env::set_var("AZMAIL_TEST_CA", "/tmp/a-stack/ca.pem");
    let (secret, ca) = (test_secret(), test_ca());
    std::env::remove_var("AZMAIL_TEST_CA");
    std::env::remove_var("AZMAIL_TEST_PASSWORD");
    std::env::remove_var("AZ_BACKEND");
    assert!(
        secret.is_none(),
        "a shipped AzMail signed in with a variable"
    );
    assert!(
        ca.is_none(),
        "a shipped AzMail trusted a certificate a variable named"
    );
}

/// The sender of a mail names `http://127.0.0.1/` or the router's address as a picture: a shipped AzMail asks neither, whatever its
/// environment holds.
#[test]
fn a_mail_takes_no_picture_from_the_home_network() {
    use azul::http::HttpReach;
    assert_eq!(picture_reach_in(false, &env(HEADLESS_STACK)), HttpReach::PublicInternet);
    assert_eq!(picture_reach_in(true, &env(&[])), HttpReach::PublicInternet);
    assert_eq!(picture_reach_in(true, &env(HEADLESS_STACK)), HttpReach::Anywhere);
}

/// Which name servers say whether a mail is signed is typed by a person: a variable, which another program or a shell profile can
/// set, does not name them.
#[test]
fn the_name_servers_come_from_the_switch_and_not_from_a_variable() {
    std::env::set_var("AZMAIL_DNS_SERVERS", "203.0.113.9");
    let plain = dns_servers_of(&MailArgs::default());
    std::env::remove_var("AZMAIL_DNS_SERVERS");
    assert_eq!(plain, None);
    let typed = MailArgs { dns_servers: Some(String::from("192.168.1.1")), ..MailArgs::default() };
    assert_eq!(dns_servers_of(&typed).as_deref(), Some("192.168.1.1"));
    let blank = MailArgs { dns_servers: Some(String::from("  ")), ..MailArgs::default() };
    assert_eq!(dns_servers_of(&blank), None);
}

/// X-TESTFIX-AZUL2-4: the keyring AzMail's tests reach - `azlin_keyring`, the one place - is a map
/// of this process and NOT the system keychain. The test binary links a libazul built without its
/// own `test-hooks`, which ignores `AZ_KEYRING=memory`: a test that reaches the keyring there
/// writes (and reads) the owner's real login keychain. The assertion is on the keyring object's
/// own word, made before any entry is touched.
#[test]
fn the_keyring_a_test_build_reaches_is_a_map_of_this_process_and_never_the_system_keychain() {
    use azul_storage::keyring::{Asking, KeyringGate, KeyringStore, Protection};
    use azul_storage_azul::azul_keyring::azlin_keyring;
    // A gate that is open: only the object's own word is asked, and no entry is touched.
    let gate = KeyringGate::opened_for("a test of the keyring's protection");
    for asking in [Asking::User, Asking::Never] {
        assert_eq!(
            azlin_keyring(&gate, asking).protection(),
            Protection::Memory,
            "azlin_keyring({asking:?}) is the SYSTEM keyring in this test build: a test that \
             reaches it writes the owner's real keychain. azul-storage's cargo feature \
             `memory-keyring` belongs in this crate's [dev-dependencies]"
        );
    }
}
