//! D11 (ARCH29 9.10.10): rows stamped in the future - a clock stepped back. Must hold: freshness comes from epochs,
//! not wall clocks; a future stamp is clamped (X-AR2-C1, X-DELTA-NODE-INIT-26, B3-12; `planning/architecture.md` 1.4
//! rule 2, clock faults, and S40, time).
//!
//! The unit tests of the clamp are in `azinit` (`util/stamp.rs`, `s3d/control.rs`, `s3d/leader_jobs.rs`,
//! `s3d/offsite_tests.rs`, `s3d/pg/scrub_tests.rs`): a stamp ahead of the clock by more than a step has no age, a
//! freshness test takes it as stale and a schedule as due. These are the two scenarios over a database: a node that
//! restarts on a cache a clock that was ahead wrote, and a heartbeat whose node clock is a year ahead.

use azlin_proto::alerts::{self, Alert};
use azlin_proto::watcher;

use super::*;

/// D11, the node's own copy of the control tables: its cache file was written by a clock a day ahead (a bad RTC
/// before SNTP), the clock was corrected, and the node restarts with the database unreachable. It serves from
/// the cache (4.1 `ctl`: "nodes serve from cache"), and the cache is STALE: a node that took a stamp from the
/// future for fresh accepted writes against a copy that may hold none of the revocations since, for as long as
/// the clock needed to catch up (X-AR2-C1). When the database is back the first poll stamps the copy again.
#[test]
fn d11_a_node_that_restarts_on_a_cache_a_clock_ahead_wrote_does_not_take_it_for_fresh() {
    world(|master| async move {
        let t = Turso::start(1, false).await;
        let c = Cluster::make(&t, &master).await;
        let dir = tempfile::tempdir().expect("a temp folder");
        let cache = dir.path().join("control-cache.json");
        let node = c.node(&t, Some(cache.clone()));
        node.poll_once().await.expect("a poll");
        assert!(node.is_fresh(), "a copy read a moment ago");
        // the file as a clock a day ahead wrote it
        let text = std::fs::read_to_string(&cache).expect("the cache file");
        let mut snap: serde_json::Value = serde_json::from_str(&text).expect("the cache is JSON");
        snap["fetched_at"] = serde_json::json!(azinit::util::now() + 86_400);
        std::fs::write(&cache, snap.to_string()).expect("the cache rewritten");
        // the node restarts; the database does not answer (a closed port)
        let dead = azinit::util::http::control_client(
            "libsql://127.0.0.1:1?tls=0",
            Some(t.node_token("n1")),
        );
        let restarted = Arc::new(c.node_at(dead, Some(cache.clone())));
        restarted.start().await;
        assert!(restarted.is_loaded(), "it serves from the cache");
        assert!(
            !restarted.is_fresh(),
            "a stamp a day ahead is stale, never fresh"
        );
        // the database is back: the first poll stamps the copy again
        let back = Arc::new(c.node(&t, Some(cache)));
        back.start().await;
        assert!(back.is_fresh(), "stamped again by this clock");
    });
}

/// The alerts the watcher raises over the database at `now`.
async fn alert_keys(c: &ControlClient, now: i64) -> Vec<String> {
    let tables = watcher::read_tables(c, now).await.expect("the tables");
    let facts = watcher::facts_from(&tables, now, Secs::new(120), None);
    alerts::evaluate(&facts).iter().map(Alert::key).collect()
}

/// D11, a heartbeat's age (4.1 `tele`; `Heard`, ARCH27 K8-9: "a heartbeat's age is read on one clock"): the node
/// writes `reported_at` by its own clock and the database stamps `received_at` by its own. Node 1's clock is a
/// year AHEAD and it died an hour ago: its last heartbeat is as old as the database took it, and the watcher
/// pages `node-down`; a stamp from the future never reads as fresh. Node 2's clock is an hour BEHIND and it is
/// alive: the database took its heartbeat seconds ago, and it is not paged. Freshness is the database's epoch,
/// not a wall clock of a node.
#[test]
fn d11_a_heartbeat_is_as_old_as_the_database_took_it_whatever_the_nodes_clock_says() {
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
        // (node, the node's own stamp, how many seconds ago the database took the heartbeat by ITS clock)
        let now = azinit::util::now();
        let beats = [
            (1i64, now + 365 * 86_400, 3_600i64),
            (2, now - 3_600, 10),
            (3, now - 30, 10),
        ];
        for (slot, (id, reported, took)) in beats.into_iter().enumerate() {
            rw.execute(
                "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(?, 1, ?, ?, 'x', 'x', 'h:1', 'http://n', 0)",
                args![id, slot as i64, format!("n{id}")],
            )
            .await
            .expect("a node");
            rw.execute(
                &format!(
                    "insert into node_status(node_id, release, reported_at, received_at, ready, missing_pieces, failed_disks) values(?, 'v1', ?, {} - ?, 1, 0, '')",
                    azlin_proto::control::DB_NOW_SQL
                ),
                args![id, reported, took],
            )
            .await
            .expect("a heartbeat");
        }
        let down: Vec<String> = alert_keys(rw, now)
            .await
            .into_iter()
            .filter(|k| k.starts_with("node-down:"))
            .collect();
        assert_eq!(
            down,
            ["node-down:n1"],
            "only the node whose heartbeat the database took an hour ago is down"
        );
    });
}
