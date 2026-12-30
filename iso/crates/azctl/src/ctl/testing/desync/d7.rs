//! D7 (ARCH29 9.10.10): a database writer rolls back to an older snapshot - a backup of an older day is
//! restored under the same address (`planning/architecture.md` 4.2, the standby copy; 4.1, "if full or
//! lost"). Must hold: nodes refuse every signed item older than one they have seen (the map, `node_config`,
//! the endpoints document), so a rolled-back writer can replace nothing a node holds with something older.
//!
//! The code is the node's control cache (`azinit` `s3d/control.rs` with `rowsig::verify_snapshot`, which
//! remembers the newest version of each signed row in `Sticky`, on disk beside the cache) and the map's
//! epoch compare (`s3d/map.rs`, `placement::sign::accept`, which remembers the epoch and hash taken). The
//! endpoints document is no row of today's database (it arrives with the push join, S12): the property is
//! the same and the test for it is the one that exists for `node_config` and the map once the document has
//! its epoch.
//!
//! A rollback here is the real thing: `vacuum into` copies the whole database file, and the copy is put
//! back under the same address ([`Turso::restore`]), with the writer and the node as the real code.

use azinit::s3d::map::MapState;
use azinit::s3d::BuildKind;
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{Dc, Rule, Server};
use azlin_proto::placement::sign::{MapKey, MapRow, Refusal};
use azlin_proto::rowsig;

use super::*;

pub(super) const T0: i64 = 1_760_000_000;

/// `count` epochs of cluster `eu1`, each signed by `key` and chained to the one before; `tweak` makes
/// a history of its own (a fork from the first epoch on).
pub(super) fn history(key: &MapKey, count: u64, tweak: i64) -> Vec<MapRow> {
    let server = fixture::server(1, 1).sign_pubkey;
    history_with(key, count, tweak, 1, &server)
}

/// The row of the operator's map key, for which the root key of the cluster vouches.
pub(super) async fn put_map_key(ctl: &Ctl, key: &MapKey) {
    let row = fixture::vouched(key, T0);
    ctl.client
        .execute(
            "insert into map_keys (gen, cluster, uses, lowest, pubkey, vouch, activated_at, created_at) values (?, ?, ?, ?, ?, ?, ?, ?)",
            args![
                row.gen,
                row.cluster.as_str(),
                row.uses.as_str(),
                row.lowest,
                row.pubkey.as_str(),
                row.vouch.as_str(),
                row.activated_at,
                T0
            ],
        )
        .await
        .expect("the map key");
}

/// [`history`] of a cluster whose one server is node `server`, listed with its identity key `sign_pubkey` (base64; the
/// key a node checks that server's signed rows with, `azinit::s3d::placed::map_pins`).
pub(super) fn history_with(
    key: &MapKey,
    count: u64,
    tweak: i64,
    server: u32,
    sign_pubkey: &str,
) -> Vec<MapRow> {
    let mut m = fixture::first("eu1", Rule::ONE_SERVER, T0 + tweak);
    m.dcs.push(Dc {
        id: 1,
        name: "ams1".into(),
        metro: "ams".into(),
    });
    m.servers.push(Server {
        sign_pubkey: sign_pubkey.into(),
        ..fixture::server(server, 1)
    });
    m.disks.extend((1..=12).map(|id| fixture::disk(id, server)));
    let mut out = Vec::new();
    for _ in 0..count {
        out.push(key.sign(&m).expect("a signed map"));
        m = m.successor(T0 + tweak);
    }
    out
}

/// The writer signs `key` = `value` at the next version, `at` being its clock.
async fn set(c: &Cluster, key: &str, value: &str, at: i64) {
    rowsig::set_config(&c.ctl.client, &c.master, key, value, at)
        .await
        .expect("a signed knob");
}

/// The epoch a node holds, or 0.
fn held(state: &MapState) -> u64 {
    state.current().map_or(0, |c| c.map.epoch)
}

