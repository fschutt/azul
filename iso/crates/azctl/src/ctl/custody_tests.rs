//! Key custody in `control.rs`: a secret is made only where the keychain says it is not there, a
//! read that failed is no answer, and what a run keeps is never written over (round 30,
//! X-DELTA-OPS-CMD-6, X-AR3-N4b, C1-2, C1-3, C1-8). The keychain is the `Counting` double, which
//! fails the reads of one entry on demand; the database is the stand-in, which fails one request on
//! demand.

use std::sync::Arc;

use azlin_proto::args;
use azlin_proto::keys::{BoxKey, Seed};
use azlin_proto::master::{GenerationRow, MasterKey};
use azlin_proto::node_toml::{Dev, Ports};
use azlin_proto::rowsig;

use super::super::config::secret_name;
use super::super::faulty_db_tests::{fail_from, fail_once, with_faulty_db_keys, Fail};
use super::super::keychain::tests::{Counting, LOCKED};
use super::super::keychain::{KeyStore, Keyring};
use super::super::operation::{OpKind, Operation};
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

/// [`with_keys_db`] whose key store keeps no signing key unlocked between two reads: a key read once
/// and then locked up (`store.lock_up_item`) is a read that fails, as it is once the burst of
/// signatures is over. The keyring answers a second read of a signing key from memory for the length
/// of the burst, so a test of "the keychain could not be read" after a read that worked needs this.
fn with_keys_db_no_burst<F, Fut>(fail: Fail, f: F)
where
    F: FnOnce(Ctl, Arc<Counting>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let store = Arc::new(Counting::default());
    let keys = Arc::new(Keyring::new(store.clone()).with_unlock_for(std::time::Duration::ZERO));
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

/// [`with_keys_db`] with more variables of the run.
fn with_keys_db_vars<F, Fut>(fail: Fail, extra: &[(&str, String)], f: F)
where
    F: FnOnce(Ctl, Arc<Counting>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let store = Arc::new(Counting::default());
    let keys = Arc::new(Keyring::new(store.clone()));
    let dir = tempfile::tempdir().unwrap();
    let mut vars = vec![("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    vars.extend(extra.iter().map(|(k, v)| (*k, v.clone())));
    let held = store.clone();
    with_faulty_db_keys(dir.path(), "trial", &vars, fail, Some(keys), move |ctl| {
        f(ctl, held)
    });
}

/// `f` with a stand-in database and a key store that HOLDS the token master `g0` (and nothing
/// stands in through the environment), so the keychain's outcome of a rotation is seen.
fn with_masters_in_store<F, Fut>(f: F)
where
    F: FnOnce(Ctl, Arc<Counting>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let store = Arc::new(Counting::default());
    store
        .set("trial/token-master", &MasterKey::new(0, [3; 32]).entry())
        .unwrap();
    let keys = Arc::new(Keyring::new(store.clone()));
    let dir = tempfile::tempdir().unwrap();
    let held = store.clone();
    with_faulty_db_keys(dir.path(), "trial", &[], never(), Some(keys), move |ctl| {
        f(ctl, held)
    });
}

/// [`with_masters_in_store`] whose key store keeps no signing key unlocked between two reads (see
/// [`with_keys_db_no_burst`]).
fn with_masters_in_store_no_burst<F, Fut>(f: F)
where
    F: FnOnce(Ctl, Arc<Counting>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let store = Arc::new(Counting::default());
    store
        .set("trial/token-master", &MasterKey::new(0, [3; 32]).entry())
        .unwrap();
    let keys = Arc::new(Keyring::new(store.clone()).with_unlock_for(std::time::Duration::ZERO));
    let dir = tempfile::tempdir().unwrap();
    let held = store.clone();
    with_faulty_db_keys(dir.path(), "trial", &[], never(), Some(keys), move |ctl| {
        f(ctl, held)
    });
}

fn never() -> Fail {
    fail_from("a statement that is never sent", 0)
}

/// What "nothing was stored" is held to (X-DELTA-TESTFIX-4): the key store took NO write since
/// `writes` - a public half counts, a rewrite of the same value counts, a removal counts - and it
/// holds what it held (`items`, from `Counting::items`); the error names what moved. A fixture
/// stores a signing key as the run does, through `keychain::set`, so its public half
/// (`<name>.pub`) is there BEFORE the baseline and no read of a run writes it: the half is
/// accounted for in the setup, not left out of the comparison (the oracle that left it out,
/// "no secret changed", was blind to a half written alone and to a same-value rewrite).
fn stored_nothing(
    store: &Counting,
    writes: usize,
    items: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let taken = store.writes().saturating_sub(writes);
    if taken == 0 {
        return Ok(());
    }
    let held = store.items();
    let moved: std::collections::BTreeSet<&String> = held
        .keys()
        .chain(items.keys())
        .filter(|name| held.get(*name) != items.get(*name))
        .collect();
    Err(format!(
        "the key store took {taken} write(s); items that differ now: {moved:?}"
    ))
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
    crate::ctl::faulty_db_tests::sign_rows(ctl).await;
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
            crate::ctl::faulty_db_tests::sign_rows(&ctl).await;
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
        crate::ctl::faulty_db_tests::sign_rows(&ctl).await;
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
        crate::ctl::faulty_db_tests::sign_rows(&ctl).await;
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
        http: super::super::testing::http_client(),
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
    with_keys_db_no_burst(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let name = secret_name("trial", "map-key");
        let (first, made) = super::super::map::key_init(&ctl, "trial").await.unwrap();
        assert!(made);
        let kept = store.held(&name).expect("stored");
        store.lock_up_item(Some(&name));
        let e = super::super::map::key_init(&ctl, "trial")
            .await
            .expect_err("X-DELTA-OPS-CMD-25: a map key that did not read was taken for none");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        let e = super::super::map::key_rotate(&ctl, "trial")
            .await
            .expect_err("a rotation of a key that did not read");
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
    let io = super::super::keychain::tests::run_with_no_burst(&store, dir.path())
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
    let e = jwt_seed_read("trial").expect_err("not read");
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

// ---- C1-2, C1-3: the rotation's owed signing, and the adoption that is no keychain note -------------

/// Whether the block and the node of the test database verify under exactly `masters`.
async fn signed_by(ctl: &Ctl, masters: &[MasterKey]) -> bool {
    use azlin_proto::control::rows::{row_block, row_node, row_sig};
    let b = ctl
        .client
        .query("select * from blocks", vec![])
        .await
        .unwrap();
    let n = ctl
        .client
        .query("select * from nodes", vec![])
        .await
        .unwrap();
    let block = b.first().expect("a block");
    let node = n.first().expect("a node");
    rowsig::block_signed(masters, &row_block(block), &row_sig(block))
        && rowsig::node_signed(masters, &row_node(node), &row_sig(node))
}

/// A block and a node, signed by `g0` (the keychain's master).
async fn a_block_and_a_node(ctl: &Ctl) {
    ctl.apply_schema().await.unwrap();
    let (block, key) = ctl
        .block_create("b1", "http://b1.test", 2, 1, "local")
        .await
        .unwrap();
    add_n1(ctl, &block, &key).await.expect("a node");
}

/// REVIEW28 C1-2: a rotation ended after its activation's transaction (the process stopped, the
/// answer was lost): Turso names generation 1, the keychain still holds 0 and `-next` holds 1, and
/// the signing the activation owes never ran - every `blocks`, `nodes`, `buckets` and `node_config`
/// row is still signed by generation 0. `finish_interrupted` stored the new master and nothing
/// else; after the overlap (13 h) the nodes refused all of those rows and the cluster stopped
/// loading buckets. It signs them first now, under the rotation's lease, then stores the master.
#[test]
fn c1_2_an_interrupted_rotation_finished_signs_what_the_activation_owed() {
    with_masters_in_store(|ctl, store| async move {
        let (g0, g1) = (MasterKey::new(0, [3; 32]), MasterKey::new(1, [4; 32]));
        a_block_and_a_node(&ctl).await;
        assert!(
            ctl.ensure_generations(&g0).await.unwrap().is_some(),
            "the root"
        );
        // the interrupted run: generation 1 is active, the passes never ran
        let activated_at = azinit::util::now() - 3_600;
        ctl.client
            .execute(
                INSERT_GENERATION,
                generation_args(&GenerationRow::vouched(&g0, &g1, activated_at)),
            )
            .await
            .unwrap();
        store.set("trial/token-master-next", &g1.entry()).unwrap();
        assert!(
            signed_by(&ctl, std::slice::from_ref(&g0)).await,
            "setup: signed by generation 0"
        );
        assert!(
            !signed_by(&ctl, std::slice::from_ref(&g1)).await,
            "setup: not yet by generation 1"
        );

        let cfg = super::super::config::CtlConfig::default();
        let a = super::super::secrets::rotate_on(&cfg, "trial", &ctl, false, true, false)
            .await
            .expect("the interrupted rotation is finished");
        assert_eq!(a.result["resumed"], true, "{:?}", a.result);
        assert!(
            signed_by(&ctl, std::slice::from_ref(&g1)).await,
            "C1-2: finishing stored the new master and left every row signed by the old one"
        );
        // the keychain: the new master first, the old one beside it; `-next` gone
        let kept = MasterKey::parse_list(&store.held("trial/token-master").unwrap()).unwrap();
        assert_eq!(kept.iter().map(|m| m.gen).collect::<Vec<_>>(), [1, 0]);
        assert!(store.held("trial/token-master-next").is_none());
        // the rotation's lease is free again, and the audit row says it was done
        Operation::begin(&ctl, OpKind::TokenMaster, "")
            .await
            .expect("the lease was given back")
            .end()
            .await;
        let logged = ctl
            .rows(
                "select count(*) as n from rollout_log where action = 'secrets-rotate'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(logged[0]["n"], "1");
    });
}

/// C1-2: the signing runs BEFORE the new master is stored. A pass that fails (here the database
/// refuses the first row it signs) leaves `-next` in place and the keychain's master as it was, so
/// the run can be made again; the old finish had already stored the master by then.
#[test]
fn c1_2_a_finish_whose_signing_fails_leaves_the_rotation_resumable() {
    with_masters_in_store(|ctl, store| async move {
        let (g0, g1) = (MasterKey::new(0, [3; 32]), MasterKey::new(1, [4; 32]));
        a_block_and_a_node(&ctl).await;
        ctl.ensure_generations(&g0).await.unwrap();
        ctl.client
            .execute(
                INSERT_GENERATION,
                generation_args(&GenerationRow::vouched(
                    &g0,
                    &g1,
                    azinit::util::now() - 3_600,
                )),
            )
            .await
            .unwrap();
        store.set("trial/token-master-next", &g1.entry()).unwrap();
        // a database that refuses every write to blocks
        ctl.client
            .execute(
                "create trigger refuse_block_writes before update on blocks begin select raise(abort, 'refused by the test'); end",
                vec![],
            )
            .await
            .unwrap();
        let cfg = super::super::config::CtlConfig::default();
        let e = super::super::secrets::rotate_on(&cfg, "trial", &ctl, false, true, false)
            .await
            .expect_err("the signing was refused");
        assert!(format!("{e:#}").contains("refused by the test"), "{e:#}");
        assert_eq!(
            store.held("trial/token-master-next").as_deref(),
            Some(g1.entry().as_str()),
            "C1-2: `-next` was dropped before the signing was done"
        );
        let kept = MasterKey::parse_list(&store.held("trial/token-master").unwrap()).unwrap();
        assert_eq!(
            kept.iter().map(|m| m.gen).collect::<Vec<_>>(),
            [0],
            "the keychain keeps 0"
        );
        // and the lease was given back
        Operation::begin(&ctl, OpKind::TokenMaster, "")
            .await
            .expect("the lease was given back")
            .end()
            .await;
    });
}

/// C1-2: a resumed rotation refuses when Turso names a generation NEWER than the one it would
/// finish (another machine rotated meanwhile), before it signs or stores anything.
#[test]
fn c1_2_a_resumed_rotation_refuses_when_turso_has_a_newer_generation() {
    with_masters_in_store(|ctl, store| async move {
        let (g0, g1, g2) = (
            MasterKey::new(0, [3; 32]),
            MasterKey::new(1, [4; 32]),
            MasterKey::new(2, [5; 32]),
        );
        a_block_and_a_node(&ctl).await;
        ctl.ensure_generations(&g0).await.unwrap();
        let t = azinit::util::now() - 3_600;
        for row in [
            GenerationRow::vouched(&g0, &g1, t),
            GenerationRow::vouched(&g1, &g2, t + 60),
        ] {
            ctl.client
                .execute(INSERT_GENERATION, generation_args(&row))
                .await
                .unwrap();
        }
        // `next` as the run's own rotation stored it: the key and its public half, both of them
        // before the baseline
        super::super::keychain::set("trial/token-master-next", &g1.entry()).unwrap();
        assert!(
            store.held("trial/token-master-next.pub").is_some(),
            "the keyring stored next's public half beside it"
        );
        let (writes, before) = (store.writes(), store.items());
        let cfg = super::super::config::CtlConfig::default();
        let e = super::super::secrets::rotate_on(&cfg, "trial", &ctl, false, true, false)
            .await
            .expect_err("another machine rotated");
        assert_eq!(super::super::out::kind_of(&e), super::super::out::REFUSED);
        assert!(
            format!("{e:#}").contains("another machine rotated"),
            "{e:#}"
        );
        assert_eq!(
            stored_nothing(&store, writes, &before),
            Ok(()),
            "nothing was stored"
        );
        assert!(signed_by(&ctl, &[g0]).await, "nothing was signed");
    });
}

/// C1-2: the plan of the resumed finish says what it signs (it used to say only "store it").
#[test]
fn c1_2_the_plan_of_a_resumed_rotation_names_the_signing() {
    with_masters_in_store(|ctl, store| async move {
        let (g0, g1) = (MasterKey::new(0, [3; 32]), MasterKey::new(1, [4; 32]));
        a_block_and_a_node(&ctl).await;
        ctl.ensure_generations(&g0).await.unwrap();
        ctl.client
            .execute(
                INSERT_GENERATION,
                generation_args(&GenerationRow::vouched(
                    &g0,
                    &g1,
                    azinit::util::now() - 3_600,
                )),
            )
            .await
            .unwrap();
        super::super::keychain::set("trial/token-master-next", &g1.entry()).unwrap();
        assert!(
            store.held("trial/token-master-next.pub").is_some(),
            "the keyring stored next's public half beside it"
        );
        let (writes, before) = (store.writes(), store.items());
        let cfg = super::super::config::CtlConfig::default();
        let plan = super::super::secrets::rotate_on(&cfg, "trial", &ctl, false, false, true)
            .await
            .expect("a plan");
        assert!(plan.dry_run);
        assert!(
            plan.steps
                .iter()
                .any(|s| s.contains("sign every row the nodes trust")),
            "{:?}",
            plan.steps
        );
        assert_eq!(
            stored_nothing(&store, writes, &before),
            Ok(()),
            "a plan stores nothing"
        );
        assert!(!signed_by(&ctl, &[g1]).await, "a plan signs nothing");
    });
}

/// X-DELTA-TESTFIX-4, the negative control of "nothing was stored": the comparator holds for a key
/// store nothing touched and fails for every way a key store is written - a new secret, a changed
/// one, a removed one, the SAME value written again, a public half ALONE and a public half written
/// again (the last three are what the oracle "no secret changed" could not see).
#[test]
fn x_delta_testfix_4_nothing_stored_fails_for_anything_the_key_store_took() {
    fn held() -> Counting {
        let store = Counting::default();
        store.set("trial/token-master-next", "g1:x").unwrap();
        store.set("trial/token-master-next.pub", "p1").unwrap();
        store
    }
    let plants: [(&str, fn(&Counting)); 6] = [
        ("a new secret", |s: &Counting| {
            s.set("trial/jwt-seed", "s").unwrap()
        }),
        ("a changed secret", |s: &Counting| {
            s.set("trial/token-master-next", "g1:y").unwrap()
        }),
        ("a removed secret", |s: &Counting| {
            s.delete("trial/token-master-next").unwrap()
        }),
        ("the same value written again", |s: &Counting| {
            s.set("trial/token-master-next", "g1:x").unwrap()
        }),
        ("a public half alone", |s: &Counting| {
            s.set("trial/jwt-seed.pub", "p").unwrap()
        }),
        ("a public half written again", |s: &Counting| {
            s.set("trial/token-master-next.pub", "p1").unwrap()
        }),
    ];
    let store = held();
    let (writes, items) = (store.writes(), store.items());
    assert_eq!(
        stored_nothing(&store, writes, &items),
        Ok(()),
        "a key store nothing touched"
    );
    for (what, plant) in plants {
        let store = held();
        let (writes, items) = (store.writes(), store.items());
        plant(&store);
        let said = stored_nothing(&store, writes, &items).expect_err(what);
        assert!(said.contains("took 1 write"), "{what}: {said}");
    }
}

/// C1-2 / X-AR1-7: the activation's transaction holds only while the rotation's lease is this
/// run's. A run whose lease was taken over (it stalled, another run took it) activates nothing:
/// no generation row, no re-sealed block secret.
#[test]
fn x_ar1_7_the_activation_holds_only_while_the_rotation_s_lease_is_this_run_s() {
    with_masters_in_store(|ctl, _store| async move {
        let (g0, g1) = (MasterKey::new(0, [3; 32]), MasterKey::new(1, [4; 32]));
        a_block_and_a_node(&ctl).await;
        ctl.ensure_generations(&g0).await.unwrap();
        let op = Operation::begin(&ctl, OpKind::TokenMaster, "")
            .await
            .unwrap();
        // another run took the lease over
        ctl.client
            .execute(
                "update leases set holder = 'run-2' where name = 'token-master'",
                vec![],
            )
            .await
            .unwrap();
        let blocks = ctl.blocks().await.unwrap();
        let e = ctl
            .activate_generation(&g0, &g1, &blocks, &[1], azinit::util::now(), op.held())
            .await
            .expect_err("the lease is run-2's");
        assert_eq!(super::super::out::kind_of(&e), super::super::out::REFUSED);
        assert!(
            format!("{e:#}").contains("lease is not this run's"),
            "{e:#}"
        );
        let n = ctl
            .rows(
                "select count(*) as n from master_generations where gen = 1",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(
            n[0]["n"], "0",
            "a generation was activated under a lost lease"
        );
        op.end().await;
    });
}

/// REVIEW28 C1-3: `adoption` was "the root, dev, the variable, or no keychain note of an earlier
/// adoption". The note is per computer: a new Mac, a restored or reset keychain, or a keychain
/// read that failed (it warned and said none) adopted at the next rollout - every unsigned row a
/// Turso writer had planted was signed by the master and trusted by the nodes. Nothing about the
/// computer decides it now.
#[test]
fn c1_3_a_signing_run_without_a_note_adopts_nothing() {
    with_keys_db(never(), |ctl, store| async move {
        let g0 = master();
        a_block_and_a_node(&ctl).await;
        ctl.ensure_generations(&g0).await.unwrap();
        // what a Turso writer plants after the root: rows with no signature
        for sql in [
            "insert into node_config(key, value, version) values('planted', 'x', 1)",
            "insert into buckets(name, block_id, quota_bytes, created_at) values('planted-bucket', 1, 1, 1)",
            "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at) values('AKPLANTED', 'planted-bucket', 'x', 'rw', 1, 4102444800)",
            "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(1, 1, 'planted-node', 'p', 'p', 'x', 'x', 1)",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        let writes = store.writes();
        let signed = ctl.resign().await.expect("a signing run");
        for (what, sql) in [
            (
                "node_config",
                "select sig from node_config where key = 'planted'",
            ),
            (
                "buckets",
                "select sig from buckets where name = 'planted-bucket'",
            ),
            (
                "access_keys",
                "select sig from access_keys where id = 'AKPLANTED'",
            ),
            ("nodes", "select sig from nodes where name = 'planted-node'"),
        ] {
            let rows = ctl.client.query(sql, vec![]).await.unwrap();
            assert_eq!(
                rows.first().and_then(|r| r.opt_str("sig")),
                None,
                "C1-3: a signing run without a note signed the planted {what} row"
            );
        }
        assert!(
            signed.left >= 4,
            "the planted rows are counted as left: {signed:?}"
        );
        assert_eq!(store.writes(), writes, "no note is written either");
    });
}

/// C1-3: a keychain that cannot read the old note changes nothing: there is no note to read.
#[test]
fn c1_3_a_keychain_that_cannot_be_read_changes_nothing_about_the_adoption() {
    with_keys_db(never(), |ctl, store| async move {
        a_block_and_a_node(&ctl).await;
        ctl.ensure_generations(&master()).await.unwrap();
        ctl.client
            .execute(
                "insert into node_config(key, value, version) values('planted', 'x', 1)",
                vec![],
            )
            .await
            .unwrap();
        store.lock_up_item(Some("trial/rows-adopted"));
        ctl.resign()
            .await
            .expect("a signing run does not read a note");
        let rows = ctl
            .client
            .query("select sig from node_config where key = 'planted'", vec![])
            .await
            .unwrap();
        assert_eq!(rows.first().and_then(|r| r.opt_str("sig")), None);
    });
}

/// C1-3, the controls: the root's publication DOES adopt (the legitimate moment) and records it
/// as a signed `node_config` row; `AZLIN_ADOPT_ROWS=1` adopts in trial.
#[test]
fn c1_3_the_root_adopts_and_records_it_signed_and_the_variable_adopts_in_trial() {
    with_keys_db(never(), |ctl, _store| async move {
        a_block_and_a_node(&ctl).await;
        // a row from before the signatures
        ctl.client
            .execute(
                "insert into node_config(key, value, version) values('legacy', 'x', 1)",
                vec![],
            )
            .await
            .unwrap();
        let note = ctl
            .ensure_generations(&master())
            .await
            .unwrap()
            .expect("the root is published");
        assert!(!note.contains("could not be recorded"), "{note}");
        let legacy = ctl
            .client
            .query("select sig from node_config where key = 'legacy'", vec![])
            .await
            .unwrap();
        assert!(
            legacy.first().and_then(|r| r.opt_str("sig")).is_some(),
            "the root adopts the rows from before"
        );
        let recorded = ctl
            .client
            .query(
                "select value, sig from node_config where key = ?",
                args![ROWS_ADOPTED_KEY],
            )
            .await
            .unwrap();
        let r = recorded.first().expect("the adoption is recorded");
        assert!(r.opt_str("sig").is_some(), "signed");
        assert!(
            r.str("value").parse::<i64>().is_ok(),
            "when: {}",
            r.str("value")
        );
    });
    // the variable adopts in trial
    with_keys_db_vars(
        never(),
        &[("AZLIN_ADOPT_ROWS", "1".to_string())],
        |ctl, _store| async move {
            a_block_and_a_node(&ctl).await;
            ctl.ensure_generations(&master()).await.unwrap();
            ctl.client
                .execute(
                    "insert into node_config(key, value, version) values('late', 'x', 1)",
                    vec![],
                )
                .await
                .unwrap();
            ctl.resign().await.unwrap();
            let rows = ctl
                .client
                .query("select sig from node_config where key = 'late'", vec![])
                .await
                .unwrap();
            assert!(rows.first().and_then(|r| r.opt_str("sig")).is_some());
        },
    );
}

/// X-AR1-7: `block rekey` is one run per block. While another run holds the block's lease the
/// rekey is refused before it makes a key or writes the keychain; a run whose lease was taken over
/// between its plan and its transaction writes nothing.
#[test]
fn x_ar1_7_a_rekey_is_one_run_per_block_and_holds_only_under_its_lease() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let secret = |leaf: &str| secret_name("trial", &format!("block/b1/{leaf}"));
        // another run holds the block's lease
        let other = Operation::begin(&ctl, OpKind::BlockRekey, "b1")
            .await
            .unwrap();
        let writes = store.writes();
        let e = ctl
            .block_rekey(&block)
            .await
            .expect_err("the block is being rekeyed");
        assert!(format!("{e:#}").contains("held by another run"), "{e:#}");
        assert_eq!(store.writes(), writes, "a refused rekey wrote the keychain");
        assert!(store.held(&secret("box-secret-next")).is_none());
        other.end().await;
        // a run whose lease was taken over before its transaction
        let mine = Operation::begin(&ctl, OpKind::BlockRekey, "b1")
            .await
            .unwrap();
        ctl.client
            .execute(
                "update leases set holder = 'run-2' where name = 'block-rekey:b1'",
                vec![],
            )
            .await
            .unwrap();
        let e = ctl
            .block_rekey_under(&block, &mine)
            .await
            .expect_err("the lease is run-2's");
        assert!(
            format!("{e:#}").contains("lease is not this run's"),
            "{e:#}"
        );
        let now = ctl.block_by_name("b1").await.unwrap();
        assert_eq!(
            now.box_pubkey, block.box_pubkey,
            "the block's key changed under a lost lease"
        );
        assert_eq!(
            store.held(&secret("box-secret")).as_deref(),
            Some(key.to_b64().as_str())
        );
        mine.end().await;
        // the rekey itself goes when nobody else is at it (run-2's lease is gone)
        ctl.client
            .execute("delete from leases where name = 'block-rekey:b1'", vec![])
            .await
            .unwrap();
        ctl.block_rekey(&block).await.expect("the rekey");
    });
}

// ---- RF22 / X-AR1-6, X-AR1-7: rollouts, rollbacks and restores hold a lease ---------------------

/// An active image at `version` covering a hardware profile (the image gate of a rollout), with
/// the profile named by node `n1`; the profile's slug.
async fn an_active_image(ctl: &Ctl, version: &str) -> String {
    for t in ["image_profiles_match", "image_profiles_confirmed"] {
        ctl.client
            .execute(&format!("drop trigger if exists {t}"), vec![])
            .await
            .unwrap();
    }
    let slug = super::super::profiles::slugs()[0].to_string();
    super::super::profiles::register(ctl, std::slice::from_ref(&slug), false)
        .await
        .unwrap();
    ctl.client
        .execute(
            "insert into images(image_slug, version, arch, cpu_baseline, kernel_size, kernel_sha256, manifest, manifest_sha256, state, uploaded_at, uploaded_by, verified_at, activated_at) values('generic-x86-v1', ?, 'x86', 'v1', 1, 'k', 'm', 'ms', 'active', 1, 'key', 1, 1)",
            args![version],
        )
        .await
        .unwrap();
    let id = ctl
        .client
        .query("select id from images where version = ?", args![version])
        .await
        .unwrap()
        .first()
        .map(|r| r.i64("id"))
        .unwrap();
    ctl.client
        .execute(
            "insert into image_profiles(image_id, slug, devices_sha256) values(?, ?, 'd')",
            args![id, slug.clone()],
        )
        .await
        .unwrap();
    let n1 = ctl.node_by_name("n1").await.unwrap();
    let wanted = Some(slug.clone());
    ctl.node_change(n1.id, |n| n.profile = wanted.clone())
        .await
        .unwrap();
    slug
}

async fn desired_release(ctl: &Ctl) -> Option<String> {
    ctl.client
        .query(
            "select desired_release from nodes where name = 'n1'",
            vec![],
        )
        .await
        .unwrap()
        .first()
        .and_then(|r| r.opt_str("desired_release"))
}

/// X-AR1-6: a rollout signs every row the nodes trust with the keychain's generation; a rotation
/// that retires one meanwhile would leave rows signed by the generation it retires. The rollout
/// refuses to start beside a rotation - before it signs or sets anything - and runs once the
/// rotation ended. (A planted unsigned row, which `AZLIN_ADOPT_ROWS=1` would let a signing run
/// sign, shows whether the signing ran.)
#[test]
fn x_ar1_6_a_rollout_does_not_start_beside_a_rotation_and_signs_nothing() {
    with_keys_db_vars(
        never(),
        &[("AZLIN_ADOPT_ROWS", "1".to_string())],
        |ctl, _store| async move {
            crate::ctx::set_var("AZLIN_TURSO_URL", &ctl.url);
            a_block_and_a_node(&ctl).await;
            an_active_image(&ctl, "v2").await;
            ctl.ensure_generations(&master()).await.unwrap();
            // n1's heartbeat: ready, nothing to repair. The rollout's gate waits for it (two minutes,
            // then "stopping here" with nothing set), and a node nobody heard keeps it closed
            let n1 = ctl.node_by_name("n1").await.unwrap();
            let now = azlin_proto::control::DB_NOW_SQL;
            ctl.client
                .execute(
                    &format!(
                        "insert into node_status (node_id, ready, missing_pieces, received_at, reported_at) values ({}, 1, 0, {now}, {now})",
                        n1.id
                    ),
                    vec![],
                )
                .await
                .unwrap();
            ctl.client
                .execute(
                    "insert into node_config(key, value, version) values('planted', 'x', 1)",
                    vec![],
                )
                .await
                .unwrap();
            let signed = |ctl: &Ctl| {
                let c = ctl.client.clone();
                async move {
                    c.query("select sig from node_config where key = 'planted'", vec![])
                        .await
                        .unwrap()
                        .first()
                        .and_then(|r| r.opt_str("sig"))
                        .is_some()
                }
            };
            let rotation = Operation::begin(&ctl, OpKind::TokenMaster, "")
                .await
                .unwrap();
            let e = super::super::release::rollout(&ctl, "v2", None, false, true, None)
                .await
                .expect_err("a rollout beside a rotation");
            assert!(format!("{e:#}").contains("does not run beside"), "{e:#}");
            assert_eq!(desired_release(&ctl).await, None, "X-AR1-6: a node was set");
            assert!(
                !signed(&ctl).await,
                "X-AR1-6: the rollout signed beside a rotation"
            );
            rotation.end().await;
            // once the rotation ended it goes (the first node, --no-wait), signs, and lets go
            let a = super::super::release::rollout(&ctl, "v2", None, false, true, None)
                .await
                .expect("a rollout");
            assert_eq!(a.result["complete"], false);
            assert_eq!(desired_release(&ctl).await.as_deref(), Some("v2"));
            assert!(signed(&ctl).await, "the signing ran");
            Operation::begin(&ctl, OpKind::Rollout, "")
                .await
                .expect("the rollout gave its lease back")
                .end()
                .await;
        },
    );
}

/// X-AR1-7: a second rollout of the environment is refused while another holds the lease, before
/// it sets anything.
#[test]
fn x_ar1_7_a_second_rollout_is_refused_while_another_holds_the_lease() {
    with_keys_db(never(), |ctl, _store| async move {
        crate::ctx::set_var("AZLIN_TURSO_URL", &ctl.url);
        a_block_and_a_node(&ctl).await;
        an_active_image(&ctl, "v2").await;
        let first = Operation::begin(&ctl, OpKind::Rollout, "").await.unwrap();
        let e = super::super::release::rollout(&ctl, "v2", None, false, true, None)
            .await
            .expect_err("another rollout holds the lease");
        assert!(format!("{e:#}").contains("held by another run"), "{e:#}");
        assert_eq!(desired_release(&ctl).await, None);
        first.end().await;
    });
}

/// X-AR1-7: a rollback does not wait for the rollout it is the way out of. It takes the lease
/// over; the rollout finds it gone at its next proof and sets no more.
#[test]
fn x_ar1_7_a_rollback_takes_the_lease_from_a_running_rollout() {
    with_keys_db(never(), |ctl, _store| async move {
        crate::ctx::set_var("AZLIN_TURSO_URL", &ctl.url);
        a_block_and_a_node(&ctl).await;
        an_active_image(&ctl, "v1").await;
        let rollout = Operation::begin(&ctl, OpKind::Rollout, "").await.unwrap();
        rollout
            .own(&ctl, Vec::new())
            .await
            .expect("the rollout holds it");
        let ops = super::super::ops::Ops {
            ctl: Ctl::with_token(&ctl.url, None, "trial"),
            env: "trial".into(),
            cfg: super::super::config::CtlConfig::default(),
            http: super::super::testing::http_client(),
            down_secs: azlin_proto::units::Secs::new(30),
        };
        let a = super::super::release::rollback(&ops, "v1", None, None, false, true)
            .await
            .expect("the rollback goes");
        assert!(a.done);
        assert_eq!(desired_release(&ctl).await.as_deref(), Some("v1"));
        match rollout.own(&ctl, Vec::new()).await {
            Err(super::super::operation::Lost::Taken(name)) => assert_eq!(name, "rollout"),
            other => panic!("the rollout still holds a lease a rollback took: {other:?}"),
        }
        rollout.end().await;
        // the rollback gave the lease back: nothing holds "rollout" now
        Operation::begin(&ctl, OpKind::Rollout, "")
            .await
            .expect("free")
            .end()
            .await;
    });
}

// ---- WO-7, C1-8, TR27-R2 ---------------------------------------------------------------------------

/// REVIEW28 WO-7: `log_done` retries a row whose answer was lost, and the first attempt had
/// landed: the same line stood in the trail twice. The retry asks first, by the hashes of the rows
/// the earlier attempts tried to append, and appends nothing when one stands.
#[test]
fn wo_7_a_log_row_whose_answer_was_lost_is_not_appended_twice() {
    use super::super::faulty_db_tests::{lose_once, with_db_faults};
    let store = Arc::new(Counting::default());
    let keys = Arc::new(Keyring::new(store));
    let dir = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master().entry())];
    with_db_faults(
        dir.path(),
        "trial",
        &vars,
        never(),
        lose_once("insert into rollout_log"),
        Some(keys),
        |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let warning = ctl.log_done("ctl", "wo7-test", Some("done")).await;
            assert_eq!(
                warning, None,
                "the row went in, the answer did not come back"
            );
            let rows = ctl
                .rows(
                    "select count(*) as n from rollout_log where action = 'wo7-test'",
                    vec![],
                )
                .await
                .unwrap();
            assert_eq!(
                rows[0]["n"], "1",
                "WO-7: the retry of a lost answer appended the line again"
            );
            // a second, ordinary row follows the first in the chain
            assert_eq!(ctl.log_done("ctl", "wo7-next", None).await, None);
            let chain = ctl
                .rows(
                    "select prev_hash, hash from rollout_log order by id",
                    vec![],
                )
                .await
                .unwrap();
            assert_eq!(chain.len(), 2);
            assert_eq!(chain[1]["prev_hash"], chain[0]["hash"]);
        },
    );
}

/// WO-7, the other direction: an attempt that failed BEFORE it applied (the database refused it) is
/// tried again, and the row stands once.
#[test]
fn wo_7_an_attempt_the_database_refused_is_tried_again() {
    with_keys_db(
        super::super::faulty_db_tests::fail_once("insert into rollout_log"),
        |ctl, _store| async move {
            ctl.apply_schema().await.unwrap();
            assert_eq!(ctl.log_done("ctl", "wo7-retry", None).await, None);
            let rows = ctl
                .rows(
                    "select count(*) as n from rollout_log where action = 'wo7-retry'",
                    vec![],
                )
                .await
                .unwrap();
            assert_eq!(rows[0]["n"], "1");
        },
    );
}

/// REVIEW28 C1-8: `key_create` signed with `token_master().ok()`, so a keychain that could not
/// give the master stored the long-lived key unsigned and said created (the nodes refuse it). It
/// makes no key now, and says why.
#[test]
fn c1_8_a_long_lived_key_is_signed_or_not_made() {
    with_masters_in_store_no_burst(|ctl, store| async move {
        use azlin_proto::units::{ByteSize, Days, Secs};
        a_block_and_a_node(&ctl).await;
        let block = ctl.block_by_name("b1").await.unwrap();
        let bucket = ctl
            .bucket_create("bk", &block, ByteSize::gib(1), false, Days::new(14))
            .await
            .unwrap();
        store.lock_up_item(Some("trial/token-master"));
        let e = ctl
            .key_create(&bucket, &block, Perms::Rw, Secs::hours(1))
            .await
            .expect_err("C1-8: the master could not be read");
        let said = format!("{e:#}");
        assert!(said.contains(LOCKED), "{said}");
        assert!(
            !said.contains("azctl init"),
            "a failed read sends nobody to make a master: {said}"
        );
        let n = ctl
            .rows("select count(*) as n from access_keys", vec![])
            .await
            .unwrap();
        assert_eq!(n[0]["n"], "0", "C1-8: an unsigned key was stored");
        store.lock_up_item(None);
        ctl.key_create(&bucket, &block, Perms::Rw, Secs::hours(1))
            .await
            .expect("with the master readable");
        let signed = ctl
            .rows(
                "select count(*) as n from access_keys where sig is not null",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(signed[0]["n"], "1");
    });
}

/// C1-8, the read behind it: `token_masters` tells a keychain that holds no master from one that
/// could not be read.
#[test]
fn c1_8_the_token_masters_tell_not_held_from_not_read() {
    with_masters_in_store_no_burst(|ctl, store| async move {
        assert_eq!(ctl.token_masters().unwrap().len(), 1);
        store.lock_up_item(Some("trial/token-master"));
        let e = ctl.token_masters().expect_err("not read");
        assert_eq!(super::super::out::kind_of(&e), super::super::out::FAILED);
        assert!(format!("{e:#}").contains(LOCKED));
        store.lock_up_item(None);
        let fresh = Ctl::with_token("libsql://127.0.0.1:1?tls=0", None, "other");
        let e = fresh
            .token_masters()
            .expect_err("none held for another environment");
        assert_eq!(
            super::super::out::kind_of(&e),
            super::super::out::NOT_CONFIGURED
        );
        assert!(format!("{e:#}").contains("azctl init"));
    });
}

/// TR27-R2: a merge left `node_add_at`'s doc comment and its `#[allow(clippy::too_many_arguments)]`
/// above `kept_seed`, so the 14-argument function carried neither. They are on `node_add_at`.
#[test]
fn tr27_r2_node_add_at_carries_its_own_doc_and_allow() {
    let src = include_str!("control.rs");
    let lines: Vec<&str> = src.lines().collect();
    let at = |needle: &str| {
        lines
            .iter()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("control.rs has no `{needle}`"))
    };
    let before = |i: usize| lines[i.saturating_sub(8)..i].join("\n");
    let node_add_at = before(at("pub async fn node_add_at("));
    assert!(
        node_add_at.contains("#[allow(clippy::too_many_arguments)]")
            && node_add_at.contains("`beyond_layout`"),
        "node_add_at has not its doc comment and its allow:\n{node_add_at}"
    );
    let kept_seed = before(at("pub fn kept_seed("));
    assert!(
        !kept_seed.contains("#[allow(clippy::too_many_arguments)]")
            && !kept_seed.contains("`beyond_layout`"),
        "kept_seed carries node_add_at's allow or doc:\n{kept_seed}"
    );
}

/// B4-8: `secrets add-recipient` tells the servers. node_config's `backup_recipients` is the repo's
/// set, signed by the token master and at a higher version after each change, and the set a server
/// makes of the row is the one the repo opens with (before, the row did not exist and node.toml's
/// list - written once at provisioning - was the only source).
#[test]
fn b4_8_the_servers_are_told_the_repos_recipients_in_a_signed_row() {
    use azinit::s3d::turso_export::{recipients_of, Source, RECIPIENTS_KEY};
    with_keys_db(never(), |ctl, _store| async move {
        ctl.apply_schema().await.unwrap();
        let mut cfg = super::super::config::CtlConfig::default();
        let init = super::super::secrets::init(&mut cfg, true).expect("secrets init --local");
        let own = init.public_key.clone();
        let read = || async {
            let rows = ctl
                .client
                .query(
                    "select value, version, sig from node_config where key = ?",
                    args![RECIPIENTS_KEY],
                )
                .await
                .unwrap();
            let r = rows.first().expect("the row is there");
            (r.str("value"), r.i64("version"), r.opt_str("sig"))
        };
        let row = super::super::secrets::publish_recipients(&cfg, &ctl)
            .await
            .expect("published");
        assert_eq!(row, own);
        let (value, v1, sig) = read().await;
        assert_eq!(value, own);
        let signed = |value: &str, version: i64, sig: Option<&str>| {
            rowsig::signed_by_any(
                &[master()],
                &rowsig::config_msg(RECIPIENTS_KEY, value, version),
                sig,
            )
        };
        assert!(signed(&value, v1, sig.as_deref()), "signed: {sig:?}");
        // a recipient added: the row follows, at a higher version, still signed
        let other = super::super::secrets::Identity::generate().public();
        super::super::secrets::add_recipient(&cfg, &other).expect("add");
        super::super::secrets::publish_recipients(&cfg, &ctl)
            .await
            .expect("published again");
        let (value, v2, sig) = read().await;
        assert_eq!(value, format!("{own},{other}"));
        assert!(v2 > v1, "{v1} -> {v2}");
        assert!(signed(&value, v2, sig.as_deref()), "signed: {sig:?}");
        // what a server makes of it: both recipients, from the row, whatever node.toml says
        let (keys, source) = recipients_of(&[], Some(&value)).expect("a server's recipients");
        assert_eq!((keys.len(), source), (2, Source::Row));
    });
}

/// B4-8: `add-recipient` and `remove-recipient` change the repo first and then tell the servers. With
/// no control database set up there is no server to tell (a note, not a failure: the first recipient
/// added at setup time must not fail the command); with one that cannot be reached the repo stays
/// changed, the run fails, and the error document names what was done and the one command that
/// writes the row.
#[test]
fn b4_8_telling_the_servers_fails_loudly_only_where_a_control_database_exists() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let (_run, _entered) = run_in(&store, dir.path());
    let mut cfg = super::super::config::CtlConfig::default();
    let init = super::super::secrets::init(&mut cfg, true).expect("secrets init --local");
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    // no Turso URL for the environment: nothing to tell, said
    rt.block_on(super::super::tell_the_servers_the_recipients(&cfg, "trial"))
        .expect("no control database: no server to tell");
    // a control database nobody listens on: the repo is changed, the servers were not told
    cfg.set("envs.trial.turso_url", "libsql://127.0.0.1:1?tls=0")
        .expect("the URL");
    let e = rt
        .block_on(super::super::tell_the_servers_the_recipients(&cfg, "trial"))
        .expect_err("a control database that does not answer");
    let body = super::super::out::error_body(&e).error;
    assert!(
        body.completed
            .iter()
            .any(|c| c.contains("recipients are changed and committed")),
        "{:?}",
        body.completed
    );
    assert_eq!(
        body.next,
        Some(format!(
            "azctl node-config backup_recipients '{}'",
            init.public_key
        ))
    );
    assert!(
        format!("{e:#}").contains("the servers were not told"),
        "{e:#}"
    );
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
/// `random_bytes(`, `new_token(`), STORES one (the keychain's or the secrets repo's `set`,
/// `set_if_absent`, `update_required`, the seal's `put`, `create` and `replace`, the rotation's
/// `keep`, a node's `set_pending`) and reads what is stored LENIENTLY - `keychain::get`, its new
/// name `keychain::get_lenient`, `keychain::public`, `secrets::get`, a bare `get(`, the wrappers
/// that fold a failed read into none (`map_key`, `own_anchor`, `jwt_seed`, `pending_token`,
/// `.token_master_next()`): the shape of every creator that made a key over one it could not read
/// (X-DELTA-OPS-CMD-25; the admin token a node rotation mints is one, WO-8). A creator reads with
/// `keychain::read` / `keychain::seen` / `secrets::read` / `pending_token_read` and matches Absent,
/// Failed and Found, or goes through `keychain::kept_or_made`, which stores nothing a lenient
/// function can see. (X-DELTA-STRUCT-KIT-9: the gate knew only the old writers and the old name,
/// so a creator that read with `get_lenient` and wrote with `put` or `create` was no creator here.)
fn creators_on_lenient_reads(code: &str) -> Vec<usize> {
    let (spans, _) = lex_spans(code);
    let toks: Vec<Tok> = spans.iter().map(|(t, _)| t.clone()).collect();
    let mut out = Vec::new();
    for i in 0..toks.len() {
        if !toks[i].is_ident("fn") || !matches!(toks.get(i + 1), Some(Tok::Ident(_))) {
            continue;
        }
        let body = &toks[i..item_end(&toks, i)];
        let makes = calls(body, "generate")
            || calls(body, "random_vec")
            || calls(body, "random_bytes")
            || calls(body, "new_token");
        let stores = path_call(body, "keychain", "set")
            || path_call(body, "keychain", "put")
            || path_call(body, "keychain", "create")
            || path_call(body, "keychain", "replace")
            || path_call(body, "secrets", "set")
            || path_call(body, "secrets", "set_if_absent")
            || path_call(body, "secrets", "update_required")
            || calls(body, "set_pending")
            || ["keep", "set", "set_if_absent", "update_required"]
                .iter()
                .any(|f| free_call(body, f));
        let lenient = path_call(body, "keychain", "get")
            || path_call(body, "keychain", "get_lenient")
            || path_call(body, "keychain", "public")
            || path_call(body, "secrets", "get")
            || free_call(body, "get")
            || calls(body, "map_key")
            || calls(body, "own_anchor")
            || calls(body, "jwt_seed")
            || calls(body, "pending_token")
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
            // an admin token minted over a pending one that did not read (WO-8)
            "let new = new_token();\nif pending_token(env, n).is_none() {\n    set_pending(env, n, Some(&new))?;\n}"
                .to_string(),
            // the seal's writers are stores too, and the lenient read has a new name (KIT-9)
            "let k = BoxKey::generate();\nif keychain::get_lenient(\"n\").is_none() {\n    keychain::put(\"n\", \"the n\", &k.to_b64()).unwrap();\n}"
                .to_string(),
            "let k = Seed::generate();\nlet had = keychain::get(\"n\");\nkeychain::create(none, \"n\", &k.to_b64())?;"
                .to_string(),
            "let k = BoxKey::generate();\nlet old = keychain::get_lenient(\"n\");\nkeychain::replace(&there, \"n\", &k.to_b64())?;"
                .to_string(),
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
            // the pending admin token read three ways before another is made (WO-8)
            "let new = new_token();\nif pending_token_read(env, n)?.is_none() {\n    set_pending(env, n, Some(&new))?;\n}"
                .to_string(),
            // the seal's own creator: a strict read, then `create` through its Absent
            "match keychain::seen(\"n\", \"the n\")? {\n    Seen::Absent(none) => {\n        keychain::create(none, \"n\", &Seed::generate().to_b64())?;\n    }\n    Seen::Found(..) => {}\n}"
                .to_string(),
            // a lenient read beside a `put` that makes nothing is a display with a chosen value
            "let shown = keychain::get_lenient(\"n\");\nkeychain::put(\"n\", \"the n\", &typed)?;"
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

/// X-DELTA-OPS-CMD-32: the plan of a rollback names every node it rolls back, with the version
/// (the old code set `destructive` by hand and listed no target); a rollback of no node destroys
/// nothing and is no destructive plan.
#[test]
fn x_delta_ops_cmd_32_the_rollback_plan_names_each_node_it_rolls_back() {
    with_keys_db(never(), |ctl, _store| async move {
        crate::ctx::set_var("AZLIN_TURSO_URL", &ctl.url);
        a_block_and_a_node(&ctl).await;
        an_active_image(&ctl, "v1").await;
        let ops = super::super::ops::Ops {
            ctl: Ctl::with_token(&ctl.url, None, "trial"),
            env: "trial".into(),
            cfg: super::super::config::CtlConfig::default(),
            http: super::super::testing::http_client(),
            down_secs: azlin_proto::units::Secs::new(30),
        };
        let plan = super::super::release::rollback(&ops, "v1", None, None, true, true)
            .await
            .expect("a plan");
        assert!(plan.dry_run && plan.is_destructive(), "{plan:?}");
        assert!(!plan.targets().is_empty(), "{plan:?}");
        for t in plan.targets() {
            assert_eq!(t.kind, super::super::target::TargetKind::Node);
            assert!(t.words.contains("n1") && t.words.contains("v1"), "{t:?}");
        }
    });
}

// ---- ARCH29 C4 (W4b, control.rs): every write of a key goes through the witness of a strict read ----

/// A block row naming `key`, for the tests that start from a stopped run.
async fn block_row_naming(ctl: &Ctl, key: &BoxKey) -> super::super::signed::Signed<Block> {
    ctl.client
        .execute(
            "insert into blocks(name, endpoint, box_pubkey, k, m, backend, created_at) values('b1', 'http://b1.test', ?, 2, 1, 'local', 1)",
            args![key.public_b64()],
        )
        .await
        .unwrap();
    crate::ctl::faulty_db_tests::sign_rows(ctl).await;
    ctl.block_by_name("b1").await.unwrap()
}

/// `block create` writes the box secret of the new block through `keychain::put`: a keychain that
/// cannot read that entry stops the run after its row (the key stays kept as
/// `box-secret-pending`, and the run again finishes the block), where the blind `set` wrote the
/// key, deleted the pending one and went on over an entry nobody had read.
#[test]
fn arch29_c4_block_create_stops_when_the_box_secret_cannot_be_read_and_keeps_the_pending_key() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let secret = |leaf: &str| secret_name("trial", &format!("block/b1/{leaf}"));
        store.lock_up_item(Some(&secret("box-secret")));
        let e = failed(
            ctl.block_create("b1", "http://b1.test", 2, 1, "local")
                .await,
            "the box secret cannot be read",
        );
        let said = format!("{e:#}");
        assert!(
            said.contains(LOCKED) && said.contains("box-secret-pending"),
            "{said}"
        );
        assert_eq!(count(&ctl, "blocks").await, 1, "the row is in");
        let pending = store
            .held(&secret("box-secret-pending"))
            .expect("the key is still kept as pending");
        assert!(
            store.held(&secret("box-secret")).is_none(),
            "nothing was written over an entry that did not read"
        );
        // the entry reads again: the run finishes the block with the key the row names
        store.lock_up_item(None);
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .expect("finished");
        assert_eq!(key.to_b64(), pending);
        assert_eq!(block.box_pubkey, key.public_b64());
        assert!(
            store.held(&secret("box-secret-pending")).is_none(),
            "promoted"
        );
        assert_eq!(
            store.held(&secret("box-secret")).as_deref(),
            Some(pending.as_str())
        );
    });
}

/// `finish_rekey` promotes a kept key through `put` and removes it through the proof of what it
/// read: a box secret that cannot be read leaves the next key where it is (the old code wrote the
/// next key over it and deleted it, blind), and the read that works finishes it.
#[test]
fn arch29_c4_finish_rekey_keeps_the_next_key_when_the_box_secret_cannot_be_read() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let old = BoxKey::generate();
        let next = BoxKey::generate();
        let secret = |leaf: &str| secret_name("trial", &format!("block/b1/{leaf}"));
        store.set(&secret("box-secret"), &old.to_b64()).unwrap();
        store
            .set(&secret("box-secret-next"), &next.to_b64())
            .unwrap();
        let block = block_row_naming(&ctl, &next).await;
        store.lock_up_item(Some(&secret("box-secret")));
        let e = ctl
            .finish_rekey(&block)
            .expect_err("the box secret cannot be read");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        assert_eq!(
            store.held(&secret("box-secret-next")).as_deref(),
            Some(next.to_b64().as_str()),
            "the run's key is still kept as next"
        );
        assert_eq!(
            store.held(&secret("box-secret")).as_deref(),
            Some(old.to_b64().as_str()),
            "nothing was written over what did not read"
        );
        store.lock_up_item(None);
        ctl.finish_rekey(&block).expect("finished");
        assert_eq!(
            store.held(&secret("box-secret")).as_deref(),
            Some(next.to_b64().as_str())
        );
        assert!(store.held(&secret("box-secret-next")).is_none());
    });
}

