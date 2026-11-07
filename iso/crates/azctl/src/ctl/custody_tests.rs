//! Key custody in `control.rs`: a secret is made only where the keychain says it is not there, a
//! read that failed is no answer, and what a run keeps is never written over (round 30,
//! X-DELTA-OPS-CMD-6, X-AR3-N4b, C1-2, C1-3, C1-8). The keychain is the `Counting` double, which
//! fails the reads of one entry on demand; the database is the stand-in, which fails one request on
//! demand.

use std::sync::Arc;

use azlin_proto::args;
use azlin_proto::keys::{BoxKey, Seed};
use azlin_proto::master::MasterKey;
use azlin_proto::node_toml::{Dev, Ports};

use super::super::config::secret_name;
use super::super::faulty_db_tests::{fail_from, fail_once, with_faulty_db_keys, Fail};
use super::super::keychain::tests::{Counting, LOCKED};
use super::super::keychain::{KeyStore, Keyring};
use super::*;

fn master() -> MasterKey {
    MasterKey::new(0, [3; 32])
}

/// `f` with a stand-in database that fails requests as `fail` says, the token master in the
/// environment, and the key store `store` for every other secret.
fn with_keys_db<F, Fut>(fail: Fail, f: F)
where
    F: FnOnce(Ctl, Arc<Counting>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let store = Arc::new(Counting::default());
    let keys = Arc::new(Keyring::new(store.clone()));
    let dir = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    let held = store.clone();
    with_faulty_db_keys(dir.path(), "trial", &vars, fail, Some(keys), move |ctl| {
        f(ctl, held)
    });
}

/// The error of a run that must have failed (`BoxKey` is no `Debug`, so `expect_err` is out).
fn failed<T>(r: anyhow::Result<T>, what: &str) -> anyhow::Error {
    match r {
        Ok(_) => panic!("{what}"),
        Err(e) => e,
    }
}

fn never() -> Fail {
    fail_from("a statement that is never sent", 0)
}

async fn count(ctl: &Ctl, table: &str) -> i64 {
    ctl.client
        .query(&format!("select count(*) as n from {table}"), vec![])
        .await
        .unwrap()
        .first()
        .map(|r| r.i64("n"))
        .unwrap()
}

/// `node add` of `n1` into slot 0 of `block`, as the node tests of rf5 call it.
async fn add_n1(ctl: &Ctl, block: &Block, key: &BoxKey) -> anyhow::Result<(Node, NodeToml)> {
    ctl.node_add(
        block,
        key,
        0,
        "n1",
        "10.0.0.1:7000",
        "http://n1.test",
        None,
        None,
        Some("a token".into()),
        Ports::default(),
        Vec::new(),
        None,
        Dev::default(),
    )
    .await
}

/// The row a `node add` that stopped after its row left: its seed kept, its row in.
async fn stopped_node_add(ctl: &Ctl, store: &Counting, block: &Block) -> Seed {
    let seed = Seed::generate();
    let (sign_pub, box_pub) = seed.public_keys();
    store
        .set(
            &secret_name("trial", "node/n1/seed-pending"),
            &seed.to_b64(),
        )
        .unwrap();
    ctl.client
        .execute(
            "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(?, 0, 'n1', ?, ?, '10.0.0.1:7000', 'http://n1.test', 1)",
            args![block.id, sign_pub, box_pub],
        )
        .await
        .unwrap();
    seed
}

