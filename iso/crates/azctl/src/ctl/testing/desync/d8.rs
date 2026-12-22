//! D8 (ARCH29 9.10.10): node-signed rows are deleted or forged. Must hold: readers verify the signature and
//! ignore forgeries; missing heartbeats raise the alert (`planning/architecture.md` 4.1: "node-written rows are
//! signed by the node. An unsigned `node_status` could hide lost redundancy from the watcher"; a node token
//! writes every row of a table its role writes, so the row's own signature is the only thing that tells the
//! leader's record from another node's).
//!
//! Today's node-signed rows are the five tables `authority::TABLES` marks `NodeSigned` (a column
//! [`azlin_proto::q::signed_of`] answers true for) and the heartbeat, `node_status`, which is `Advisory`: not
//! signed yet (the target signs it, 4.1). The kit's `NodeWritten`/`Verifier` pair (`azlin-proto/src/q.rs`) has
//! no production verifier yet, so a reader's check is the row's own `verify`, as the code has it.

use azinit::s3d::map::MapState;
use azlin_proto::alerts::{self, Alert};
use azlin_proto::keys::Seed;
use azlin_proto::nodesig;
use azlin_proto::placement::sign::MapKey;
use azlin_proto::units::UnixSecs;
use azlin_proto::watcher;

use super::d7::{history_with, T0};
use super::*;

/// The bytes a record says, sealed to the block's key as the leader seals them.
fn sealed(c: &Cluster, bytes: &str) -> String {
    azlin_proto::keys::seal_to_b64(&c.block.box_pubkey, bytes.as_bytes()).expect("a sealed number")
}

/// A `bucket_frozen` row as the leader records it (`status.rs` `frozen_stmts`), signed with `seed` as node
/// `node`.
async fn record(c: &Cluster, seed: &Seed, node: u64, bucket: &str, bytes: &str, at: i64) {
    let stmt = nodesig::frozen_insert(seed, node, bucket, &sealed(c, bytes), UnixSecs::new(at));
    c.ctl
        .client
        .execute_many(&[stmt])
        .await
        .expect("a frozen record");
}

/// D8, a read-only bucket's bytes at its freeze (`bucket_frozen`, a `fleet` table in 4.1 where node-written rows are signed by the node: written by the block's leader, one row per
/// bucket, signed by that node, read by the whole block): the node counts a row only when a node of the
/// cluster signed it - not an unsigned row, not one with a signature that is not a signature, not one signed
/// with a key the cluster does not list, not one that names another node, not one whose bytes were swapped
/// under a good signature. A node token writes every row of the table, so the signature is all that tells the
/// leader's record from another node's: `Control::install` judges every poll with [`nodesig::judge_frozen`]
/// (X-DELTA-SCHEMA-MONEY2-28; it counted all five forged rows before), keeps the verified rows only in what the
/// leader reads as recorded, and names the buckets of the refused ones for the leader to rewrite (X-AR2-A9).
/// The genuine row is counted, so the test fails exactly on the forged ones and names them.
#[test]
fn d8_a_node_counts_a_frozen_record_only_when_a_node_of_the_cluster_signed_it() {
    world(|master| async move {
        let t = Turso::start(1, false).await;
        let c = Cluster::make(&t, &master).await;
        let node = c.node(&t, None);
        let at = azinit::util::now();
        for name in ["bk2", "bk3", "bk4", "bk5", "bk6"] {
            c.ctl
                .bucket_create(name, &c.block, ByteSize::gib(1), false, Days::new(14))
                .await
                .expect("a bucket");
        }
        let id = c.toml.node_id;
        record(&c, &c.toml.seed, id, "bk1", "4096", at).await;
        // forged by a node token (any node token writes any row of the table)
        let raw = t.client(Some(t.node_token("n2")));
        raw.execute(
            "insert into bucket_frozen(bucket, sealed, at) values(?, ?, ?)",
            args!["bk2", sealed(&c, "1"), at],
        )
        .await
        .expect("an unsigned row");
        raw.execute(
            "insert into bucket_frozen(bucket, sealed, at, node_id, sig) values(?, ?, ?, ?, ?)",
            args![
                "bk3",
                sealed(&c, "2"),
                at,
                i64::try_from(id).expect("an id"),
                "AAAA"
            ],
        )
        .await
        .expect("a row with no signature");
        let attacker = Seed([77; 32]);
        let stmts = [
            nodesig::frozen_insert(&attacker, id, "bk4", &sealed(&c, "3"), UnixSecs::new(at)),
            nodesig::frozen_insert(
                &c.toml.seed,
                id + 1,
                "bk5",
                &sealed(&c, "4"),
                UnixSecs::new(at),
            ),
        ];
        raw.execute_many(&stmts).await.expect("two signed rows");
        record(&c, &c.toml.seed, id, "bk6", "5", at).await;
        raw.execute(
            "update bucket_frozen set sealed = ? where bucket = 'bk6'",
            args![sealed(&c, "6")],
        )
        .await
        .expect("swapped bytes");

        node.poll_once().await.expect("a poll");
        let st = node.get();
        assert_eq!(
            st.frozen_bytes("bk1"),
            Some(4096),
            "the leader's own record counts"
        );
        let forged = [
            ("bk2", "unsigned"),
            ("bk3", "a bad signature"),
            ("bk4", "signed with a key the cluster does not list"),
            ("bk5", "names another node"),
            ("bk6", "bytes swapped under a good signature"),
        ];
        let counted: Vec<&str> = forged
            .into_iter()
            .filter(|(bucket, _)| st.frozen_bytes(bucket).is_some())
            .map(|(_, why)| why)
            .collect();
        assert!(
            counted.is_empty(),
            "the node counted forged records: {counted:?}"
        );
        // what the leader reads as recorded is the verified rows alone, and the refused ones are named for it to rewrite
        let recorded: Vec<&str> = forged
            .into_iter()
            .map(|(bucket, _)| bucket)
            .filter(|bucket| st.snap.frozen_recorded(bucket))
            .collect();
        assert!(
            recorded.is_empty(),
            "a forged row is no record: {recorded:?}"
        );
        assert!(st.snap.frozen_recorded("bk1"), "the genuine one is");
        let mut refused = st.frozen_refused.clone();
        refused.sort();
        assert_eq!(refused, ["bk2", "bk3", "bk4", "bk5", "bk6"]);
    });
}