/// `node add` keeps the node's admin token through `put` too: a keychain that cannot read that
/// entry stops the run after the row, the seed stays kept, and the run again finishes the node
/// with that seed and writes the token (the blind `set` went on over an entry nobody read).
#[test]
fn arch29_c4_node_add_stops_when_the_admin_token_cannot_be_read_and_the_run_again_finishes() {
    with_keys_db(never(), |ctl, store| async move {
        ctl.apply_schema().await.unwrap();
        let (block, key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let token = secret_name("trial", "node/n1/admin-token");
        let pending = secret_name("trial", "node/n1/seed-pending");
        store.lock_up_item(Some(&token));
        let e = failed(
            add_n1(&ctl, &block, &key).await,
            "the admin token cannot be read",
        );
        let said = format!("{e:#}");
        assert!(
            said.contains(LOCKED) && said.contains("admin token"),
            "{said}"
        );
        assert_eq!(count(&ctl, "nodes").await, 1, "the row is in");
        let seed = store.held(&pending).expect("the seed stays kept");
        assert!(
            store.held(&token).is_none(),
            "no token over an entry that did not read"
        );
        store.lock_up_item(None);
        let (node, toml) = add_n1(&ctl, &block, &key).await.expect("finished");
        assert_eq!(toml.seed.to_b64(), seed);
        assert_eq!(toml.seed.public_keys().0, node.sign_pubkey);
        assert!(store.held(&token).is_some(), "the token is kept now");
    });
}

/// `node_toml_written` removes the kept seed through the proof of what it read: a keychain that
/// cannot read it leaves the seed in place (said), where the blind delete removed it though nothing
/// had said it was there; the read that works removes it.
#[test]
fn arch29_c4_node_toml_written_removes_the_kept_seed_only_after_reading_it() {
    with_keys_db(never(), |ctl, store| async move {
        let pending = secret_name("trial", "node/n1/seed-pending");
        store.set(&pending, &Seed::generate().to_b64()).unwrap();
        store.lock_up_item(Some(&pending));
        ctl.node_toml_written("n1");
        assert!(
            store.held(&pending).is_some(),
            "a seed that could not be read is not removed"
        );
        store.lock_up_item(None);
        ctl.node_toml_written("n1");
        assert!(store.held(&pending).is_none(), "the kept seed goes");
        // none kept: nothing to remove, nothing written
        let writes = store.writes();
        ctl.node_toml_written("n1");
        assert_eq!(store.writes(), writes);
    });
}
