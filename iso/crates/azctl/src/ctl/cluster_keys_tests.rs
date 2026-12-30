//! REVIEW27 R03: a cluster whose servers stand in two blocks. One metadata group holds every
//! bucket of the cluster, so whichever block its leader stands in, it stamps the quota of each
//! one, and every server fronts S3 for each one (planning/architecture.md §2.16). The control poll of a
//! server loads the buckets, long-lived keys and block secrets of every block a server of its
//! cluster map stands in, and opens them with that block's key, which a map publish sealed to it.

use std::sync::Arc;
use std::time::Duration;

use azinit::s3d::control::{Control, Unsealed};
use azinit::s3d::map::MapState;
use azinit::s3d::BuildKind;
use azlin_proto::args;
use azlin_proto::creds::Perms;
use azlin_proto::keys::BoxKey;
use azlin_proto::master::MasterKey;
use azlin_proto::node_toml::{Dev, NodeToml, Ports};
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;
use azlin_proto::placement::sign::{MapKey, MapRow};
use azlin_proto::raft::{QuotaCheck, RaftRequest};

use super::*;

async fn add(
    ctl: &Ctl,
    block: &Signed<Block>,
    key: &BoxKey,
    slot: u32,
    name: &str,
) -> (Signed<Node>, NodeToml) {
    ctl.node_add(
        block,
        key,
        slot,
        name,
        &format!("10.0.{}.{slot}:7000", block.id),
        &format!("http://{name}.test"),
        None,
        None,
        Some("a token".into()),
        Ports::default(),
        Vec::new(),
        None,
        Dev::default(),
    )
    .await
    .unwrap()
}

/// The signed map of cluster `eu1` that lists `servers`, as a node takes it. Their rows name no public address, and the map needs one.
fn map_of(servers: &[&Node], key: &MapKey, t: i64) -> (Arc<MapState>, MapRow) {
    let mut m = fixture::first("eu1", Rule::ONE_SERVER, t);
    let dc = super::super::map::ensure_dc(&mut m, "ams1", "ams");
    for n in servers {
        let udp = fixture::server(u32::try_from(n.id).unwrap(), dc).udp;
        let row = super::super::signed::Signed::for_test(Node::clone(n));
        let server = super::super::map::server_from_node(&row, dc, udp).unwrap();
        super::super::map::put_server(&mut m, server).unwrap();
    }
    let row = key.sign(&m).unwrap();
    let state = MapState::load("eu1", Some(key.root()), BuildKind::Release, None);
    assert_eq!(
        state
            .judge(&[fixture::vouched(key, t)], std::slice::from_ref(&row), t)
            .took,
        Some(1)
    );
    (Arc::new(state), row)
}

/// What a node's control poll gives it, with `map` as its cluster map.
async fn view(ctl: &Ctl, node: &NodeToml, map: &Arc<MapState>) -> Arc<Unsealed> {
    let client = azinit::util::http::control_client(&ctl.url, None);
    let c = Control::new(
        node.node_id as i64,
        Some(client),
        None,
        node.seed.box_key(),
        Duration::from_secs(3600),
        86_400,
    )
    .with_map(map.clone());
    c.poll_once().await.unwrap();
    c.get()
}

/// The secret of each block secret of `block` valid at `t`, by its epoch word, opened with the
/// block's key as the token server opens it.
async fn secrets_of(ctl: &Ctl, block: &Block, t: i64) -> Vec<(u32, [u8; 32])> {
    let key = ctl.block_key(&block.name).unwrap();
    let rows = ctl
        .client
        .query(
            "select epoch, sealed from block_secrets where block_id = ? and not_before <= ? and not_after > ?",
            args![block.id, t, t],
        )
        .await
        .unwrap();
    let out: Vec<(u32, [u8; 32])> = rows
        .iter()
        .map(|r| {
            let s = key.unseal_b64(&r.str("sealed")).unwrap();
            (
                r.i64("epoch") as u32,
                <[u8; 32]>::try_from(s.as_slice()).unwrap(),
            )
        })
        .collect();
    assert!(
        !out.is_empty(),
        "block {} has secrets valid now",
        block.name
    );
    out
}

