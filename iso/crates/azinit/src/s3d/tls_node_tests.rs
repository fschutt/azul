//! The node's own key, its CSR and its names: made once on the data disk, a CSR for exactly the
//! names the signed rows give it, published again only when something changed.

use super::*;
use azlin_proto::control::{Block, ControlSnapshot, Node as NodeRow};
use rcgen::PublicKeyData;

fn me(name: &str, block_id: i64) -> NodeRow {
    NodeRow {
        id: 1,
        block_id,
        slot: 0,
        name: name.into(),
        sign_pubkey: String::new(),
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
    // a file that holds no P-256 key: a new key (the old one is useless anyway)
    std::fs::write(&path, "not a key").unwrap();
    let (c, made) = load_or_make_key(&path).unwrap();
    assert!(made);
    assert_ne!(c, a);
}

#[test]
fn the_csr_carries_the_nodes_key_and_exactly_its_names() {
    let dir = tempfile::tempdir().unwrap();
    let (key, _) = load_or_make_key(&key_path(dir.path())).unwrap();
    let names = vec!["n1.s3.test".to_string(), "b1.s3.test".to_string()];
    let csr = Csr::from_pem(&csr_for(&key, &names).unwrap()).unwrap();
    assert_eq!(csr.names, names);
    assert!(csr.check(&names).is_ok(), "what the token server checks");
    let kp =
        rcgen::KeyPair::from_pkcs8_pem_and_sign_algo(&key, &rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    assert_eq!(csr.p256.as_deref(), Some(kp.der_bytes()));
    assert!(csr_for("not a key", &names).is_err());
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
    assert!(fetch_due(None, true, 1_000), "the first poll");
    assert!(
        fetch_due(Some(1_000), false, 1_010),
        "no own certificate yet: every poll"
    );
    assert!(!fetch_due(Some(1_000), true, 1_000 + fetch_every() - 1));
    assert!(fetch_due(Some(1_000), true, 1_000 + fetch_every()));
}

/// CHAOSBLOCK28 tls-renewal: a dev node looks for its renewed certificate well within the minute
/// the chaos run waits for it to be served (it looked every 5 minutes); a release build every 5.
#[test]
fn a_dev_node_looks_for_its_renewed_certificate_within_the_chaos_runs_minute() {
    if cfg!(feature = "dev") {
        assert!(fetch_every() <= 15, "{}", fetch_every());
        assert!(fetch_due(Some(1_000), true, 1_015));
    } else {
        assert_eq!(fetch_every(), FETCH_SECS.to_i64());
    }
}
