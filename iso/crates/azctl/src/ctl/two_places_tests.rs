//! Tests of the question whether two addresses lead to two places, and of the bucket move that asks
//! it. The hostile ones make two addresses of one cluster look like two clusters. The bucket has one
//! copy then, and no command may delete it.

use azlin_proto::args;
use azlin_proto::control::{bucket_freeze_key, bucket_freeze_value, bucket_move_value, Block};
use azlin_proto::placement::map::ClusterMap;
use azlin_proto::units::{ByteSize, Days, Secs};

use super::super::control::Ctl;
use super::super::fleet::stop_tests::{a_server, address_of, fill_with, stand_in, Shared};
use super::super::operation::{OpKind, Operation};
use super::super::signed::Signed;
use super::super::{fleet, map, seen};
use super::*;

fn with_db<F, Fut>(f: F)
where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        f(ctl).await
    });
}

async fn exec(ctl: &Ctl, sql: &str) {
    ctl.client.execute(sql, vec![]).await.unwrap();
}

fn client(url: &str) -> S3Client {
    S3Client::with_static_keys(url, "d-x", "ak", "sk")
}

fn http() -> reqwest::Client {
    azinit::util::install_crypto_provider();
    azinit::util::http::build_client(std::time::Duration::from_secs(10))
}

fn refused(e: &anyhow::Error) -> String {
    assert_eq!(out::kind_of(e), out::REFUSED, "{e:#}");
    format!("{e:#}")
}

/// The stand-in still has its three files, nobody asked it to delete one, and no upload stays.
fn untouched(s3: &Shared) {
    let s = s3.lock().unwrap();
    assert_eq!(s.holds("d-x"), 3, "{:?}", s.log);
    assert_eq!(s.asked("POST /d-x?delete"), 0, "{:?}", s.log);
    assert_eq!(s.asked("DELETE /d-x/k"), 0, "{:?}", s.log);
    assert!(s.uploads.is_empty(), "{:?}", s.uploads);
}

/// Bucket `d-x` on block `b1`, and a second block `b2`. Each has one server.
struct Moving {
    b1: Signed<Block>,
    b2: Signed<Block>,
    /// The numbers of the servers, that of `b1` first.
    servers: [u32; 2],
}

/// [`Moving`] with the address of `b1` and of its server, and those of `b2` and of its server.
async fn moving(ctl: &Ctl, at_b1: [&str; 2], at_b2: [&str; 2]) -> Moving {
    let mut blocks = Vec::new();
    let mut servers = Vec::new();
    for (name, server, [block_url, server_url]) in [("b1", "n1", at_b1), ("b2", "n2", at_b2)] {
        let block = ctl
            .block_create(name, block_url, 2, 1, "local")
            .await
            .unwrap();
        let id = a_server(ctl, &block, server, server_url).await;
        servers.push(u32::try_from(id).unwrap());
        blocks.push(block.0);
    }
    let [b1, b2] = <[Signed<Block>; 2]>::try_from(blocks).unwrap_or_else(|_| panic!("two blocks"));
    ctl.bucket_create("d-x", &b1, ByteSize::gib(1), false, Days::new(14))
        .await
        .unwrap();
    Moving {
        b1,
        b2,
        servers: servers.try_into().unwrap(),
    }
}

/// One cluster with three files and two addresses, which the database has as two blocks.
async fn one_cluster_as_two(ctl: &Ctl) -> (Moving, Shared) {
    let (first, s3) = stand_in().await;
    let second = address_of(&s3).await;
    fill_with(&s3, "d-x", 3, &[1]);
    let blocks = moving(ctl, [&first, &first], [&second, &second]).await;
    (blocks, s3)
}