/// X-DELTA-OPS-CMD-6, node: `node provision` stopped after the row and the kept seed; the run again
/// read `nodes` once and the read failed. `node_add_at` took that for "no such row", made a new
/// seed and wrote it over the kept one (the insert then failed on the slot): the row named a public
/// key whose seed existed nowhere, and every run after answered "a node named n1 exists already".
/// Now the failed read stops the run before a seed is made, and the run again finishes the node.
#[test]
fn x_delta_ops_cmd_6_a_node_add_whose_row_read_failed_keeps_the_kept_seed() {
    with_keys_db(
        fail_once("select * from nodes where name"),
        |ctl, store| async move {
            ctl.apply_schema().await.unwrap();
            let (block, key) = ctl
                .block_create("b1", "http://b1.test", 2, 1, "local")
                .await
                .unwrap();
            let seed = stopped_node_add(&ctl, &store, &block).await;
            let pending = secret_name("trial", "node/n1/seed-pending");
            let writes = store.writes();
            let e = add_n1(&ctl, &block, &key)
                .await
                .expect_err("the read of the row failed");
            assert!(
                !format!("{e:#}").contains("exists already"),
                "a failed read is no existing node: {e:#}"
            );
            assert_eq!(
                store.held(&pending).as_deref(),
                Some(seed.to_b64().as_str()),
                "X-DELTA-OPS-CMD-6: the kept seed was written over"
            );
            assert_eq!(store.writes(), writes, "the keychain was not written");
            assert_eq!(count(&ctl, "nodes").await, 1, "no second row");
            // the run again: the read works, the node is finished from the kept seed
            let (node, toml) = add_n1(&ctl, &block, &key).await.expect("finished");
            assert_eq!(toml.seed.public_keys().0, node.sign_pubkey);
            assert_eq!(toml.seed.public_keys().0, seed.public_keys().0);
        },
    );
}

/// X-DELTA-OPS-CMD-6, node: the kept seed itself did not read (no row yet, a cancelled prompt):
/// that is not "none kept". The seed used to be made over it; now the run stops, and the one after
/// publishes the kept seed.
#[test]
fn x_delta_ops_cmd_6_a_kept_seed_that_did_not_read_is_not_none() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let seed = Seed::generate();
        let pending = secret_name("trial", "node/n1/seed-pending");
        store.set(&pending, &seed.to_b64()).unwrap();
        store.lock_up_item(Some(&pending));
        let e = add_n1(&ctl, &block, &key)
            .await
            .expect_err("the kept seed cannot be read");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        assert_eq!(count(&ctl, "nodes").await, 0, "no row on a guess");
        store.lock_up_item(None);
        assert_eq!(
            store.held(&pending).as_deref(),
            Some(seed.to_b64().as_str()),
            "the kept seed was written over"
        );
        // a seed kept by a run that stopped before its row is the one the row names
        let (node, toml) = add_n1(&ctl, &block, &key).await.expect("added");
        assert_eq!(node.sign_pubkey, seed.public_keys().0);
        assert_eq!(toml.seed.public_keys().0, seed.public_keys().0);
    });
}

/// X-DELTA-OPS-CMD-6, node: `kept_seed` tells a seed that is not kept from one that did not read.
#[test]
fn x_delta_ops_cmd_6_kept_seed_tells_not_kept_from_not_read() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let seed = stopped_node_add(&ctl, &store, &block).await;
        let row = ctl.node_by_name("n1").await.unwrap();
        let kept = ctl.kept_seed(&row).unwrap().expect("kept");
        assert_eq!(kept.public_keys(), seed.public_keys());
        let pending = secret_name("trial", "node/n1/seed-pending");
        store.lock_up_item(Some(&pending));
        let e = ctl.kept_seed(&row).expect_err("not read");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        store.lock_up_item(None);
        // a kept seed that is not the row's is none
        store.set(&pending, &Seed::generate().to_b64()).unwrap();
        assert!(ctl.kept_seed(&row).unwrap().is_none());
        let _ = key;
    });
}

/// X-DELTA-OPS-CMD-6: `node_row` and `block_row` tell no such row from a read that failed.
#[test]
fn x_delta_ops_cmd_6_a_row_read_is_absent_only_for_no_such_row() {
    with_keys_db(
        fail_once("select * from nodes where name"),
        |ctl, _store| async move {
            ctl.apply_schema().await.unwrap();
            // the first read fails
            let e = ctl.node_row("n1").await.expect_err("the read failed");
            assert_eq!(super::super::out::kind_of(&e), super::super::out::FAILED);
            // the next one works: no such node
            assert!(ctl.node_row("n1").await.unwrap().is_none());
            assert!(ctl.block_row("b1").await.unwrap().is_none());
            let (block, _) = ctl
                .block_create("b1", "http://b1.test", 2, 1, "local")
                .await
                .unwrap();
            assert_eq!(
                ctl.block_row("b1").await.unwrap().map(|b| b.id),
                Some(block.id)
            );
        },
    );
}

