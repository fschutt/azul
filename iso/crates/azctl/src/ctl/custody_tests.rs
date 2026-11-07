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
