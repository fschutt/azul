//! The admin-token rotation of a node (WO-8, K2-12; ARCH28 RF25): one rotation at a time per node
//! and computer, and a pending token the keychain could not read is no "none". The pure decisions
//! (`after_post`, `resume`) are `keyrot_tests`'.

use std::sync::Arc;

use super::super::config::secret_name;
use super::super::keychain::tests::{Counting, LOCKED};
use super::super::out;
use super::*;

/// A run whose key store is `store`, its configuration in a folder of its own.
fn run_in(
    store: &Arc<Counting>,
    dir: &std::path::Path,
) -> (Arc<crate::ctx::Run>, crate::ctx::Entered) {
    crate::ctx::begin(super::super::keychain::tests::run_with(store, dir))
}

/// An `Ops` over a database nobody listens on: a step that reaches it fails at once.
fn ops() -> Ops {
    Ops {
        ctl: super::super::control::Ctl::with_token("libsql://127.0.0.1:1?tls=0", None, "trial"),
        env: "trial".into(),
        cfg: CtlConfig::default(),
        http: super::super::testing::http_client(),
        down_secs: azlin_proto::units::Secs::new(30),
        orders: Default::default(),
    }
}

fn a_node(name: &str) -> Signed<Node> {
    Signed::for_test(Node {
        id: 1,
        block_id: 1,
        slot: 1,
        name: name.into(),
        sign_pubkey: String::new(),
        mesh_id: String::new(),
        box_pubkey: String::new(),
        cluster_addr: String::new(),
        public_url: String::new(),
        desired_release: None,
        created_at: 0,
        ipv4: None,
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    })
}

/// `n1` with a current admin token and an unfinished rotation's pending one, in `store`.
fn n1_with_both_tokens(store: &Counting) -> (String, String) {
    use super::super::keychain::KeyStore;
    let (current, pending) = (current_name("trial", "n1"), next_name("trial", "n1"));
    store.set(&current, "the-current-token").unwrap();
    store.set(&pending, "the-pending-token").unwrap();
    (current, pending)
}

fn refused_by_the_lock(e: &anyhow::Error) -> bool {
    out::kind_of(e) == out::REFUSED && format!("{e:#}").contains("another azctl on this computer")
}

/// WO-8: while one run holds the rotation of `n1`, the rotation of `n1`, the renewal of its
/// expired token and the rotation a poll starts are each refused at once - before anything is
/// read, minted or written - and the pending token stays what it was. Another node, and another
/// environment's node of the same name, are not held.
#[test]
fn wo_8_a_second_rotation_of_one_node_is_refused_while_the_first_runs() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = run_in(&store, dir.path());
    let (_, pending) = n1_with_both_tokens(&store);
    let writes = store.writes();
    let ops = ops();
    let n1 = a_node("n1");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let first = rotation_lock("trial", "n1").expect("the first run takes it");
    rt.block_on(async {
        let e = rotate_one(&ops, "trial", &n1).await.expect_err("held");
        assert!(refused_by_the_lock(&e), "{e:#}");
        let e = renew_expired(&ops, &n1).await.expect_err("held");
        assert!(refused_by_the_lock(&e), "{e:#}");
        let e = renew_due(&ops, &n1).await.expect_err("held");
        assert!(refused_by_the_lock(&e), "{e:#}");
    });
    assert_eq!(store.writes(), writes, "nothing written beside a held lock");
    assert_eq!(store.held(&pending).as_deref(), Some("the-pending-token"));
    // other nodes and other environments are other locks
    drop(rotation_lock("trial", "n2").expect("another node"));
    drop(rotation_lock("live", "n1").expect("another environment"));
    // and when the first run is done, the rotation is no longer held: it goes on to the
    // unfinished rotation's question (which token does the node take?), here unanswered
    drop(first);
    rt.block_on(async {
        let e = rotate_one(&ops, "trial", &n1).await.expect_err("no node");
        assert!(!refused_by_the_lock(&e), "{e:#}");
        assert!(format!("{e:#}").contains("takes neither"), "{e:#}");
    });
    // the lock is free again after that run, however it ended
    drop(rotation_lock("trial", "n1").expect("free after the run"));
}