/// X-DELTA-OPS-CMD-6, block: `block create` stopped after the row (the pending key kept); the run
/// again read `blocks` once and the read failed. The create path made a new key, wrote it over the
/// kept one, failed on the name and then DELETED the pending entry: the key the row names was gone.
#[test]
fn x_delta_ops_cmd_6_a_block_create_whose_row_read_failed_keeps_the_pending_key() {
    with_keys_db(
        fail_once("select * from blocks where name"),
        |ctl, store| async move {
            ctl.apply_schema().await.unwrap();
            let k0 = BoxKey::generate();
            let pending = secret_name("trial", "block/b1/box-secret-pending");
            store.set(&pending, &k0.to_b64()).unwrap();
            ctl.client
                .execute(
                    "insert into blocks(name, endpoint, box_pubkey, k, m, backend, created_at) values('b1', 'http://b1.test', ?, 2, 1, 'local', 1)",
                    args![k0.public_b64()],
                )
                .await
                .unwrap();
            let e = failed(
                ctl.block_create("b1", "http://b1.test", 2, 1, "local")
                    .await,
                "the read of the row failed",
            );
            assert!(
                !format!("{e:#}").contains("exists already"),
                "a failed read is no existing block: {e:#}"
            );
            assert_eq!(
                store.held(&pending).as_deref(),
                Some(k0.to_b64().as_str()),
                "X-DELTA-OPS-CMD-6: the stashed key was written over or deleted"
            );
            // the run again finishes the block with the key the row names
            let (block, key) = ctl
                .block_create("b1", "http://b1.test", 2, 1, "local")
                .await
                .expect("finished");
            assert_eq!(key.public_b64(), k0.public_b64());
            assert_eq!(block.box_pubkey, k0.public_b64());
            assert!(store.held(&pending).is_none(), "promoted");
        },
    );
}

/// X-DELTA-OPS-CMD-6, block: the pending key did not read (no row yet): the run stops, and the one
/// after publishes the kept key instead of making another.
#[test]
fn x_delta_ops_cmd_6_a_pending_key_that_did_not_read_is_not_none() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let k0 = BoxKey::generate();
        let pending = secret_name("trial", "block/b1/box-secret-pending");
        store.set(&pending, &k0.to_b64()).unwrap();
        store.lock_up_item(Some(&pending));
        let e = failed(
            ctl.block_create("b1", "http://b1.test", 2, 1, "local")
                .await,
            "the pending key cannot be read",
        );
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        assert_eq!(count(&ctl, "blocks").await, 0, "no row on a guess");
        store.lock_up_item(None);
        assert_eq!(store.held(&pending).as_deref(), Some(k0.to_b64().as_str()));
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .expect("created with the kept key");
        assert_eq!(key.public_b64(), k0.public_b64());
        assert_eq!(block.box_pubkey, k0.public_b64());
    });
}

/// X-DELTA-OPS-CMD-6, block: an insert the database refuses deletes only the pending key THIS run
/// made. A key a stopped run kept is the next run's: the old cleanup deleted whatever stood under
/// the pending name.
#[test]
fn x_delta_ops_cmd_6_a_refused_insert_deletes_only_the_key_this_run_made() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        // a database that refuses every new block, as a unique name taken meanwhile does
        ctl.client
            .execute(
                "create trigger refuse_blocks before insert on blocks begin select raise(abort, 'refused by the test'); end",
                vec![],
            )
            .await
            .unwrap();
        let pending = secret_name("trial", "block/b1/box-secret-pending");
        // a key this run makes goes with the refusal: no row names it
        let e = failed(
            ctl.block_create("b1", "http://b1.test", 2, 1, "local")
                .await,
            "refused",
        );
        assert!(format!("{e:#}").contains("refused by the test"), "{e:#}");
        assert!(store.held(&pending).is_none(), "the made key goes");
        // a key a stopped run kept stays
        let kept = BoxKey::generate();
        store.set(&pending, &kept.to_b64()).unwrap();
        failed(
            ctl.block_create("b1", "http://b1.test", 2, 1, "local")
                .await,
            "refused",
        );
        assert_eq!(
            store.held(&pending).as_deref(),
            Some(kept.to_b64().as_str()),
            "X-DELTA-OPS-CMD-6: a refusal deleted the key a stopped run kept"
        );
    });
}

