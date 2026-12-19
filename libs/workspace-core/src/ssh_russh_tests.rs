//! The SSH client of the phones, the parts that need no server: the key it takes, the exchanges it
//! offers, and the refusals that come before any connection. The connection itself (the key exchange,
//! the host key, the sign-in, a command, a copied file) is tested against a real server on the
//! loopback in `azlin-workspace-testbeds`.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use azul_storage::testing::TempDir;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use russh::keys::ssh_key::Algorithm;

use crate::{
    limits::Limits,
    policy::{is_strong, peer_rule},
    ssh::{SshTransport, Target},
    ssh_keys::{blob_of_line, generate},
    ssh_russh::{blob_algorithm, host_key_order, supported_kex, RusshSsh},
    stalwart_plan::Secret,
};

const NOW: u64 = 1_800_000_000;

fn made_key() -> (Secret, String, String) {
    let pair = generate("phone").unwrap();
    let body: String = pair.private_pem.lines().filter(|l| !l.starts_with("-----")).collect();
    (Secret::new(&pair.private_pem), pair.public_line, body)
}

fn target(dir: &TempDir, host: &str) -> Target {
    Target { host: host.to_string(), port: 1, user: "deploy".to_string(), key_path: PathBuf::new(), known_hosts: dir.path().join("known_hosts") }
}

#[test]
fn this_build_knows_the_mlkem_and_sntrup_exchanges_and_never_the_none_exchange() {
    let known = supported_kex();
    for name in ["mlkem768x25519-sha256", "sntrup761x25519-sha512", "sntrup761x25519-sha512@openssh.com", "curve25519-sha256"] {
        assert!(known.iter().any(|k| k == name), "{name} is not in {known:?}");
    }
    assert!(!known.iter().any(|k| k == "none"), "{known:?}");
}

#[test]
fn the_exchanges_offered_come_from_the_policy_and_only_strong_ones_without_a_rule() {
    let (key, _, _) = made_key();
    let ssh = RusshSsh::new(&key, None, NOW).unwrap();
    assert_eq!(ssh.kex.names.first().map(String::as_str), Some("mlkem768x25519-sha256"));
    assert!(!ssh.kex.names.is_empty() && ssh.kex.names.iter().all(|n| is_strong(n)), "{:?}", ssh.kex);
    assert!(!ssh.kex.then_default);
}

#[test]
fn a_rule_of_the_server_adds_its_exchange_after_the_strong_ones() {
    let (key, _, _) = made_key();
    let rule = peer_rule("203.0.113.7", &["curve25519-sha256".to_string()], "an old server", "the owner", NOW, &Limits::default()).unwrap();
    let ssh = RusshSsh::new(&key, Some(&rule), NOW).unwrap();
    assert_eq!(ssh.kex.names.last().map(String::as_str), Some("curve25519-sha256"));
    assert!(is_strong(&ssh.kex.names[0]), "{:?}", ssh.kex);
    // a rule that has run out adds nothing
    let later = NOW + 91 * 24 * 3600;
    let ssh = RusshSsh::new(&key, Some(&rule), later).unwrap();
    assert!(ssh.kex.names.iter().all(|n| is_strong(n)), "{:?}", ssh.kex);
}

/// A `ssh-mldsa44-ed25519` key as OpenSSH writes it: the test key of OpenSSH's
/// `regress/unittests/sshkey/testdata` (as the ssh-key crate ships it), not a key of anyone.
const MLDSA_PRIVATE: &str = include_str!("../testdata/openssh_mldsa44_ed25519_1");
const MLDSA_PUBLIC: &str = include_str!("../testdata/openssh_mldsa44_ed25519_1.pub");

#[test]
fn a_post_quantum_hybrid_key_of_openssh_is_taken_as_the_key_to_sign_in_with() {
    let ssh = RusshSsh::new(&Secret::new(MLDSA_PRIVATE), None, NOW).unwrap();
    let line = ssh.public_line();
    assert!(line.starts_with("ssh-mldsa44-ed25519 "), "{line:.40}");
    assert_eq!(blob_of_line(&line).unwrap(), blob_of_line(MLDSA_PUBLIC).unwrap());
    // the public half of the hybrid: ML-DSA-44 (1312 bytes) and Ed25519 (32), under its name
    assert_eq!(blob_of_line(&line).unwrap().len(), 4 + "ssh-mldsa44-ed25519".len() + 4 + 1344);
}

#[test]
fn the_client_asks_for_the_ed25519_host_key_first_unless_a_hybrid_key_is_pinned() {
    let blob = |name: &str, key_bytes: usize| {
        let mut blob = Vec::new();
        for part in [name.as_bytes(), &vec![7u8; key_bytes][..]] {
            blob.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
            blob.extend_from_slice(part);
        }
        blob
    };
    let (ed, hybrid) = (blob("ssh-ed25519", 32), blob("ssh-mldsa44-ed25519", 1344));
    assert_eq!(blob_algorithm(&hybrid), Some("ssh-mldsa44-ed25519"));
    assert_eq!(blob_algorithm(&[0, 0, 0, 9, b'x']), None, "a cut blob names nothing");
    let ed_first = vec![Algorithm::Ed25519, Algorithm::MlDsa44Ed25519];
    assert_eq!(host_key_order(None), ed_first, "reading a key: the Ed25519 key, or the hybrid when it is the only one");
    assert_eq!(host_key_order(Some(&[ed.clone()][..])), ed_first);
    assert_eq!(host_key_order(Some(&[ed, hybrid][..])), vec![Algorithm::MlDsa44Ed25519, Algorithm::Ed25519]);
}