/// Signs and publishes the map of `cluster` after `on` that lists `servers`.
async fn publish(ctl: &Ctl, cluster: &str, on: Option<&ClusterMap>, servers: &[u32]) -> ClusterMap {
    use azlin_proto::placement::fixture;
    use azlin_proto::placement::map::{Rule, Server};
    let root = fixture::root();
    let (key, _) = map::key_init_with(ctl, "trial", map::Root::Open(&root))
        .await
        .unwrap();
    let mut next = match on {
        Some(before) => map::Draft::on(before, 1_000).map,
        None => fixture::first(cluster, Rule::ONE_SERVER, 1_000),
    };
    let dc = map::ensure_dc(&mut next, "ams1", "ams");
    for id in servers {
        let seed = azlin_proto::keys::Seed([u8::try_from(*id).unwrap(); 32]);
        let server = Server {
            id: *id,
            dc,
            name: format!("s{id}"),
            sign_pubkey: azlin_proto::b64(seed.identity().verifying_key().as_bytes()),
            cluster_addr: format!("10.0.0.{id}:9001"),
            ..fixture::server(*id, dc)
        };
        map::put_server(&mut next, server).unwrap();
    }
    map::publish(ctl, &key.sign(&next).unwrap()).await.unwrap();
    next
}

/// Why the move of the bucket from `b1` to `b2` is refused.
async fn move_refused(ctl: &Ctl) -> String {
    let e = fleet::bucket_move(ctl, "d-x", "b2", false, true)
        .await
        .expect_err("one cluster: the bucket would be copied onto itself");
    let knobs = ctl
        .client
        .query(
            "select 1 from node_config where key like 'bucket_move%'",
            vec![],
        )
        .await
        .unwrap();
    assert!(knobs.is_empty(), "the move left something: {e:#}");
    format!("{e:#}")
}

/// Why the end of a move from `b2` to `b1`, which the database claims, is refused.
async fn finish_refused(ctl: &Ctl, m: &Moving) -> String {
    let long_ago = azinit::util::now() - Secs::hours(24 * 30).to_i64();
    ctl.node_config_set(
        "bucket_move:d-x",
        &bucket_move_value(m.b2.id, long_ago, m.b1.id),
    )
    .await
    .unwrap();
    let e = fleet::bucket_move(ctl, "d-x", "b1", true, true)
        .await
        .expect_err("one cluster: the old copy is the only one");
    exec(ctl, "delete from node_config where key = 'bucket_move:d-x'").await;
    refused(&e)
}

/// S0574: the cluster's map is deleted from the control database. "No map lists both" was read as
/// "two clusters": the bucket was copied onto itself, and the end of the move deleted the only copy.
#[test]
fn a_deleted_map_does_not_make_one_cluster_two() {
    with_db(|mut ctl| async move {
        let (m, s3) = one_cluster_as_two(&ctl).await;
        publish(&ctl, "eu1", None, &m.servers).await;
        map::published(&ctl, "trial", "eu1").await.unwrap().unwrap();
        exec(&ctl, "delete from cluster_maps").await;
        // this computer has seen the map
        for said in [move_refused(&ctl).await, finish_refused(&ctl, &m).await] {
            assert!(
                said.contains("the control database has no map of it"),
                "{said}"
            );
        }
        untouched(&s3);
        // a computer that has never seen it asks the servers
        ctl.seen = seen::Memory::this_run();
        let said = move_refused(&ctl).await;
        assert!(said.contains("lead to the same cluster"), "{said}");
        let said = finish_refused(&ctl, &m).await;
        assert!(said.contains("still take files into d-x"), "{said}");
        untouched(&s3);
    });
}

/// S0574: an older map is put back, from the time when the cluster had only the first server. Its
/// signature is good.
#[test]
fn an_older_map_that_is_put_back_does_not_make_one_cluster_two() {
    with_db(|mut ctl| async move {
        let (m, s3) = one_cluster_as_two(&ctl).await;
        let first = publish(&ctl, "eu1", None, &m.servers[..1]).await;
        let second = publish(&ctl, "eu1", Some(&first), &m.servers).await;
        map::published(&ctl, "trial", "eu1").await.unwrap().unwrap();
        ctl.client
            .execute(
                "delete from cluster_maps where epoch = ?",
                args![second.epoch],
            )
            .await
            .unwrap();
        for said in [move_refused(&ctl).await, finish_refused(&ctl, &m).await] {
            assert!(
                said.contains(&format!("has only its epoch {}", first.epoch)),
                "{said}"
            );
        }
        untouched(&s3);
        ctl.seen = seen::Memory::this_run();
        let said = move_refused(&ctl).await;
        assert!(said.contains("lead to the same cluster"), "{said}");
        finish_refused(&ctl, &m).await;
        untouched(&s3);
    });
}