/// D8, the signer is a node of ANOTHER block (2.16: one metadata group per cluster, whose leader stands in any block, signs the freeze
/// records of every bucket and is no row of this block's `nodes`): the signed cluster map lists every server with its identity key
/// (`map_pins`: the operator's map key vouches for it as the `nodes` rows do), so a record that leader signed counts on a node that
/// holds the map. A node that holds none cannot know the key: the record counts for nothing there (it fails closed, and the leader
/// rewrites a row that was refused) - the control, which also shows the first half is the map and not the lack of a judge.
#[test]
fn d8_a_record_of_a_leader_in_another_block_counts_when_the_signed_cluster_map_lists_its_key() {
    world(|master| async move {
        let t = Turso::start(1, false).await;
        let c = Cluster::make(&t, &master).await;
        let at = azinit::util::now();
        let leader = Seed([55; 32]);
        let leader_id = c.toml.node_id + 40;
        let key = MapKey::from_seed(0, [9; 32]);
        let root = key.root_row(T0);
        c.ctl
            .client
            .execute(
                "insert into map_keys (gen, pubkey, vouched_by, vouch, activated_at, created_at) values (?, ?, ?, ?, ?, ?)",
                args![root.gen, root.pubkey.as_str(), root.vouched_by, root.vouch.clone(), root.activated_at, T0],
            )
            .await
            .expect("the map key");
        let server = u32::try_from(leader_id).expect("an id");
        let epochs = history_with(&key, 1, 0, server, &leader.public_keys().0);
        crate::ctl::map::publish(&c.ctl, &epochs[0])
            .await
            .expect("the map");
        let state = Arc::new(MapState::load("eu1", vec![key.pin(0)], false, None));
        let reader = t.client(Some(t.node_token("n1")));
        assert_eq!(state.poll(&reader, T0 + 10).await.took, Some(1));
        record(&c, &leader, leader_id, "bk1", "4096", at).await;

        let with_map = c.node(&t, None).with_map(state);
        with_map.poll_once().await.expect("a poll");
        assert_eq!(
            with_map.get().frozen_bytes("bk1"),
            Some(4096),
            "the map lists the key of the node that signed the record"
        );
        let alone = c.node(&t, None);
        alone.poll_once().await.expect("a poll");
        assert_eq!(
            alone.get().frozen_bytes("bk1"),
            None,
            "a node that knows no key of that signer counts nothing"
        );
        assert_eq!(alone.get().frozen_refused, ["bk1"]);
    });
}