#[test]
fn the_key_in_memory_is_the_key_the_app_made() {
    let (key, public_line, _) = made_key();
    let ssh = RusshSsh::new(&key, None, NOW).unwrap();
    let line = ssh.public_line();
    assert!(line.starts_with("ssh-ed25519 "), "{line}");
    assert_eq!(blob_of_line(&line).unwrap(), blob_of_line(&public_line).unwrap());
}

#[test]
fn a_key_that_cannot_be_used_is_refused_and_the_refusal_holds_no_key() {
    let (key, public_line, body) = made_key();
    // a made key cut in the middle, a public key, a legacy PEM, a passphrase key, an empty text
    let cut = format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", &body[..body.len() / 2]);
    let mut blob = Vec::new();
    for part in [&b"ssh-ed25519"[..], &[7u8; 32][..]] {
        blob.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
        blob.extend_from_slice(part);
    }
    let mut encrypted = b"openssh-key-v1\0".to_vec();
    for part in [&b"aes256-ctr"[..], &b"bcrypt"[..], &[1u8; 24][..]] {
        encrypted.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
        encrypted.extend_from_slice(part);
    }
    encrypted.extend_from_slice(&1u32.to_be_bytes());
    for part in [&blob[..], &[9u8; 128][..]] {
        encrypted.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
        encrypted.extend_from_slice(part);
    }
    let with_passphrase = format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n", STANDARD.encode(encrypted));
    let cases = [
        cut,
        public_line,
        "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAK\n-----END RSA PRIVATE KEY-----\n".to_string(),
        with_passphrase,
        "hello, this is not a key".to_string(),
        String::new(),
    ];
    for text in cases {
        let error = RusshSsh::new(&Secret::new(&text), None, NOW).unwrap_err();
        assert_eq!(error.key, "azworkspace-ssh-key-unusable", "{text:.40}");
        let shown = format!("{error:?}");
        assert!(!shown.contains(&body[..40]) && !shown.contains(&body[body.len() / 2..][..40]), "the refusal shows part of the key: {shown}");
    }
    drop(key);
}

#[test]
fn the_debug_text_of_the_transport_holds_the_public_half_and_never_the_key() {
    let (key, _, body) = made_key();
    let ssh = RusshSsh::new(&key, None, NOW).unwrap();
    let shown = format!("{ssh:?}");
    assert!(shown.contains("ssh-ed25519"), "{shown}");
    assert!(!shown.contains(&body[..40]) && !shown.contains(&body[body.len() - 60..body.len() - 20]), "{shown}");
}

#[test]
fn a_host_that_is_not_a_name_is_refused_before_any_connection() {
    let (key, _, _) = made_key();
    let ssh = RusshSsh::new(&key, None, NOW).unwrap();
    let dir = TempDir::new("russh-host-invalid");
    for host in ["-oProxyCommand=x", "a b", "", "host;rm"] {
        assert_eq!(ssh.scan_host_key(host, 22).unwrap_err().key, "azworkspace-ssh-host-invalid", "{host:?}");
        assert_eq!(ssh.run(&target(&dir, host), "true", Duration::from_secs(5)).unwrap_err().key, "azworkspace-ssh-host-invalid", "{host:?}");
    }
    let mut no_user = target(&dir, "127.0.0.1");
    no_user.user = "-x".to_string();
    assert_eq!(ssh.run(&no_user, "true", Duration::from_secs(5)).unwrap_err().key, "azworkspace-ssh-user-invalid");
}

#[test]
fn a_server_with_no_pinned_key_is_refused_without_any_connection() {
    let (key, _, _) = made_key();
    let ssh = RusshSsh::new(&key, None, NOW).unwrap();
    let dir = TempDir::new("russh-no-pin");
    let started = Instant::now();
    // port 1 of the loopback: a connection would be refused and say so; the refusal here is about the key
    let error = ssh.run(&target(&dir, "127.0.0.1"), "true", Duration::from_secs(5)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-host-key-changed");
    // a key pinned for another name does not count
    std::fs::write(dir.path().join("known_hosts"), "other.example ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIA3ZrQ4uTn0dBNwQ9mQ1FJ0o4l4m3m6YH2l0p8mXo7qN\n").unwrap();
    let error = ssh.run(&target(&dir, "127.0.0.1"), "true", Duration::from_secs(5)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-host-key-changed");
    let copied = ssh.copy_file(&target(&dir, "127.0.0.1"), &dir.path().join("known_hosts"), "/tmp/azlin-x", Duration::from_secs(5)).unwrap_err();
    assert_eq!(copied.key, "azworkspace-ssh-host-key-changed");
    assert!(started.elapsed() < Duration::from_secs(3), "the refusal waited for a network");
}

#[test]
fn a_copy_with_a_bad_remote_path_or_a_missing_file_is_refused_before_any_connection() {
    let (key, _, _) = made_key();
    let ssh = RusshSsh::new(&key, None, NOW).unwrap();
    let dir = TempDir::new("russh-copy-refusals");
    let local = dir.path().join("file");
    std::fs::write(&local, b"x").unwrap();
    for remote in ["relative/path", "/tmp/a b", "/tmp/../etc/passwd", "/tmp/$(id)", ""] {
        let error = ssh.copy_file(&target(&dir, "127.0.0.1"), &local, remote, Duration::from_secs(5)).unwrap_err();
        assert_eq!(error.key, "azworkspace-ssh-copy-failed", "{remote:?}");
    }
    let error = ssh.copy_file(&target(&dir, "127.0.0.1"), &dir.path().join("not-there"), "/tmp/azlin-x", Duration::from_secs(5)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-copy-failed");
}