/// S0574: one cluster has two names, and each name has a good map of its own. Only the servers know
/// that they are one.
#[test]
fn two_names_of_one_cluster_are_one_place() {
    with_db(|ctl| async move {
        let (m, s3) = one_cluster_as_two(&ctl).await;
        publish(&ctl, "eu1", None, &m.servers[..1]).await;
        publish(&ctl, "eu2", None, &m.servers[1..]).await;
        let said = move_refused(&ctl).await;
        assert!(said.contains("lead to the same cluster"), "{said}");
        let said = finish_refused(&ctl, &m).await;
        assert!(said.contains("still take files into d-x"), "{said}");
        untouched(&s3);
    });
}

/// The old copy is purged by a server of the old cluster, which azctl asks at the server's own
/// address. The row of that server leads to the cluster where the bucket is now.
#[test]
fn a_server_of_the_bucket_s_own_cluster_is_not_told_to_purge_it() {
    with_db(|ctl| async move {
        let (live_url, live) = stand_in().await;
        let (old_url, old) = stand_in().await;
        fill_with(&live, "d-x", 3, &[1]);
        fill_with(&old, "d-x", 3, &[1]);
        old.lock().unwrap().moved_away.insert("d-x".into());
        // the server of `b2` stands at the address of `b1`
        let m = moving(&ctl, [&live_url, &live_url], [&old_url, &live_url]).await;
        let long_ago = azinit::util::now() - Secs::hours(24 * 30).to_i64();
        ctl.node_config_set(
            "bucket_move:d-x",
            &bucket_move_value(m.b2.id, long_ago, m.b1.id),
        )
        .await
        .unwrap();
        let ops = super::super::ops::Ops {
            ctl,
            env: "trial".into(),
            cfg: super::super::config::CtlConfig::default(),
            http: http(),
            down_secs: Secs::new(30),
            orders: Default::default(),
        };
        let e = fleet::bucket_finish_action(&ops, "d-x", true)
            .await
            .expect_err("the server would purge the bucket itself");
        assert!(refused(&e).contains("lead to the same cluster"), "{e:#}");
        untouched(&live);
        untouched(&old);
    });
}

/// The bucket has moved from `b2` to `b1`: three files are at `b1`, and `left` of them at the old copy.
async fn moved_to_b1(ctl: &Ctl, left: usize) -> (Moving, Shared, Shared) {
    let (live_url, live) = stand_in().await;
    let (old_url, old) = stand_in().await;
    fill_with(&live, "d-x", 3, &[1]);
    fill_with(&old, "d-x", left, &[1]);
    old.lock().unwrap().moved_away.insert("d-x".into());
    let m = moving(ctl, [&live_url, &live_url], [&old_url, &old_url]).await;
    (m, live, old)
}

/// The setting that says that the sweep of the move from `b2` is still to be done.
fn sweep_of(m: &Moving) -> (String, String) {
    (
        bucket_freeze_key("d-x"),
        bucket_freeze_value(m.b2.id, azinit::util::now()),
    )
}

/// `bucket sweep d-x`, under its lease.
async fn sweep(ctl: &Ctl) -> anyhow::Result<bool> {
    let op = Operation::begin(ctl, OpKind::BucketMove, "d-x")
        .await
        .unwrap();
    let swept = fleet::run_pending_sweep(ctl, "d-x", &op).await;
    op.end().await;
    swept
}

/// S0574: a sweep deletes at the new place what is not at the old one any more. The move is over and
/// its old copy deleted, and somebody puts the setting of the sweep back, which has our signature. It
/// looks as if the owner had deleted every file, and the sweep would do the same to the only copy.
#[test]
fn a_sweep_that_is_put_back_after_the_old_copy_is_gone_deletes_nothing() {
    with_db(|ctl| async move {
        let (m, live, _old) = moved_to_b1(&ctl, 0).await;
        let (key, value) = sweep_of(&m);
        ctl.node_config_set(&key, &value).await.unwrap();
        let said = refused(&sweep(&ctl).await.expect_err("the only copy"));
        assert!(said.contains("would delete every file"), "{said}");
        untouched(&live);
    });
}