/// WO-8 / the key-loss class: a pending token the keychain could not read is no "none". Before,
/// the rotation went on as if there were none, minted a token and kept it over the stored one -
/// the token the node may already take - and the node was reachable by neither.
#[test]
fn wo_8_a_pending_admin_token_that_did_not_read_is_not_none() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = run_in(&store, dir.path());
    let (_, pending) = n1_with_both_tokens(&store);
    let ops = ops();
    let n1 = a_node("n1");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    store.lock_up_item(Some(&pending));
    let writes = store.writes();
    // the read says why; the display's folding read says none
    let e = pending_token_read("trial", "n1").expect_err("not read");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(pending_token("trial", "n1"), None);
    rt.block_on(async {
        let e = rotate_one(&ops, "trial", &n1).await.expect_err("not read");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        assert!(!refused_by_the_lock(&e), "{e:#}");
        let e = renew_expired(&ops, &n1).await.expect_err("not read");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    });
    assert_eq!(
        store.writes(),
        writes,
        "no token was made over the unread one"
    );
    assert_eq!(store.held(&pending).as_deref(), Some("the-pending-token"));
    // read again, it is what it was; and an item that is not there is the one "none"
    store.lock_up_item(None);
    assert_eq!(
        pending_token_read("trial", "n1").unwrap().as_deref(),
        Some("the-pending-token")
    );
    super::super::keychain::delete(&pending).unwrap();
    assert_eq!(pending_token_read("trial", "n1").unwrap(), None);
    assert_eq!(pending_token("trial", "n1"), None);
    // the secret's name is the one the keychain keeps it under
    assert_eq!(pending, secret_name("trial", "node/n1/admin-token-next"));
}

/// ARCH29 C4 (W4b): a pending token is written and removed after a strict read of its entry. A
/// keychain that cannot read the entry keeps what it holds (the blind `set` wrote over it and the
/// blind delete removed it, whatever the keychain said); a read that works writes or removes.
#[test]
fn arch29_c4_set_pending_writes_and_removes_only_after_reading_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = run_in(&store, dir.path());
    let (_, pending) = n1_with_both_tokens(&store);
    store.lock_up_item(Some(&pending));
    let writes = store.writes();
    let e = set_pending("trial", "n1", Some("a-new-token")).expect_err("not read");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    let e = set_pending("trial", "n1", None).expect_err("not read");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(store.held(&pending).as_deref(), Some("the-pending-token"));
    assert_eq!(store.writes(), writes, "nothing was written or removed");
    store.lock_up_item(None);
    set_pending("trial", "n1", Some("a-new-token")).unwrap();
    assert_eq!(store.held(&pending).as_deref(), Some("a-new-token"));
    set_pending("trial", "n1", None).unwrap();
    assert_eq!(store.held(&pending), None);
    // none pending: nothing to remove, nothing written
    let writes = store.writes();
    set_pending("trial", "n1", None).unwrap();
    assert_eq!(store.writes(), writes);
}

/// X-DELTA-OPS-CMD-24: the operator's copy of a node's node.toml that exists and cannot be read (a
/// root-owned copy a `sudo azctl node provision` left, here a folder in its place) was "nothing to
/// do", so the copy kept the old admin-token hash and a later `node move` wrote the stale one
/// back. Only a copy that is not there is "no copy": the error says it could not be read, a copy
/// that reads is updated, and none at all is nothing to do.
#[test]
fn x_delta_ops_cmd_24_an_unreadable_copy_of_a_nodes_toml_is_an_error_not_no_copy() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = run_in(&store, dir.path());
    let nodes = super::super::config::config_dir().join("nodes");
    std::fs::create_dir_all(&nodes).unwrap();
    // no copy: nothing to do
    copy_set("n1", "admin_token_sha256", toml::Value::String("aa".into())).expect("no copy");
    // a copy that reads is updated
    // a node.toml as a node has it (the rewrite must still parse as one: `node_toml::set_key`)
    std::fs::write(
        nodes.join("n2.toml"),
        "node_id = 2\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"t\"\n",
    )
    .unwrap();
    copy_set("n2", "admin_token_sha256", toml::Value::String("bb".into())).expect("a copy");
    let text = std::fs::read_to_string(nodes.join("n2.toml")).unwrap();
    assert!(
        text.contains("admin_token_sha256") && text.contains("bb"),
        "{text}"
    );
    // a folder where the copy should be: it exists and does not read
    std::fs::create_dir(nodes.join("n3.toml")).unwrap();
    let e = copy_set("n3", "admin_token_sha256", toml::Value::String("cc".into()))
        .expect_err("a copy that cannot be read is not no copy");
    let said = format!("{e:#}");
    assert!(
        said.contains("cannot be read") && said.contains("n3"),
        "{said}"
    );
    // the same for the other writer of the copy (`firewall`/`vswitch` settings)
    let e = super::super::netops::copy_key("n3", "vswitch", None)
        .expect_err("the same copy through the same reader");
    assert!(format!("{e:#}").contains("cannot be read"), "{e:#}");
}
