use super::super::bed::{print, BEN, CLARA};
use super::*;

#[test]
fn a_line_of_sshd_says_which_key_it_was() {
    let line = |rest: &str| accepted(&format!("Accepted {rest}"));
    let key = print(CLARA);
    assert_eq!(line(&format!("publickey for clara from 192.0.2.7 port 50412 ssh2: ED25519 {}", key.as_str())), Some(By::Key(key.clone())));
    // the name of a certificate says what its owner wanted, for example the fingerprint of somebody else's key
    let certificate = |name: &str| format!("publickey for clara from 192.0.2.7 port 50412 ssh2: ED25519-CERT {} ID {name} (serial 0) CA ED25519 SHA256:x", key.as_str());
    for name in ["clara", &format!("x ssh2: ED25519 {}", print(BEN).as_str())] {
        assert_eq!(line(&certificate(name)), Some(By::NotKnown), "{name}");
    }
    assert_eq!(line("password for clara from 192.0.2.7 port 50412 ssh2"), Some(By::NoKey));
    assert_eq!(line("keyboard-interactive/pam for clara from 192.0.2.7 port 50412 ssh2"), Some(By::NoKey));
    // a key, and nobody knows which
    assert_eq!(line("publickey for clara from 192.0.2.7 port 50412 ssh2"), Some(By::NotKnown));
    assert_eq!(accepted("Failed publickey for clara from 192.0.2.7 port 50412 ssh2: ED25519 SHA256:x"), None);
}

#[test]
fn the_process_that_listens_is_no_connection() {
    for title in ["sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups", "/usr/sbin/sshd -D", "sshd: [accepted]", "sshd-session: [accepted]", ""] {
        assert!(!is_connection(title), "{title}");
    }
    for title in ["sshd: clara [priv]", "sshd: root@pts/0", "sshd: root", "sshd-session: clara [priv]"] {
        assert!(is_connection(title), "{title}");
    }
}
