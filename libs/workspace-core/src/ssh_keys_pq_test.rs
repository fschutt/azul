//! The hybrid key `ssh-mldsa44-ed25519`: made by the suite, laid out as OpenSSH 10.6 lays it out
//! (checked against OpenSSH's own regress test key), and the choice of the strongest type a server
//! takes.

use azul_crypto::{
    compat::ssh_mldsa44_ed25519_public,
    registry::{SUITE_COMPAT_SSH_ED25519, SUITE_COMPAT_SSH_MLDSA44_ED25519, SUITE_STRONG_1024},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};

use crate::{
    key_store::{KeyStore, MemoryKeyStore},
    ssh_keys::{blob_of_line, generate_as, generate_in_store_as, is_post_quantum, openssh_takes_hybrid, openssh_version, parse_private, strongest_for},
};

/// The length-prefixed strings of the OpenSSH key format, for the test's own reading.
fn strings(mut buf: &[u8], count: usize) -> Vec<&[u8]> {
    let mut out = Vec::new();
    for _ in 0..count {
        let length = u32::from_be_bytes(buf[..4].try_into().unwrap()) as usize;
        out.push(&buf[4..4 + length]);
        buf = &buf[4 + length..];
    }
    out
}

/// The public blob and the private section of an unencrypted OpenSSH key text.
fn sections(pem: &str) -> (Vec<u8>, Vec<u8>) {
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    let bytes = STANDARD.decode(body).unwrap();
    let rest = bytes.strip_prefix(b"openssh-key-v1\0".as_slice()).unwrap();
    let head = strings(rest, 3);
    assert_eq!(head[0], b"none");
    let skipped: usize = head.iter().map(|s| 4 + s.len()).sum::<usize>() + 4;
    let parts = strings(&rest[skipped..], 2);
    (parts[0].to_vec(), parts[1].to_vec())
}

#[test]
fn openssh_regress_key_has_the_public_key_our_role_makes_from_its_seeds() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/openssh_mldsa44_ed25519_1")).unwrap();
    let (blob, private) = sections(&text);
    // check, check, then: type, public key, the two seeds, comment
    let fields = strings(&private[8..], 4);
    assert_eq!(fields[0], b"ssh-mldsa44-ed25519");
    let seeds: [u8; 64] = fields[2].try_into().unwrap();
    assert_eq!(ssh_mldsa44_ed25519_public(&seeds), fields[1]);
    assert_eq!(strings(&blob, 2)[1], fields[1]);
}

#[test]
fn a_made_hybrid_key_is_laid_out_as_openssh_writes_it() {
    let pair = generate_as("azlin-workspace", SUITE_COMPAT_SSH_MLDSA44_ED25519).unwrap();
    assert!(pair.public_line.starts_with("ssh-mldsa44-ed25519 ") && pair.public_line.ends_with(" azlin-workspace"));
    let (blob, private) = sections(&pair.private_pem);
    assert_eq!(blob, blob_of_line(&pair.public_line).unwrap());
    assert_eq!(&private[..4], &private[4..8]);
    let fields = strings(&private[8..], 4);
    assert_eq!((fields[0], fields[1].len(), fields[2].len(), fields[3]), (b"ssh-mldsa44-ed25519".as_slice(), 1344, 64, b"azlin-workspace".as_slice()));
    assert_eq!(ssh_mldsa44_ed25519_public(&fields[2].try_into().unwrap()), fields[1]);
    assert_eq!(private.len() % 8, 0);
    let parsed = parse_private(&pair.private_pem).unwrap();
    assert_eq!(parsed.algorithm, "ssh-mldsa44-ed25519");
    assert_eq!(parsed.fingerprint.as_deref(), Some(pair.fingerprint.as_str()));
}

#[cfg(feature = "russh")]
#[test]
fn russh_reads_the_made_hybrid_key_as_the_same_key() {
    let pair = generate_as("azlin-workspace", SUITE_COMPAT_SSH_MLDSA44_ED25519).unwrap();
    let key = russh::keys::ssh_key::PrivateKey::from_openssh(&pair.private_pem).unwrap();
    assert_eq!(key.algorithm().as_str(), "ssh-mldsa44-ed25519");
    assert_eq!(key.public_key().to_openssh().unwrap(), pair.public_line);
}

#[test]
fn a_suite_that_is_no_ssh_key_type_is_refused() {
    let words = generate_as("x", SUITE_STRONG_1024).unwrap_err();
    assert_eq!(words.key, "azworkspace-ssh-key-type-unknown");
}

#[test]
fn the_store_keeps_the_hybrid_and_the_record_names_its_type() {
    let store = MemoryKeyStore::new();
    let key = generate_in_store_as(&store, "pq", SUITE_COMPAT_SSH_MLDSA44_ED25519).unwrap();
    assert_eq!(key.algorithm, "ssh-mldsa44-ed25519");
    assert!(key.generated && key.path.is_empty() && is_post_quantum(&key.algorithm));
    let kept = store.get(&key.store_name().unwrap()).unwrap().unwrap();
    assert!(kept.expose().starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
    assert!(!is_post_quantum("ssh-ed25519") && !is_post_quantum("ssh-rsa"));
}

#[test]
fn the_server_version_picks_the_strongest_type() {
    assert_eq!(openssh_version("OpenSSH_9.6p1 Ubuntu-3ubuntu13.5"), Some((9, 6)));
    assert_eq!(openssh_version("SSH-2.0-OpenSSH_10.6"), Some((10, 6)));
    assert_eq!(openssh_version("dropbear_2022.83"), None);
    for (version, takes) in [("OpenSSH_10.6p2", true), ("OpenSSH_10.10p1", true), ("OpenSSH_11.0", true), ("OpenSSH_10.5p1", false), ("OpenSSH_9.9p2", false), ("", false)] {
        assert_eq!(openssh_takes_hybrid(version), takes, "{version}");
    }
    assert_eq!(strongest_for("OpenSSH_10.6p1"), SUITE_COMPAT_SSH_MLDSA44_ED25519);
    assert_eq!(strongest_for("OpenSSH_8.9p1"), SUITE_COMPAT_SSH_ED25519);
}