/// S0574: somebody else writes the setting. azctl asks no server because of it.
#[test]
fn a_sweep_that_nobody_of_ours_ordered_is_refused() {
    with_db(|ctl| async move {
        let (m, live, old) = moved_to_b1(&ctl, 2).await;
        let (key, value) = sweep_of(&m);
        ctl.client
            .execute(
                "insert into node_config(key, value) values(?, ?)",
                args![key, value],
            )
            .await
            .unwrap();
        let said = refused(&sweep(&ctl).await.expect_err("no signature of ours"));
        assert!(said.contains("carries no signature of ours"), "{said}");
        for s3 in [live, old] {
            let s = s3.lock().unwrap();
            assert!(s.log.is_empty(), "{:?}", s.log);
        }
    });
}

/// A sweep that was left over does its work: the owner deleted one file at the old place while the
/// bucket moved, and it goes at the new place too.
#[test]
fn a_sweep_that_was_left_over_is_done() {
    with_db(|ctl| async move {
        let (m, live, _old) = moved_to_b1(&ctl, 2).await;
        let (key, value) = sweep_of(&m);
        ctl.node_config_set(&key, &value).await.unwrap();
        assert!(sweep(&ctl).await.expect("a sweep of our own"));
        assert_eq!(live.lock().unwrap().holds("d-x"), 2);
        assert!(!sweep(&ctl).await.unwrap(), "nothing is left to sweep");
    });
}

/// A block that no map lists may be a cluster of its own or not. The plan, which asks no server, says
/// so for each of the two.
#[test]
fn the_plan_says_which_block_no_map_lists() {
    with_db(|ctl| async move {
        let (m, s3) = one_cluster_as_two(&ctl).await;
        publish(&ctl, "eu1", None, &m.servers[..1]).await;
        let plan = fleet::bucket_move_plan(&ctl, "d-x", "b2", false, false)
            .await
            .unwrap();
        assert_eq!(plan.warnings.len(), 1, "{:?}", plan.warnings);
        assert!(
            plan.warnings[0].contains("no published map lists the servers of block b2"),
            "{:?}",
            plan.warnings
        );
        assert!(s3.lock().unwrap().log.is_empty(), "a plan asks no server");
    });
}

#[tokio::test]
async fn two_clusters_are_two_places_and_no_upload_stays() {
    let (here, first) = stand_in().await;
    let (there, second) = stand_in().await;
    let http = http();
    apart(&http, &client(&here), &client(&there))
        .await
        .expect("two places");
    // the other address of the first cluster
    let again = address_of(&first).await;
    let found = place_of(&http, &client(&here), &client(&again))
        .await
        .unwrap();
    assert_eq!(found, Place::Same);
    for s3 in [first, second] {
        assert!(s3.lock().unwrap().uploads.is_empty());
    }
}

/// An address where nobody answers is no second place, whichever of the two it is.
#[tokio::test]
async fn servers_that_do_not_answer_are_no_second_place() {
    let (here, _s3) = stand_in().await;
    let silent = client("http://127.0.0.1:1");
    let http = http();
    assert!(apart(&http, &client(&here), &silent).await.is_err());
    assert!(apart(&http, &silent, &client(&here)).await.is_err());
}

/// The bucket has moved away from the old copy's servers by their own word, and it has files where it
/// is now: else what is called the old copy may be the only one.
#[tokio::test]
async fn an_old_copy_is_one_by_the_word_of_its_servers() {
    let (live_url, live) = stand_in().await;
    let (old_url, old) = stand_in().await;
    let (live_at, old_at) = (client(&live_url), client(&old_url));
    let http = http();
    fill_with(&live, "d-x", 3, &[1]);
    fill_with(&old, "d-x", 3, &[1]);
    let e = old_copy(&http, &live_at, &old_at)
        .await
        .expect_err("its servers take files");
    assert!(refused(&e).contains("still take files into d-x"), "{e:#}");
    old.lock().unwrap().moved_away.insert("d-x".into());
    old_copy(&http, &live_at, &old_at)
        .await
        .expect("an old copy");
    live.lock().unwrap().objects.clear();
    let e = old_copy(&http, &live_at, &old_at)
        .await
        .expect_err("the bucket is empty where it is now");
    assert!(refused(&e).contains("it may be the only one"), "{e:#}");
    // both are empty: the owner has deleted everything, or the old copy is gone already
    old.lock().unwrap().objects.clear();
    old_copy(&http, &live_at, &old_at)
        .await
        .expect("nothing to lose");
    for s3 in [live, old] {
        assert!(s3.lock().unwrap().uploads.is_empty());
    }
}