fn session_open(bucket: &str) -> RaftRequest {
    RaftRequest::SessionOpen {
        bucket: bucket.into(),
        session: [1; 16],
        nonce: [2; 32],
        reserved: 1,
        chunk_limit: 1,
        ttl_secs: 60,
        at: 0,
        quota: QuotaCheck::of_quota(Some(azlin_proto::units::ByteSize::ZERO)),
        replaces: None,
    }
}

#[test]
fn every_server_of_a_cluster_in_two_blocks_holds_and_opens_both_blocks_buckets() {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let t = azinit::util::now();
        let (b1, k1) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let (b2, k2) = ctl
            .block_create("b2", "http://b2.test", 2, 1, "local")
            .await
            .unwrap();
        let (n1, t1) = add(&ctl, &b1, &k1, 0, "n1").await;
        let (n2, t2) = add(&ctl, &b1, &k1, 1, "n2").await;
        let (n3, t3) = add(&ctl, &b2, &k2, 0, "n3").await;
        for b in [&b1, &b2] {
            ctl.seal_block_secrets(b, &master, false).await.unwrap();
        }
        let first = ctl
            .bucket_create(
                "bk1",
                &b1,
                azlin_proto::units::ByteSize::gib(1),
                false,
                azlin_proto::units::Days::new(14),
            )
            .await
            .unwrap();
        let (akid, secret) = ctl
            .key_create(&first, &b1, Perms::Rw, azlin_proto::units::Secs::hours(24))
            .await
            .unwrap();
        ctl.bucket_create(
            "bk2",
            &b2,
            azlin_proto::units::ByteSize::gib(2),
            false,
            azlin_proto::units::Days::new(14),
        )
        .await
        .unwrap();
        let key = fixture::map_key(0);

        // a map of the first block's servers alone: n1 holds its own block's buckets only
        let (alone, _) = map_of(&[&n1, &n2], &key, t);
        let st = view(&ctl, &t1, &alone).await;
        assert!(st.snap.cluster_blocks.is_empty());
        assert!(st.bucket("bk1").is_some() && st.bucket("bk2").is_none());

        // the cluster's map lists n3 too, before any publish sealed the keys: n3 holds the first
        // block's bucket (its leader stamps the quota) but opens none of its credentials yet
        let (cluster, row) = map_of(&[&n1, &n2, &n3], &key, t);
        let st = view(&ctl, &t3, &cluster).await;
        assert_eq!(st.block().map(|b| b.id), Some(b2.id));
        assert!(st.snap.in_cluster(b1.id), "{:?}", st.snap.cluster_blocks);
        assert!(
            st.bucket("bk1").is_some(),
            "the first block's bucket, at the second block's server"
        );
        assert!(
            st.access_key(&akid, t).is_none(),
            "no key of the first block sealed to n3 yet"
        );

        // the publish seals each block's key to the servers of the other one, once
        let warned = super::super::map::seal_keys(&ctl, &row).await;
        assert!(warned.is_empty(), "{warned:?}");
        let ids: Vec<i64> = [&n1, &n2, &n3].iter().map(|n| n.id).collect();
        let again = ctl.seal_cluster_keys(&ids, &ids).await.unwrap();
        assert!(again.sealed.is_empty(), "sealed already: {again:?}");

        // n3, in the second block, fronts the first block's bucket: its long-lived key, its
        // temporary credentials (the first block's secret for a key ID that names it, not the
        // second block's of the same epoch word), and its leader stamps the bucket's quota
        let st = view(&ctl, &t3, &cluster).await;
        let (got, row_k) = st
            .access_key(&akid, t)
            .expect("the first block's long-lived key");
        assert_eq!((got, row_k.bucket.as_str()), (secret.as_str(), "bk1"));
        let theirs = secrets_of(&ctl, &b1, t).await;
        let own = secrets_of(&ctl, &b2, t).await;
        for (word, s) in &theirs {
            let found = st
                .epoch_secret_of(b1.id as u32, *word, t)
                .map(|e| *e.secret.expose());
            assert_eq!(found, Some(*s), "the first block's secret of word {word}");
        }
        for (word, s) in &own {
            let found = st
                .epoch_secret_of(b2.id as u32, *word, t)
                .map(|e| *e.secret.expose());
            assert_eq!(found, Some(*s), "n3's own block's secret of word {word}");
            assert_ne!(
                Some(*s),
                theirs.iter().find(|(w, _)| w == word).map(|(_, s)| *s)
            );
        }
        for (bucket, quota) in [("bk1", 1i64 << 30), ("bk2", 2 << 30)] {
            let mut req = session_open(bucket);
            azinit::s3d::stamp_quota(&mut req, &st.snap, 0, false)
                .expect("a bucket of the cluster");
            assert_eq!(
                req.quota_mut().map(|(_, q)| *q),
                Some(QuotaCheck::of_quota(
                    azlin_proto::units::ByteSize::from_i64(quota)
                ))
            );
        }

        // and the other way: n1 and n2 front the second block's bucket
        for t_n in [&t1, &t2] {
            let st = view(&ctl, t_n, &cluster).await;
            assert!(st.bucket("bk2").is_some() && st.snap.in_cluster(b2.id));
            for (word, s) in &own {
                let found = st
                    .epoch_secret_of(b2.id as u32, *word, t)
                    .map(|e| *e.secret.expose());
                assert_eq!(found, Some(*s));
            }
        }

        // a lockdown of the first block's bucket holds its deletes at n3 as at n1
        let until = t + 86_400;
        let set = rowsig::update_bucket(&ctl.client, &master, "bk1", |b, _| {
            b.lockdown_until = Some(until)
        })
        .await
        .unwrap();
        assert!(set);
        for t_n in [&t1, &t3] {
            let st = view(&ctl, t_n, &cluster).await;
            let lockdown = st.bucket("bk1").and_then(|b| b.lockdown_until);
            assert_eq!(lockdown, Some(until));
            assert!(azinit::s3d::s3::auth::delete_paused(lockdown, t));
        }
    });
}