/// D8, a deleted record (4.1: a node token deletes any row of the table): a node whose `bucket_frozen` row
/// was deleted counts no bytes for the bucket - it does not read the absence as "zero bytes at the freeze" -
/// and the next poll that finds the record again counts it.
#[test]
fn d8_a_deleted_frozen_record_is_no_count_of_zero_bytes() {
    world(|master| async move {
        let t = Turso::start(1, false).await;
        let c = Cluster::make(&t, &master).await;
        let node = c.node(&t, None);
        let at = azinit::util::now();
        record(&c, &c.toml.seed, c.toml.node_id, "bk1", "4096", at).await;
        node.poll_once().await.expect("a poll");
        assert_eq!(node.get().frozen_bytes("bk1"), Some(4096));
        let raw = t.client(Some(t.node_token("n2")));
        raw.execute("delete from bucket_frozen where bucket = 'bk1'", args![])
            .await
            .expect("another node's delete");
        node.poll_once().await.expect("a poll");
        assert_eq!(node.get().frozen_bytes("bk1"), None, "no record, no count");
        record(&c, &c.toml.seed, c.toml.node_id, "bk1", "4096", at + 1).await;
        node.poll_once().await.expect("a poll");
        assert_eq!(node.get().frozen_bytes("bk1"), Some(4096), "recorded again");
    });
}

const NOW: i64 = 1_790_000_000;

/// The alerts the watcher raises over the database at `NOW` (the keys, `node-down:n2`).
async fn alert_keys(c: &ControlClient) -> Vec<String> {
    let tables = watcher::read_tables(c, NOW).await.expect("the tables");
    let facts = watcher::facts_from(&tables, NOW, Secs::new(120), None);
    alerts::evaluate(&facts).iter().map(Alert::key).collect()
}

/// D8, the heartbeat (`node_status`, written every 30 s by each node, read by the watcher; 4.1 `tele`; 4.1
/// "the watcher pages on missing heartbeats"): three nodes beat, nobody is paged; a node token deletes
/// another node's heartbeat row and the watcher pages `node-down` for it (a node registered long ago that never
/// reported is down, as one that stopped); a second deletion leaves the block with one beating node, and the
/// block is paged. A deleted row is no hiding place. The forged-fresh half (another node writes a dead node's row with a fresh time) needs
/// the heartbeat signed, which it is not today (`authority::TABLES`: `Advisory`); it arrives with the `tele`
/// schema.
#[test]
fn d8_the_watcher_pages_a_node_whose_heartbeat_row_was_deleted() {
    world(|_master| async move {
        let t = Turso::start(1, false).await;
        let admin = t.ctl();
        admin.apply_schema().await.expect("the schema");
        let rw = &admin.client;
        rw.execute(
            "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1', 'x', 0)",
            args![],
        )
        .await
        .expect("a block");
        for (slot, id) in [1i64, 2, 3].into_iter().enumerate() {
            rw.execute(
                "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(?, 1, ?, ?, 'x', 'x', 'h:1', 'http://n', 0)",
                args![id, slot as i64, format!("n{id}")],
            )
            .await
            .expect("a node");
            rw.execute(
                "insert into node_status(node_id, release, reported_at, ready, missing_pieces, failed_disks) values(?, 'v1', ?, 1, 0, '')",
                args![id, NOW - 30],
            )
            .await
            .expect("a heartbeat");
        }
        let down = |keys: &[String]| -> Vec<String> {
            keys.iter()
                .filter(|k| k.starts_with("node-down:"))
                .cloned()
                .collect()
        };
        assert_eq!(
            down(&alert_keys(rw).await),
            Vec::<String>::new(),
            "everybody beats"
        );

        let node = t.client(Some(t.node_token("n1")));
        node.execute("delete from node_status where node_id = 2", args![])
            .await
            .expect("another node's heartbeat deleted");
        assert_eq!(
            down(&alert_keys(rw).await),
            ["node-down:n2"],
            "its row is gone"
        );
        node.execute("delete from node_status where node_id = 1", args![])
            .await
            .expect("its own heartbeat deleted");
        // two of the block's three nodes are gone: the block cannot serve, and its own page stands in
        // for the nodes' (`node-down` is not raised while its block cannot serve)
        let keys = alert_keys(rw).await;
        assert!(
            keys.iter().any(|k| k.starts_with("block-down")),
            "two of three heartbeats gone: the block is paged: {keys:?}"
        );
    });
}