/// X-AR3-N4b: a rekey that went in but whose keychain write did not leaves the new key as
/// `box-secret-next` and the block's row naming it. `finish_rekey` keeps the run's key; a read of
/// that entry that FAILED skipped it (`let Some(..) = get(..) else { continue }`), and the seal
/// went on against the old key and blamed "a Turso writer". Now the failed read is the error, and
/// the read that works promotes the key.
#[test]
fn x_ar3_n4b_a_failed_read_of_box_secret_next_does_not_skip_the_function_that_keeps_the_key() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let old = BoxKey::generate();
        let next = BoxKey::generate();
        let secret = |leaf: &str| secret_name("trial", &format!("block/b1/{leaf}"));
        store.set(&secret("box-secret"), &old.to_b64()).unwrap();
        store
            .set(&secret("box-secret-next"), &next.to_b64())
            .unwrap();
        ctl.client
            .execute(
                "insert into blocks(name, endpoint, box_pubkey, k, m, backend, created_at) values('b1', 'http://b1.test', ?, 2, 1, 'local', 1)",
                args![next.public_b64()],
            )
            .await
            .unwrap();
        let block = ctl.block_by_name("b1").await.unwrap();
        store.lock_up_item(Some(&secret("box-secret-next")));
        let e = ctl
            .check_sealing_key(&block)
            .await
            .expect_err("the run's key cannot be read");
        let said = format!("{e:#}");
        assert!(
            said.contains(LOCKED),
            "X-AR3-N4b: the failed read was skipped, and the refusal blames Turso: {said}"
        );
        assert!(!said.contains("Turso writer"), "{said}");
        assert_eq!(
            store.held(&secret("box-secret")).as_deref(),
            Some(old.to_b64().as_str()),
            "nothing was promoted on a guess"
        );
        // the entry reads again: the key is kept as the block's
        store.lock_up_item(None);
        ctl.check_sealing_key(&block)
            .await
            .expect("the seal goes on");
        assert_eq!(
            store.held(&secret("box-secret")).as_deref(),
            Some(next.to_b64().as_str())
        );
        assert!(store.held(&secret("box-secret-next")).is_none());
    });
}

/// X-AR3-N4b, the pending key of a block that was just created: the same function, the other leaf.
#[test]
fn x_ar3_n4b_a_failed_read_of_box_secret_pending_does_not_skip_it_either() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let k0 = BoxKey::generate();
        let secret = |leaf: &str| secret_name("trial", &format!("block/b1/{leaf}"));
        store
            .set(&secret("box-secret-pending"), &k0.to_b64())
            .unwrap();
        ctl.client
            .execute(
                "insert into blocks(name, endpoint, box_pubkey, k, m, backend, created_at) values('b1', 'http://b1.test', ?, 2, 1, 'local', 1)",
                args![k0.public_b64()],
            )
            .await
            .unwrap();
        let block = ctl.block_by_name("b1").await.unwrap();
        store.lock_up_item(Some(&secret("box-secret-pending")));
        let e = ctl
            .finish_rekey(&block)
            .expect_err("X-AR3-N4b: the failed read was skipped");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        store.lock_up_item(None);
        ctl.finish_rekey(&block).expect("finished");
        assert_eq!(
            store.held(&secret("box-secret")).as_deref(),
            Some(k0.to_b64().as_str())
        );
    });
}

// ---- X-DELTA-OPS-CMD-25: a key is made only where the keychain says it holds none ---------------

/// A run whose key store is `store`, its configuration in a folder of its own.
fn run_in(
    store: &Arc<Counting>,
    dir: &std::path::Path,
) -> (Arc<crate::ctx::Run>, crate::ctx::Entered) {
    crate::ctx::begin(super::super::keychain::tests::run_with(store, dir))
}