/// ARCH27 K3-9: the cluster's block keys are sealed before the epoch that needs them is
/// published. A seal that fails (a fault injected by a trigger) refuses the publish - nothing of
/// the epoch is out - and the run again seals them; before, the epoch was published first, the
/// seal's failure was a warning, and nothing redid it (a draft without a change is refused).
#[test]
fn k3_9_a_failed_seal_refuses_the_publish_and_the_run_again_seals() {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let t = azinit::util::now();
        let (b1, k1) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let (b2, k2) = ctl
            .block_create("b2", "http://b2.test", 2, 1, "local")
            .await
            .unwrap();
        let (n1, _) = add(&ctl, &b1, &k1, 0, "n1").await;
        let (n3, _) = add(&ctl, &b2, &k2, 0, "n3").await;
        let key = fixture::map_key(0);
        let (_, row) = map_of(&[&n1, &n3], &key, t);
        ctl.client
            .execute(
                "create trigger k3_9_fault before insert on block_keys begin select raise(abort, 'injected: the seal failed'); end",
                vec![],
            )
            .await
            .unwrap();
        let refused = super::super::map::seal_keys_first(&ctl, &row).await;
        let e = refused.expect_err("the injected fault fires");
        assert!(format!("{e:#}").contains("not published"), "{e:#}");
        let held = |c: azinit::util::http::ControlClient| async move {
            let r = c
                .query("select count(*) as n from block_keys", vec![])
                .await
                .unwrap();
            r.first().unwrap().i64("n")
        };
        let before = held(ctl.client.clone()).await;
        ctl.client
            .execute("drop trigger k3_9_fault", vec![])
            .await
            .unwrap();
        let warned = super::super::map::seal_keys_first(&ctl, &row)
            .await
            .unwrap();
        assert!(warned.is_empty(), "{warned:?}");
        assert_eq!(
            held(ctl.client.clone()).await,
            before + 2,
            "each block's key sealed to the other block's server"
        );
    });
}

