//! The node's own key, its CSR and its names: made once on the data disk, a CSR for exactly the
//! names the signed rows give it, published again only when something changed.

use super::*;
use crate::s3d::{BuildKind, Intervals};
use azlin_proto::control::{Block, ControlSnapshot, Node as NodeRow};
use rcgen::PublicKeyData;

fn me(name: &str, block_id: i64) -> NodeRow {
    NodeRow {
        id: 1,
        block_id,
        slot: 0,
        name: name.into(),
        sign_pubkey: String::new(),
        mesh_id: String::new(),
        box_pubkey: String::new(),
        cluster_addr: String::new(),
        public_url: format!("https://{name}.s3.test"),
        desired_release: None,
        created_at: 0,
        ipv4: None,
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    }
}

#[test]
fn the_key_is_made_once_on_the_data_disk_kept_and_never_readable_by_others() {
    let dir = tempfile::tempdir().unwrap();
    let path = key_path(dir.path());
    assert!(path.ends_with("tls/node-key.pem"));
    let (a, made) = load_or_make_key(&path).unwrap();
    assert!(made);
    let (b, made) = load_or_make_key(&path).unwrap();
    assert!(!made, "the second boot reads it");
    assert_eq!(a, b);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    // a file that holds no key: a new key (the old one is useless anyway)
    std::fs::write(&path, "not a key").unwrap();
    let (c, made) = load_or_make_key(&path).unwrap();
    assert!(made);
    assert_ne!(c, a);
}

#[test]
fn the_csr_carries_the_nodes_key_and_exactly_its_names() {
    let dir = tempfile::tempdir().unwrap();
    let (keys, _) = load_or_make_key(&key_path(dir.path())).unwrap();
    let names = vec!["n1.s3.test".to_string(), "b1.s3.test".to_string()];
    let csr = Csr::from_pem(&csr_for(&keys.key, &names).unwrap()).unwrap();
    assert_eq!(csr.names, names);
    assert!(csr.check(&names).is_ok(), "what the token server checks");
    let kp =
        rcgen::KeyPair::from_pkcs8_pem_and_sign_algo(&keys.key, &rcgen::PKCS_ECDSA_P384_SHA384)
            .unwrap();
    assert_eq!(csr.p384.as_deref(), Some(kp.der_bytes()));
    assert!(csr.p256.is_none());
    assert!(csr_for("not a key", &names).is_err());
}

/// A node from before 2026-12-22 holds a P-256 key and serves its certificate: it asks with a new
/// P-384 key at once, goes on serving the old certificate until the new one is there, and only
/// then drops the old key. A restart in between changes neither key.
#[test]
fn a_node_with_a_p256_key_serves_its_certificate_until_the_p384_one_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let path = key_path(dir.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let old = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
        .unwrap()
        .serialize_pem();
    std::fs::write(&path, &old).unwrap();
    let names = vec!["n1.s3.test".to_string()];
    let sha = |pem: &str| {
        Csr::from_pem(&csr_for(pem, &names).unwrap())
            .unwrap()
            .key_sha256()
    };
    let (keys, made) = load_or_make_key(&path).unwrap();
    assert!(made, "the P-384 key is new");
    let before = keys.before.clone().unwrap();
    assert_eq!(sha(&before), sha(&old), "the old key is kept");
    assert_ne!(sha(&keys.key), sha(&old));
    let (again, made) = load_or_make_key(&path).unwrap();
    assert!(!made, "a restart makes no third key");
    assert_eq!(again, keys);
    // which key a certificate row belongs to
    assert_eq!(key_of_row(&keys, &names, &sha(&old)), Some(before.as_str()));
    assert_eq!(
        key_of_row(&keys, &names, &sha(&keys.key)),
        Some(keys.key.as_str())
    );
    let stranger = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384)
        .unwrap()
        .serialize_pem();
    assert_eq!(key_of_row(&keys, &names, &sha(&stranger)), None);
    // the new certificate is served: the old key leaves the disk
    let kept = forget_before(&path, &keys).unwrap();
    assert_eq!(kept.before, None);
    let (after, made) = load_or_make_key(&path).unwrap();
    assert!(!made);
    assert_eq!(after, kept);
    assert_eq!(after.key, keys.key);
}

#[test]
fn the_names_follow_the_signed_tls_domains_and_the_nodes_rows() {
    let n1 = me("n1", 1);
    let mut snap = ControlSnapshot::default();
    assert!(
        names_from(&snap, Some(&n1)).is_empty(),
        "no tls_domains: no request, the shared certificate serves"
    );
    snap.node_config
        .insert("tls_domains".into(), "s3.test, failover.test".into());
    assert_eq!(
        names_from(&snap, Some(&n1)),
        vec!["n1.s3.test", "n1.failover.test"]
    );
    snap.block = Some(Block {
        id: 1,
        name: "b1".into(),
        endpoint: "https://b1.s3.test".into(),
        box_pubkey: String::new(),
        k: 4,
        m: 2,
        backend: "local".into(),
        created_at: 0,
    });
    assert_eq!(
        names_from(&snap, Some(&n1)),
        vec![
            "n1.s3.test",
            "b1.s3.test",
            "n1.failover.test",
            "b1.failover.test"
        ]
    );
    assert_eq!(
        names_from(&snap, Some(&me("n1", 2))),
        vec!["n1.s3.test", "n1.failover.test"],
        "another block's row names no block of this node"
    );
    assert!(names_from(&snap, None).is_empty(), "before its own row");
}

#[test]
fn a_request_is_written_again_only_for_a_new_key_new_names_or_after_a_day() {
    let names = vec!["n1.s3.test".to_string()];
    let p = Published {
        key_sha256: "aa".into(),
        names: names.clone(),
        at: 1_000,
    };
    assert!(needs_publish(None, "aa", &names, 1_000));
    assert!(!needs_publish(Some(&p), "aa", &names, 1_000 + 3_600));
    assert!(needs_publish(Some(&p), "bb", &names, 1_001), "a new key");
    assert!(
        needs_publish(Some(&p), "aa", &["n1.other.test".to_string()], 1_001),
        "new names"
    );
    assert!(
        needs_publish(Some(&p), "aa", &names, 1_000 + REPUBLISH_SECS.to_i64()),
        "a row deleted in Turso comes back within a day"
    );
}

#[test]
fn the_certificate_is_looked_for_every_poll_while_the_node_waits_and_then_every_five_minutes() {
    let every = fetch_every(&Intervals::of(BuildKind::Release));
    assert_eq!(every, 300);
    assert!(fetch_due(every, None, true, 1_000), "the first poll");
    assert!(
        fetch_due(every, Some(1_000), false, 1_010),
        "no own certificate yet: every poll"
    );
    assert!(!fetch_due(every, Some(1_000), true, 1_000 + every - 1));
    assert!(fetch_due(every, Some(1_000), true, 1_000 + every));
}

/// CHAOSBLOCK28 tls-renewal: a dev node looks for its renewed certificate well within the minute
/// the chaos run waits for it to be served (it looked every 5 minutes).
#[test]
fn a_dev_node_looks_for_its_renewed_certificate_within_the_chaos_runs_minute() {
    let every = fetch_every(&Intervals::of(BuildKind::Dev));
    assert!(every <= 15, "{every}");
    assert!(fetch_due(every, Some(1_000), true, 1_015));
}
