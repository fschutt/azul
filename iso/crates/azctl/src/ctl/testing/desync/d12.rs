//! D12 (ARCH29 9.10.10): Turso is unreachable for a day. Must hold: nodes serve from their cache, signed items
//! never expire, everything catches up after (`planning/architecture.md` 2.4 "Failure behaviour": "Turso down:
//! nodes serve from cache, where signed items (the map, the endpoints document, `node_config`, prices) never
//! expire; only a newer signed epoch replaces them"; 4.1 `ctl`: "nodes serve from cache").
//!
//! The day is `Control::extra_age` (the test fault that ages the copy: 1.4 rule 2, a clock that is not the
//! test's), an hour per step, and the outage is [`Turso::unreachable`]: every request is a connection that closes
//! with nothing sent. What is NOT here: the `service-lost` page (the health prober's rules, S41: the prober is
//! not built; the page the nodes' heartbeat rows could raise cannot be written while they cannot reach the
//! database either), and the write gate of today's S3 front (`is_fresh`: writes are refused once the copy is a day
//! old - code the target deletes with the S3 front, 2.5).

use azinit::s3d::map::MapState;
use azlin_proto::placement::sign::MapKey;
use azlin_proto::rowsig;

use super::d7::{history, T0};
use super::*;

const HOUR: i64 = 3_600;

/// What a node serves from its copy: the bucket, the long-lived key (it opens), the signed knob.
fn serves(node: &Control, c: &Cluster, knob: &str, hour: i64) {
    let st = node.get();
    assert!(
        st.bucket("bk1").is_some(),
        "hour {hour}: the bucket is served"
    );
    let key = st.access_key(&c.key_id, azinit::util::now());
    assert_eq!(
        key.map(|(secret, _)| secret),
        Some(c.key_secret.as_str()),
        "hour {hour}: the long-lived key opens with its secret"
    );
    assert_eq!(
        st.config("d12_knob"),
        Some(knob),
        "hour {hour}: the signed knob"
    );
}

/// D12, the control cache and the signed knob: the database is gone for 26 hours while the node polls every hour;
/// every poll finds nobody, and the node serves what it read - its bucket, its key, the knob - at every hour, also
/// as a node that restarts in the middle of the outage (the cache file is its memory). AzCtl, which reaches the
/// database, signs a new value on the way; when the database answers again the first poll takes it, and the copy is
/// fresh again.
#[test]
fn d12_a_node_serves_from_its_cache_for_a_day_without_the_database_and_catches_up_after() {
    world(|master| async move {
        let t = Turso::start(1, false).await;
        let c = Cluster::make(&t, &master).await;
        let dir = tempfile::tempdir().expect("a temp folder");
        let cache = dir.path().join("control-cache.json");
        let node = c.node(&t, Some(cache.clone()));
        let at = azinit::util::now();
        rowsig::set_config(&c.ctl.client, &c.master, "d12_knob", "v1", at)
            .await
            .expect("a signed knob");
        node.poll_once().await.expect("a poll");
        serves(&node, &c, "v1", 0);
        assert!(node.is_fresh(), "read a moment ago");

        t.unreachable(true);
        for hour in 1..=26 {
            node.extra_age
                .fetch_add(HOUR, std::sync::atomic::Ordering::Relaxed);
            assert!(
                node.poll_once().await.is_err(),
                "hour {hour}: nobody answers"
            );
            serves(&node, &c, "v1", hour);
            if hour == 12 {
                let again = Arc::new(c.node(&t, Some(cache.clone())));
                again.start().await;
                serves(&again, &c, "v1", hour);
            }
            if hour == 13 {
                // the outage is the nodes': AzCtl reaches the database and signs the next value
                t.unreachable(false);
                rowsig::set_config(&c.ctl.client, &c.master, "d12_knob", "v2", at + 20)
                    .await
                    .expect("the next value");
                t.unreachable(true);
            }
        }
        // the database answers again
        t.unreachable(false);
        node.extra_age
            .store(0, std::sync::atomic::Ordering::Relaxed);
        node.poll_once()
            .await
            .expect("the first poll after the outage");
        serves(&node, &c, "v2", 27);
        assert!(node.is_fresh(), "the copy is fresh again");
    });
}

/// D12, the map (4.1 `ctl`: "every signed map epoch"): the node holds epoch 1 and the database is gone; every poll
/// answers an error and keeps the map in use, for 26 hours; the next epoch, signed meanwhile, is taken by the first
/// poll after it. A map does not expire: only a newer signed epoch replaces it.
#[test]
fn d12_a_node_keeps_its_map_while_the_database_is_gone_and_takes_the_next_epoch_after() {
    world(|_master| async move {
        let t = Turso::start(1, false).await;
        let ctl = t.ctl();
        ctl.apply_schema().await.expect("the schema");
        let key = MapKey::from_seed(0, [9; 32]);
        let root = key.root_row(T0);
        ctl.client
            .execute(
                "insert into map_keys (gen, pubkey, vouched_by, vouch, activated_at, created_at) values (?, ?, ?, ?, ?, ?)",
                args![root.gen, root.pubkey.as_str(), root.vouched_by, root.vouch.clone(), root.activated_at, T0],
            )
            .await
            .expect("the map key");
        let maps = history(&key, 2, 0);
        crate::ctl::map::publish(&ctl, &maps[0])
            .await
            .expect("epoch 1");
        let state = MapState::load("eu1", vec![key.pin(0)], false, None);
        let node = t.client(Some(t.node_token("n1")));
        assert_eq!(state.poll(&node, T0 + 10).await.took, Some(1));

        t.unreachable(true);
        for hour in 1..=26 {
            let report = state.poll(&node, T0 + 10 + hour * HOUR).await;
            assert!(
                report.error.is_some(),
                "hour {hour}: the read failed: {report:?}"
            );
            assert_eq!(report.took, None, "hour {hour}");
            assert_eq!(
                state.current().map(|c| c.map.epoch),
                Some(1),
                "hour {hour}: the map in use stays"
            );
            if hour == 13 {
                t.unreachable(false);
                crate::ctl::map::publish(&ctl, &maps[1])
                    .await
                    .expect("epoch 2");
                t.unreachable(true);
            }
        }
        t.unreachable(false);
        assert_eq!(
            state.poll(&node, T0 + 10 + 27 * HOUR).await.took,
            Some(2),
            "the next epoch is taken when the database answers"
        );
    });
}