/// D7, the map (4.1 `ctl`: "every signed map epoch"; 2.4: signed items "never expire; only a newer signed
/// epoch replaces them"): a node that took epoch E keeps it when the database goes back to an epoch below
/// E, refuses a forked history that climbs above E from the rolled-back chain, and takes the operator's own
/// history again once the root key has said that it counts: until then two maps have the number E. The snapshot point and the number of epochs come
/// from a seeded plan, printed with every assertion.
#[test]
fn d7_a_node_keeps_the_newest_map_it_took_when_the_database_goes_back_to_an_older_snapshot() {
    world(|_master| async move {
        for seed in 0..6u64 {
            let mut rng = Rng::new(seed);
            let total = rng.between(3, 6);
            let kept = rng.between(1, total - 1);
            let plan = format!(
                "seed {seed}: the node takes {total} epochs, the snapshot holds epoch {kept}"
            );
            let t = Turso::start(1, false).await;
            let ctl = t.ctl();
            ctl.apply_schema().await.expect("the schema");
            let key = fixture::map_key(0);
            put_map_key(&ctl, &key).await;
            let ours = history(&key, total + 1, 0);
            let state = MapState::load("eu1", Some(key.root()), BuildKind::Release, None);
            let node = t.client(Some(t.node_token("n1")));
            let mut snap = None;
            for (i, row) in ours.iter().take(total as usize).enumerate() {
                let epoch = i as u64 + 1;
                crate::ctl::map::publish(&ctl, row)
                    .await
                    .expect("a published epoch");
                if epoch == kept {
                    snap = Some(t.snapshot().await);
                }
                assert_eq!(state.poll(&node, T0 + 10).await.took, Some(epoch), "{plan}");
            }
            let snap = snap.expect("a snapshot was taken");
            assert_eq!(held(&state), total, "{plan}");

            // the database goes back to epoch `kept`
            t.restore(&snap);
            let report = state.poll(&node, T0 + 10).await;
            assert_eq!(report.took, None, "{plan}: an older map is not taken");
            assert!(
                report
                    .refused
                    .iter()
                    .any(|r| r.refusal == Refusal::Older { held: total }),
                "{plan}: the older epochs are refused as older than {total}: {:?}",
                report.refused
            );
            assert_eq!(held(&state), total, "{plan}: the node holds what it took");

            // a forked history above the snapshot is not the node's chain
            let fork = history(&key, total + 1, 1);
            for row in &fork[kept as usize..] {
                crate::ctl::map::publish(&ctl, row)
                    .await
                    .expect("a forked epoch");
            }
            let report = state.poll(&node, T0 + 10).await;
            assert_eq!(report.took, None, "{plan}: a fork is not taken");
            assert_eq!(held(&state), total, "{plan}: the fork changed nothing");

            // the operator's own history, published again over a restore, is not enough: the map key has signed both
            t.restore(&snap);
            for row in &ours[kept as usize..] {
                crate::ctl::map::publish(&ctl, row)
                    .await
                    .expect("the same epoch again");
            }
            assert_eq!(
                state.poll(&node, T0 + 10).await.took,
                None,
                "{plan}: nobody has said which history counts"
            );
            let last = ours.last().expect("a last epoch").parse().expect("a map");
            let next = key.sign(&last.successor(T0 + 10)).expect("signs");
            let counts = ours[kept as usize..]
                .iter()
                .map(|row| (row.epoch, row.hash_of_body()))
                .collect();
            let settled = fixture::root()
                .settle(&next, counts)
                .expect("the root key settles it");
            crate::ctl::map::publish(&ctl, &settled)
                .await
                .expect("the next epoch");
            assert_eq!(
                state.poll(&node, T0 + 10).await.took,
                Some(total + 2),
                "{plan}: the map with the word of the root key is taken"
            );
        }
    });
}

/// D7, `node_config` (4.1 `ctl`: "`node_config` (incl. `desired_release`)", signed with a version inside
/// the message; 2.4: signed items never expire, only a newer signed one replaces them): the writer sets a
/// knob twice, the database goes back to the snapshot with the first value, and a node that read the second
/// never acts on the first again - it serves the second, on the next poll and after a restart (the newest
/// version and its value are kept beside the control cache) - while a value the writer signs after the
/// restore, at a version above the one the node remembers, is taken.
#[test]
fn d7_a_node_never_acts_on_an_older_signed_node_config_value_after_a_rollback_or_a_restart() {
    world(|master| async move {
        let t = Turso::start(1, false).await;
        let c = Cluster::make(&t, &master).await;
        let dir = tempfile::tempdir().expect("a temp folder");
        let cache = dir.path().join("control-cache.json");
        let node = c.node(&t, Some(cache.clone()));
        let at = azinit::util::now();
        set(&c, "d7_knob", "v1", at).await;
        node.poll_once().await.expect("a poll");
        assert_eq!(node.get().config("d7_knob"), Some("v1"));
        let snap = t.snapshot().await;
        set(&c, "d7_knob", "v2", at + 10).await;
        node.poll_once().await.expect("a poll");
        assert_eq!(node.get().config("d7_knob"), Some("v2"));

        t.restore(&snap);
        node.poll_once()
            .await
            .expect("a poll of the restored database");
        assert_eq!(
            node.get().config("d7_knob"),
            Some("v2"),
            "the older signed value is a replay and counts for nothing: the node keeps the second"
        );
        // a restart keeps the memory of what was taken: the same refusal from a new process
        drop(node);
        let again = c.node(&t, Some(cache));
        again.poll_once().await.expect("a poll after the restart");
        assert_eq!(
            again.get().config("d7_knob"),
            Some("v2"),
            "the restarted node refuses the older value too and serves the second"
        );
        // the writer signs the next version above what the node remembers: taken
        set(&c, "d7_knob", "v3", at + 20).await;
        again.poll_once().await.expect("a poll");
        assert_eq!(again.get().config("d7_knob"), Some("v3"));
    });
}