/// The one shape of a creator: made on Absent and stored before it returns, nothing made on
/// Failed, nothing returned when the store refuses the new value.
#[test]
fn x_delta_ops_cmd_25_kept_or_made_makes_only_on_absent_and_stores_first() {
    use super::super::keychain::kept_or_made;
    use super::super::keychain::tests::REFUSED_WRITE;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = run_in(&store, dir.path());
    let made = std::cell::Cell::new(0);
    let make = || {
        made.set(made.get() + 1);
        Ok(format!("value-{}", made.get()))
    };
    // absent: made, and in the store when the call returns
    let (v, new) = kept_or_made("trial/thing", "the thing", make).unwrap();
    assert_eq!((v.as_str(), new), ("value-1", true));
    assert_eq!(store.held("trial/thing").as_deref(), Some("value-1"));
    // found: kept, `make` not called
    let (v, new) = kept_or_made("trial/thing", "the thing", make).unwrap();
    assert_eq!((v.as_str(), new), ("value-1", false));
    assert_eq!(made.get(), 1);
    // failed: nothing made, nothing written, the reason is the error's
    let writes = store.writes();
    store.lock_up_item(Some("trial/thing"));
    let e = kept_or_made("trial/thing", "the thing", make).expect_err("not read");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(super::super::out::kind_of(&e), super::super::out::FAILED);
    assert_eq!((made.get(), store.writes()), (1, writes));
    store.lock_up_item(None);
    // a store that takes no new entry: the value made is not handed out
    store.refuse_writes_of(Some("trial/other"));
    let e = kept_or_made("trial/other", "the other", make).expect_err("not stored");
    assert!(format!("{e:#}").contains(REFUSED_WRITE), "{e:#}");
    assert!(store.held("trial/other").is_none());
    // a maker that fails writes nothing
    store.refuse_writes_of(None);
    let e = kept_or_made("trial/third", "the third", || {
        Err(anyhow::anyhow!("no luck"))
    })
    .expect_err("make failed");
    assert!(format!("{e:#}").contains("no luck"));
    assert!(store.held("trial/third").is_none());
}

/// The audit key signs the trail's rows. A read of the keychain that failed (a cancelled prompt)
/// made a second key over the first, and the rows it signed named a key no earlier row used.
#[test]
fn x_delta_ops_cmd_25_the_audit_key_is_not_made_over_one_that_did_not_read() {
    use super::super::audit::{audit_key, AUDIT_KEY};
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = run_in(&store, dir.path());
    let name = secret_name("trial", AUDIT_KEY);
    let first = audit_key("trial").expect("made");
    let kept = store.held(&name).expect("stored when audit_key returned");
    assert_eq!(
        audit_key("trial").unwrap().id,
        first.id,
        "the same key again"
    );
    store.lock_up_item(Some(&name));
    let writes = store.writes();
    let e = audit_key("trial")
        .err()
        .expect("X-DELTA-OPS-CMD-25: a key that did not read was taken for none and made again");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(store.writes(), writes);
    assert_eq!(store.held(&name).as_deref(), Some(kept.as_str()));
}

/// The ACME account key: `cert schedule` runs it from a timer, and a second account is a CAA
/// record (`accounturi`) that does not name it, so the CA refuses every issue.
#[test]
fn x_delta_ops_cmd_25_the_acme_account_key_is_not_made_over_one_that_did_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = run_in(&store, dir.path());
    let name = secret_name("trial", "acme-account");
    let first = super::super::cert::account("trial").expect("made");
    let kept = store.held(&name).expect("stored");
    let again = super::super::cert::account("trial").expect("found");
    assert_eq!(again.pkcs8(), first.pkcs8());
    store.lock_up_item(Some(&name));
    let e = super::super::cert::account("trial")
        .err()
        .expect("X-DELTA-OPS-CMD-25: an account key that did not read was made again");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(store.held(&name).as_deref(), Some(kept.as_str()));
}

/// The moderation key opens the link keys of reported links; its public half is published nowhere.
#[test]
fn x_delta_ops_cmd_25_the_moderation_key_is_not_made_over_one_that_did_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = run_in(&store, dir.path());
    let ops = super::super::ops::Ops {
        ctl: Ctl::with_token("libsql://127.0.0.1:1?tls=0", None, "trial"),
        env: "trial".into(),
        cfg: super::super::config::CtlConfig::default(),
        http: reqwest::Client::new(),
        down_secs: azlin_proto::units::Secs::new(30),
    };
    let name = secret_name("trial", "moderation-key");
    let first = ops.moderation_key().expect("made");
    assert_eq!(store.held(&name).as_deref(), Some(first.to_b64().as_str()));
    assert_eq!(
        ops.moderation_key().unwrap().public_b64(),
        first.public_b64()
    );
    store.lock_up_item(Some(&name));
    let e = ops
        .moderation_key()
        .err()
        .expect("X-DELTA-OPS-CMD-25: a key that did not read was made again");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(store.held(&name).as_deref(), Some(first.to_b64().as_str()));
}