/// REVIEW27 R03, TESTREVIEW27 (rekey_tests.rs:18): a fenced server held the box key of its own
/// block and, sealed to it for the cluster, the key of the cluster's other block. The fence reads
/// the blocks it held before its rows go (after, nothing says), removes it, and rekeys each: both
/// blocks get new keys, sealed to the servers still there - the other block's to its own server and
/// to the remaining server of the fenced one's block - and to the fenced server none.
#[test]
fn a_fence_rekeys_every_block_the_node_held() {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (b1, k1) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let (b2, k2) = ctl
            .block_create("b2", "http://b2.test", 2, 1, "local")
            .await
            .unwrap();
        let (n1, _) = add(&ctl, &b1, &k1, 0, "n1").await;
        let (n2, _) = add(&ctl, &b1, &k1, 1, "n2").await;
        let (n3, _) = add(&ctl, &b2, &k2, 0, "n3").await;
        let all = [n1.id, n2.id, n3.id];
        ctl.seal_cluster_keys(&all, &all).await.unwrap();
        let holders = |block: i64| {
            let c = ctl.client.clone();
            async move {
                let sql = "select node_id from block_keys where block_id = ? order by node_id";
                let rows = c.query(sql, azlin_proto::args![block]).await.unwrap();
                rows.iter().map(|r| r.i64("node_id")).collect::<Vec<i64>>()
            }
        };
        assert!(holders(b2.id).await.contains(&n1.id), "n1 holds b2's key");
        // a renewed Turso token waiting for n1, and one for n2
        for n in [n1.id, n2.id] {
            ctl.client
                .execute(
                    "insert into node_tokens(node_id, not_after, sealed, created_at) values(?, 9999999999, 'sealed', 1)",
                    azlin_proto::args![n],
                )
                .await
                .unwrap();
        }
        // the fence `node replace` and `server add --replace` both run (TESTREVIEW27
        // cluster_keys_tests.rs:306): read while n1's rows are there, then run
        let fence = super::super::fleet::Fence::read(&ctl, &n1, &b1)
            .await
            .unwrap();
        let ids: Vec<i64> = fence.others.iter().map(|b| b.id).collect();
        assert_eq!(ids, [b2.id], "the cluster's other block it held");
        assert_eq!(
            fence.rekey_commands(),
            ["azctl block rekey b1", "azctl block rekey b2"]
        );
        let mut p = super::super::out::Progress::new();
        fence.run(&ctl, &mut p).await.unwrap();
        assert!(
            ctl.held_cluster_blocks(&n1).await.unwrap().is_empty(),
            "read after the removal, nothing says which blocks it held"
        );
        let nodes = ctl.nodes(None).await.unwrap();
        assert!(nodes.iter().all(|n| n.id != n1.id), "n1's row is gone");
        // TESTREVIEW27 (map_tests.rs:394): no row of the fenced node is left - no block key
        // sealed to it, no renewed token waiting for it - and the other nodes keep theirs
        let rows_of = |table: &'static str, node: i64| {
            let c = ctl.client.clone();
            async move {
                let sql = format!("select count(*) as n from {table} where node_id = ?");
                c.query(&sql, azlin_proto::args![node])
                    .await
                    .unwrap()
                    .first()
                    .map(|r| r.i64("n"))
                    .unwrap_or(-1)
            }
        };
        assert_eq!(
            rows_of("block_keys", n1.id).await,
            0,
            "a block key still sealed to n1"
        );
        assert_eq!(
            rows_of("node_tokens", n1.id).await,
            0,
            "a token still waiting for n1"
        );
        assert_eq!(rows_of("node_tokens", n2.id).await, 1, "n2's token stays");
        assert!(rows_of("block_keys", n2.id).await > 0, "n2's keys stay");
        let said = p.completed().join("\n");
        assert!(
            said.contains("block b2 of the cluster: a new box key") && said.contains("2 holder(s)"),
            "b2's own server and n2 of the cluster: {said}"
        );
        for (block, old) in [(&b1, &k1), (&b2, &k2)] {
            let now = ctl.block_by_name(&block.name).await.unwrap();
            assert_ne!(
                now.box_pubkey,
                old.public_b64(),
                "{}: a new key",
                block.name
            );
            assert!(
                !holders(block.id).await.contains(&n1.id),
                "{}: nothing sealed to the fenced server",
                block.name
            );
        }
        let mut want = vec![n2.id, n3.id];
        want.sort();
        assert_eq!(
            holders(b2.id).await,
            want,
            "b2's new key at the servers still there"
        );
    });
}