/// D7, what a node HOLDS (2.4: "signed items never expire; only a newer signed epoch replaces them"; 4.1 `ctl`:
/// every signed `node_config` row carries a version): when the database offers an older signed value than the
/// one the node took, the node keeps the one it took - a rolled-back writer takes nothing away from it, and
/// an emergency stop (`rollout_halt`: a halted rollout) it had read does not read as not set. The older row is
/// refused as a replay and the newest accepted VALUE of the row, kept beside its version and signature, is what
/// the node serves (X-DELTA-DESYNC1-1).
#[test]
fn d7_a_node_keeps_the_newest_signed_node_config_value_it_took_when_the_database_offers_an_older_one(
) {
    world(|master| async move {
        let t = Turso::start(1, false).await;
        let c = Cluster::make(&t, &master).await;
        let node = c.node(&t, None);
        let at = azinit::util::now();
        set(&c, "rollout_halt", "0", at).await;
        let snap = t.snapshot().await;
        set(&c, "rollout_halt", "1", at + 10).await;
        node.poll_once().await.expect("a poll");
        assert_eq!(
            node.get().config("rollout_halt"),
            Some("1"),
            "the halt is read"
        );
        t.restore(&snap);
        node.poll_once()
            .await
            .expect("a poll of the restored database");
        assert_eq!(
            node.get().config("rollout_halt"),
            Some("1"),
            "the node keeps the halt it took: the older value is refused, and the key does not vanish"
        );
    });
}

/// D7 with D12 (2.4 "Failure behaviour": with Turso down nodes serve from their cache and signed items never
/// expire; only a newer signed one replaces them): the memory of the newest signed value is a FILE (the sticky
/// file beside the control cache), not a thing of the process. A node took the halt, saw the database go back to
/// the older "not halted" row (the cache it wrote holds that older row), and restarts while the database is
/// gone: it serves the halt it took. When the database answers again with the older row still in it, the halt
/// stands; the operator's newer signed value lifts it.
#[test]
fn d7_a_node_keeps_the_newest_signed_node_config_value_across_a_restart_without_the_database() {
    world(|master| async move {
        let t = Turso::start(1, false).await;
        let c = Cluster::make(&t, &master).await;
        let dir = tempfile::tempdir().expect("a temp folder");
        let cache = dir.path().join("control-cache.json");
        let node = c.node(&t, Some(cache.clone()));
        let at = azinit::util::now();
        set(&c, "rollout_halt", "0", at).await;
        let snap = t.snapshot().await;
        set(&c, "rollout_halt", "1", at + 10).await;
        node.poll_once().await.expect("a poll");
        assert_eq!(node.get().config("rollout_halt"), Some("1"));
        t.restore(&snap);
        node.poll_once()
            .await
            .expect("a poll of the restored database");
        assert_eq!(
            node.get().config("rollout_halt"),
            Some("1"),
            "kept across the rollback"
        );

        // the node restarts while the database is gone: its cache holds the rolled-back row, its sticky file the value it took
        t.unreachable(true);
        drop(node);
        let again = Arc::new(c.node(&t, Some(cache)));
        again.start().await;
        assert_eq!(
            again.get().config("rollout_halt"),
            Some("1"),
            "the restarted node serves the halt it took, from the file that remembers it"
        );

        // the database answers again with the older row still in it: the halt stands; a newer signed value lifts it
        t.unreachable(false);
        again.poll_once().await.expect("a poll");
        assert_eq!(again.get().config("rollout_halt"), Some("1"));
        set(&c, "rollout_halt", "0", at + 20).await;
        again.poll_once().await.expect("a poll");
        assert_eq!(
            again.get().config("rollout_halt"),
            Some("0"),
            "the operator's newer signed value lifts the halt"
        );
    });
}