/// The inventory key seals the nodes' disk serials. A second key, announced to the nodes, made
/// every serial a node sealed unopenable and the serial check fell to "not compared".
#[test]
fn x_delta_ops_cmd_25_the_inventory_key_is_not_made_over_one_that_did_not_read() {
    use super::super::servers::inventory_key;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = run_in(&store, dir.path());
    let name = secret_name("trial", "inventory-key");
    // no key and not asked to make one: none
    assert!(inventory_key("trial", false).unwrap().is_none());
    let first = inventory_key("trial", true).unwrap().expect("made");
    store.lock_up_item(Some(&name));
    // a read that failed is no "none" for a reader either
    let e = inventory_key("trial", false).err().expect("not read");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    let e = inventory_key("trial", true)
        .err()
        .expect("X-DELTA-OPS-CMD-25: an inventory key that did not read was made again");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    store.lock_up_item(None);
    assert_eq!(store.held(&name).as_deref(), Some(first.to_b64().as_str()));
}

/// The inventory key is kept first and announced second; a run that ended between the two (the
/// key stored, `node_config` without its public half) is finished by the next one. Before, only
/// the run that made the key announced it.
#[test]
fn x_delta_ops_cmd_25_a_key_kept_and_never_announced_is_announced_by_the_next_run() {
    use super::super::servers::{inventory_key, inventory_key_announced};
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        // the run that ended after it kept the key
        let key = inventory_key("trial", true).unwrap().expect("made");
        let announced = |ctl: &Ctl| {
            let c = ctl.client.clone();
            async move {
                c.query(
                    "select value from node_config where key = 'inventory_pubkey'",
                    vec![],
                )
                .await
                .unwrap()
                .first()
                .map(|r| r.str("value"))
            }
        };
        assert_eq!(announced(&ctl).await, None, "setup: kept, not announced");
        let again = inventory_key_announced(&ctl, "trial")
            .await
            .expect("announced");
        assert_eq!(again.public_b64(), key.public_b64(), "the same key");
        assert_eq!(
            announced(&ctl).await.as_deref(),
            Some(key.public_b64().as_str()),
            "X-DELTA-OPS-CMD-25: a key kept and never announced stayed so"
        );
        // announced already: not announced again (another computer's announcement is not overwritten)
        ctl.node_config_set("inventory_pubkey", "another-computers-key")
            .await
            .unwrap();
        inventory_key_announced(&ctl, "trial").await.expect("found");
        assert_eq!(
            announced(&ctl).await.as_deref(),
            Some("another-computers-key")
        );
        let _ = store;
    });
}

/// `map key init` made a key where the keychain read failed; it stops with the reason now, and
/// makes the first key where there is none.
#[test]
fn x_delta_ops_cmd_25_the_map_key_is_not_made_over_one_that_did_not_read() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let name = secret_name("trial", "map-key");
        let (first, made) = super::super::map::key_init(&ctl, "trial").await.unwrap();
        assert!(made);
        let kept = store.held(&name).expect("stored");
        store.lock_up_item(Some(&name));
        let e = super::super::map::key_init(&ctl, "trial")
            .await
            .err()
            .expect("X-DELTA-OPS-CMD-25: a map key that did not read was taken for none");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        let e = super::super::map::key_rotate(&ctl, "trial")
            .await
            .err()
            .expect("a rotation of a key that did not read");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        store.lock_up_item(None);
        assert_eq!(store.held(&name).as_deref(), Some(kept.as_str()));
        let (again, made) = super::super::map::key_init(&ctl, "trial").await.unwrap();
        assert!(!made);
        assert_eq!(again.public_b64(), first.public_b64());
    });
}