/// ARCH27 K3-6 through the fence itself: a key the rekeys after the removal need is missing from
/// this keychain, so the fence stops before anything changes - the node keeps its row, its block
/// keys and its slot, and no block is rekeyed. (Replaces the order check that grepped
/// `node replace`'s source for the steps the fence now owns.)
#[test]
fn a_fence_missing_a_key_it_needs_removes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (b1, k1) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let (b2, k2) = ctl
            .block_create("b2", "http://b2.test", 2, 1, "local")
            .await
            .unwrap();
        let (n1, _) = add(&ctl, &b1, &k1, 0, "n1").await;
        let (n2, _) = add(&ctl, &b1, &k1, 1, "n2").await;
        let (n3, _) = add(&ctl, &b2, &k2, 0, "n3").await;
        let all = [n1.id, n2.id, n3.id];
        ctl.seal_cluster_keys(&all, &all).await.unwrap();
        // b2's key, which the fence must rekey (n1 holds it), is not in this keychain
        let name = super::super::config::secret_name("trial", "block/b2/box-secret");
        super::super::keychain::delete(&name).unwrap();
        let refused = super::super::fleet::Fence::read(&ctl, &n1, &b1).await;
        let why = format!("{:#}", refused.expect_err("a fence without b2's key"));
        assert!(why.contains("block b2"), "{why}");
        let nodes = ctl.nodes(None).await.unwrap();
        assert!(nodes.iter().any(|n| n.id == n1.id), "n1 keeps its row");
        assert_eq!(
            ctl.held_cluster_blocks(&n1)
                .await
                .unwrap()
                .iter()
                .map(|b| b.id)
                .collect::<Vec<_>>(),
            [b2.id],
            "n1 still holds b2's key"
        );
        for (block, old) in [(&b1, &k1), (&b2, &k2)] {
            let now = ctl.block_by_name(&block.name).await.unwrap();
            assert_eq!(
                now.box_pubkey,
                old.public_b64(),
                "{}: not rekeyed",
                block.name
            );
        }
    });
}

/// X-DELTA-OPS-CMD-18: `node replace` read ANY error of the removal as "the rows are still there",
/// posted `/admin/undrain` and wrote "undid the drain: .. serves again". A COMMIT whose answer was
/// lost may have landed: here the database applies the removal and the caller is told HTTP 500. The
/// removal says so (`RemovalUnknown`, asked by `removal_unknown`, which `replace` asks before it puts
/// the node back), and the rows ARE gone - the node the old code told to serve again had none.
#[test]
fn x_delta_ops_cmd_18_a_removal_whose_commit_answer_was_lost_is_unknown_and_did_land() {
    use super::super::faulty_db_tests::{lose_once, with_db_faults};
    use super::super::fleet::{removal_unknown, Fence};
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    with_db_faults(
        dir.path(),
        "trial",
        &vars,
        Arc::new(|_: &str| false),
        lose_once("delete from nodes where id"),
        None,
        |ctl| async move {
            ctl.apply_schema().await.unwrap();
            let (b1, k1) = ctl
                .block_create("b1", "http://b1.test", 2, 1, "local")
                .await
                .unwrap();
            let (n1, _) = add(&ctl, &b1, &k1, 0, "n1").await;
            let fence = Fence {
                node: n1.clone(),
                block: b1.clone(),
                others: Vec::new(),
            };
            let mut p = super::super::out::Progress::new();
            let e = fence
                .remove_under(&ctl, &mut p, None)
                .await
                .expect_err("the answer of the commit was lost");
            assert!(removal_unknown(&e), "{e:#}");
            // through the context a run puts around its error (`Progress::fail`)
            p.did("a step");
            assert!(removal_unknown(&p.fail(e)));
            let nodes = ctl.nodes(None).await.unwrap();
            assert!(
                nodes.iter().all(|n| n.id != n1.id),
                "the removal landed: its rows are gone, whatever the answer said"
            );
        },
    );
}

/// The other direction: a removal the database refused (its own transaction's lease check - the
/// run does not hold the replace any more) surely rolled back, so it is no unknown outcome and the
/// node's rows are still there: the drain may be undone.
#[test]
fn x_delta_ops_cmd_18_a_removal_the_database_refused_is_no_unknown_outcome() {
    use super::super::fleet::{removal_unknown, Fence};
    use super::super::operation::{OpKind, Operation};
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (b1, k1) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let (n1, _) = add(&ctl, &b1, &k1, 0, "n1").await;
        let fence = Fence {
            node: n1.clone(),
            block: b1.clone(),
            others: Vec::new(),
        };
        let op = Operation::begin(&ctl, OpKind::NodeReplace, "n1")
            .await
            .unwrap();
        // another run took the replace over
        ctl.client
            .execute(
                "update leases set holder = 'another run' where name = ?",
                args![op.name()],
            )
            .await
            .unwrap();
        let mut p = super::super::out::Progress::new();
        let e = fence
            .remove_under(&ctl, &mut p, Some(&op))
            .await
            .expect_err("the lease is not this run's");
        assert!(
            !removal_unknown(&e),
            "a refusal is no unknown outcome: {e:#}"
        );
        let nodes = ctl.nodes(None).await.unwrap();
        assert!(nodes.iter().any(|n| n.id == n1.id), "nothing was removed");
        op.end().await;
    });
}