/// A connection to a local database mints its token from the JWT seed; a seed that did not read
/// connected without any token (and failed later as "denied"). The node.toml of a new local node
/// got an empty control token the same way.
#[test]
fn x_delta_ops_cmd_25_a_jwt_seed_that_did_not_read_is_not_no_seed() {
    use super::super::control::jwt_seed_read;
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let io = super::super::keychain::tests::run_with(&store, dir.path())
        .with_var("AZLIN_TURSO_URL", "libsql://127.0.0.1:1?tls=0");
    let (_run, _entered) = crate::ctx::begin(io);
    let name = secret_name("trial", "jwt-seed");
    let cfg = super::super::config::CtlConfig::default();
    // none held: a connection without a token (a Cloud database's comes from elsewhere)
    assert!(jwt_seed_read("trial").unwrap().is_none());
    assert!(Ctl::connect(&cfg, "trial").is_ok());
    store.set(&name, &Seed::generate().to_b64()).unwrap();
    assert!(jwt_seed_read("trial").unwrap().is_some());
    assert!(Ctl::connect(&cfg, "trial").is_ok());
    store.lock_up_item(Some(&name));
    let e = jwt_seed_read("trial").err().expect("not read");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    let e = Ctl::connect(&cfg, "trial")
        .err()
        .expect("X-DELTA-OPS-CMD-25: a seed that did not read connected without a token");
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
}

/// `node add` of a local node without a token mints it from the JWT seed; a seed that did not
/// read wrote a node.toml with an empty control token.
#[test]
fn x_delta_ops_cmd_25_a_node_add_stops_when_the_jwt_seed_did_not_read() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let name = secret_name("trial", "jwt-seed");
        store.set(&name, &Seed::generate().to_b64()).unwrap();
        store.lock_up_item(Some(&name));
        let e = failed(
            ctl.node_add(
                &block,
                &key,
                0,
                "n1",
                "10.0.0.1:7000",
                "http://n1.test",
                None,
                None,
                None,
                Ports::default(),
                Vec::new(),
                None,
                Dev::default(),
            )
            .await,
            "the seed did not read",
        );
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        // the node's kept seed stays: the run again, with the seed readable, finishes the node
        store.lock_up_item(None);
        let (node, toml) = ctl
            .node_add(
                &block,
                &key,
                0,
                "n1",
                "10.0.0.1:7000",
                "http://n1.test",
                None,
                None,
                None,
                Ports::default(),
                Vec::new(),
                None,
                Dev::default(),
            )
            .await
            .expect("finished");
        assert!(
            !toml.control_token.expose().is_empty(),
            "a token minted from the seed"
        );
        assert_eq!(toml.seed.public_keys().0, node.sign_pubkey);
    });
}

// ---- the creator gate -----------------------------------------------------------------------------

use azlin_proto::pins::gate::{Gate, Needle, Root};
use azlin_proto::pins::source::{item_end, lex_spans, Tok};

/// A call `name(`: free or reached by a path, never a method (`.name(`) or a declaration.
fn calls(t: &[Tok], name: &str) -> bool {
    t.iter().enumerate().any(|(i, x)| {
        x.is_ident(name)
            && t.get(i + 1).is_some_and(|n| n.is_punct('('))
            && i > 0
            && !t[i - 1].is_punct('.')
            && !t[i - 1].is_ident("fn")
    })
}

/// A call `name(` with no path before it and no method dot: a function of the module it is in.
fn free_call(t: &[Tok], name: &str) -> bool {
    t.iter().enumerate().any(|(i, x)| {
        x.is_ident(name)
            && t.get(i + 1).is_some_and(|n| n.is_punct('('))
            && i > 0
            && !t[i - 1].is_punct('.')
            && !t[i - 1].is_punct(':')
            && !t[i - 1].is_ident("fn")
    })
}

/// `a::b(`.
fn path_call(t: &[Tok], a: &str, b: &str) -> bool {
    t.windows(5).any(|w| {
        w[0].is_ident(a)
            && w[1].is_punct(':')
            && w[2].is_punct(':')
            && w[3].is_ident(b)
            && w[4].is_punct('(')
    })
}

/// `.name(`.
fn method_call(t: &[Tok], name: &str) -> bool {
    t.windows(3)
        .any(|w| w[0].is_punct('.') && w[1].is_ident(name) && w[2].is_punct('('))
}

/// The line (from 1) of each function in `code` that MAKES a secret (`generate(`, `random_vec(`,
/// `random_bytes(`), STORES one (the keychain's or the secrets repo's `set`, `set_if_absent`,
/// `update_required`, the rotation's `keep`) and reads what is stored LENIENTLY - `keychain::get`,
/// `keychain::public`, `secrets::get`, a bare `get(`, the wrappers that fold a failed read into
/// none (`map_key`, `own_anchor`, `jwt_seed`, `.token_master_next()`): the shape of every creator
/// that made a key over one it could not read (X-DELTA-OPS-CMD-25). A creator reads with
/// `keychain::read` / `secrets::read` and matches Absent, Failed and Found, or goes through
/// `keychain::kept_or_made`, which stores nothing a lenient function can see.
fn creators_on_lenient_reads(code: &str) -> Vec<usize> {
    let (spans, _) = lex_spans(code);
    let toks: Vec<Tok> = spans.iter().map(|(t, _)| t.clone()).collect();
    let mut out = Vec::new();
    for i in 0..toks.len() {
        if !toks[i].is_ident("fn") || !matches!(toks.get(i + 1), Some(Tok::Ident(_))) {
            continue;
        }
        let body = &toks[i..item_end(&toks, i)];
        let makes =
            calls(body, "generate") || calls(body, "random_vec") || calls(body, "random_bytes");
        let stores = path_call(body, "keychain", "set")
            || path_call(body, "secrets", "set")
            || path_call(body, "secrets", "set_if_absent")
            || path_call(body, "secrets", "update_required")
            || ["keep", "set", "set_if_absent", "update_required"]
                .iter()
                .any(|f| free_call(body, f));
        let lenient = path_call(body, "keychain", "get")
            || path_call(body, "keychain", "public")
            || path_call(body, "secrets", "get")
            || free_call(body, "get")
            || calls(body, "map_key")
            || calls(body, "own_anchor")
            || calls(body, "jwt_seed")
            || method_call(body, "token_master_next");
        if makes && stores && lenient {
            out.push(code[..spans[i].1.start].matches('\n').count() + 1);
        }
    }
    out
}

fn creator_needle() -> Needle {
    Needle::spanning(
        "a creator that reads what is stored leniently",
        creators_on_lenient_reads,
        &[
            "let k = BoxKey::generate();\nif keychain::get(\"n\").is_none() {\n    keychain::set(\"n\", &k.to_b64()).unwrap();\n}"
                .to_string(),
            "let fresh = azlin_proto::random_vec(32);\nlet old = secrets::get(cfg, \"p\").ok();\nsecrets::set(cfg, \"p\", \"v\")?;"
                .to_string(),
            "let key = MapKey::generate(0);\nlet have = map_key(env);\nkeep(&n, &key);".to_string(),
        ],
        &[
            // the strict creator: its store is inside kept_or_made
            "let (s, made) = keychain::kept_or_made(\"n\", \"x\", || Ok(Seed::generate().to_b64()))?;"
                .to_string(),
            // a read that decides nothing is made
            "let v = keychain::get(\"n\");".to_string(),
            // a creator that reads nothing
            "let key = Seed::generate();\nkeychain::set(\"n\", &key.to_b64())?;".to_string(),
            // three arms
            "match keychain::read(\"n\") {\n    Read::Absent => keychain::set(\"n\", &Seed::generate().to_b64())?,\n    _ => {}\n}"
                .to_string(),
        ],
    )
}

/// X-DELTA-OPS-CMD-25's gate: no function of azctl makes a secret, stores it and reads the stored
/// one with a `get` that folds a failed read into none. The count is 0 and has no allowance:
/// the nine creators the review found, and the ones its grep missed (`map key init`, a node's
/// token from a JWT seed), read three ways. A new creator goes through `keychain::kept_or_made`
/// or matches `keychain::read`'s three answers.
#[test]
fn x_delta_ops_cmd_25_no_creator_reads_what_is_stored_with_a_lenient_get() {
    Gate {
        name: "a creator that reads leniently",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![creator_needle()],
        allows: &[],
    }
    .run();
}