/// A server that `node replace` fenced stays out of the others' lists although somebody who can write the database puts its signed row
/// back: the removal is signed too, and the nodes keep it when its own row is deleted as well.
#[test]
fn a_fenced_server_does_not_come_back_with_its_old_row() {
    use super::super::fleet::Fence;
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        ctl.ensure_generations(&master).await.unwrap();
        let (b1, k1) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let (b2, k2) = ctl
            .block_create("b2", "http://b2.test", 2, 1, "local")
            .await
            .unwrap();
        let (n1, t1) = add(&ctl, &b1, &k1, 0, "n1").await;
        let (n2, _) = add(&ctl, &b1, &k1, 1, "n2").await;
        let (n3, _) = add(&ctl, &b2, &k2, 0, "n3").await;
        let (n4, _) = add(&ctl, &b2, &k2, 1, "n4").await;
        let (map, _) = map_of(&[&n1, &n2, &n3, &n4], &fixture::map_key(0), 1_760_000_000);
        let client = azinit::util::http::control_client(&ctl.url, None);
        let control = Control::new(
            t1.node_id as i64,
            Some(client),
            None,
            t1.seed.box_key(),
            Duration::from_secs(3600),
            86_400,
        )
        .with_map(map);
        let servers = || async {
            control.poll_once().await.unwrap();
            let snap = control.get().snap.clone();
            let of = |rows: &[Node]| rows.iter().map(|n| n.id).collect::<Vec<i64>>();
            (of(&snap.nodes), of(&snap.cluster_nodes))
        };
        assert_eq!(servers().await, (vec![n1.id, n2.id], vec![n3.id, n4.id]));
        ctl.client
            .execute("create table kept as select * from nodes", args![])
            .await
            .unwrap();
        for (node, block) in [(&n2, &b1), (&n3, &b2)] {
            let fence = Fence {
                node: node.clone(),
                block: block.clone(),
                others: Vec::new(),
            };
            let mut p = super::super::out::Progress::new();
            fence.remove_under(&ctl, &mut p, None).await.unwrap();
        }
        assert_eq!(servers().await, (vec![n1.id], vec![n4.id]), "removed");
        for undo in [
            "insert into nodes select * from kept where id not in (select id from nodes)",
            "delete from node_config where key like 'node_removed:%'",
        ] {
            assert_eq!(ctl.client.execute(undo, args![]).await.unwrap(), 2);
            assert_eq!(servers().await, (vec![n1.id], vec![n4.id]), "{undo}");
        }
    });
}

/// `server adopt` copies the keys of a row into the map, which the map key signs: only from a row that a token master signed.
#[test]
fn a_row_that_nobody_of_ours_signed_does_not_reach_the_map() {
    let dir = tempfile::tempdir().unwrap();
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        ctl.ensure_generations(&master).await.unwrap();
        let (b1, k1) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .unwrap();
        let (n1, _) = add(&ctl, &b1, &k1, 0, "n1").await;
        assert_eq!(ctl.signed_node(n1.id).await.unwrap(), n1);
        let kind = |refused: anyhow::Result<Signed<Node>>| {
            super::super::out::kind_of(&refused.unwrap_err())
        };
        assert_eq!(
            kind(ctl.signed_node(n1.id + 1).await),
            super::super::out::NOT_FOUND
        );
        let key = azlin_proto::keys::Seed::generate().public_keys().0;
        ctl.client
            .execute(
                "update nodes set sign_pubkey = ? where id = ?",
                args![key, n1.id],
            )
            .await
            .unwrap();
        assert_eq!(
            kind(ctl.signed_node(n1.id).await),
            super::super::out::REFUSED
        );
    });
}
