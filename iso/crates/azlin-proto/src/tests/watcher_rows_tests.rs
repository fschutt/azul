//! Fixture Turso rows through the watcher's readers into the facts, and on into the alerts.

use super::*;
use crate::alerts::{Alert, Class, Mark, NodeConditions};
use crate::control::{Count, NodeStatus};
use crate::creds::epoch_of;
use crate::hrana::Value;
use crate::upgrade_mark::UpgradeMark;

const NOW: i64 = 1_791_590_400;
const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

fn rows(cols: &[&str], data: Vec<Vec<Value>>) -> Rows {
    Rows {
        cols: cols.iter().map(|c| c.to_string()).collect(),
        rows: data,
        ..Default::default()
    }
}

fn block_row(id: i64, name: &str) -> Vec<Value> {
    args![
        id,
        name,
        format!("https://{name}.example"),
        "pk",
        2i64,
        1i64,
        NOW - 90 * DAY
    ]
}

fn node_row(id: i64, block: i64, slot: i64, dc: Option<&str>) -> Vec<Value> {
    args![
        id,
        block,
        slot,
        format!("secret-host-{id}.example.com"),
        "203.0.113.9:7000",
        dc,
        NOW - 30 * DAY
    ]
}

/// The status row of a node that reports: `failed` disks, `missing` pieces, its `conditions`.
fn status_row(id: i64, failed: &str, missing: i64, conditions: Option<&str>) -> Vec<Value> {
    args![
        id,
        NOW - 10,
        true,
        missing,
        failed,
        NOW + 20 * DAY,
        conditions
    ]
}

/// The newest boot of a node: `phase`, `upgrade`, `release`.
fn boot_row(id: i64, phase: &str, upgrade: Option<&str>, release: &str) -> Vec<Value> {
    args![
        id,
        format!("boot-canary-{id}"),
        NOW - HOUR,
        NOW - 30,
        phase,
        release,
        upgrade,
        true,
        0i64
    ]
}

/// Two blocks of 2+1: block 1 spread over three datacenters, block 2 all in one; node 2 with two
/// failed disks, node 3 serving a stale DNS answer for an hour, node 4 stuck in an update, node 5
/// after a crash-loop rollback, node 6 whose certificate expired; a token server with errors.
fn fixture() -> Tables {
    let cur = epoch_of(NOW) as i64;
    Tables {
        blocks: rows(
            &[
                "id",
                "name",
                "endpoint",
                "box_pubkey",
                "k",
                "m",
                "created_at",
            ],
            vec![
                block_row(1, "bucket-canary-1"),
                block_row(2, "bucket-canary-2"),
            ],
        ),
        nodes: rows(
            &[
                "id",
                "block_id",
                "slot",
                "name",
                "cluster_addr",
                "datacenter",
                "created_at",
            ],
            vec![
                node_row(1, 1, 0, Some("DC-A-1")),
                node_row(2, 1, 1, Some("DC-A-2")),
                node_row(3, 1, 2, Some("DC-B-3")),
                node_row(4, 2, 0, Some("DC-A-14")),
                node_row(5, 2, 1, Some("DC-A-14")),
                node_row(6, 2, 2, Some("DC-A-14")),
            ],
        ),
        status: rows(
            &[
                "node_id",
                "reported_at",
                "ready",
                "missing_pieces",
                "failed_disks",
                "token_until",
                "conditions",
            ],
            vec![
                status_row(1, "", 0, None),
                status_row(2, "sdb,sdc", 0, Some("{}")),
                status_row(
                    3,
                    "",
                    0,
                    Some(&format!(r#"{{"dns_stale_since":{}}}"#, NOW - HOUR)),
                ),
                status_row(4, "", 0, Some("not json")),
                status_row(5, "", 0, None),
                status_row(6, "", 0, None),
            ],
        ),
        smart: rows(&["node_id", "disk", "pending", "reallocated"], vec![]),
        events: rows(
            &["node_id", "kind", "at"],
            vec![args![6i64, "tls_expired", NOW - 600]],
        ),
        boots: rows(
            &[
                "node_id",
                "boot_id",
                "started_at",
                "updated_at",
                "phase",
                "release",
                "upgrade",
                "clock_ok",
                "dropped",
            ],
            vec![
                boot_row(1, "serving", None, "v1.0.0-canary"),
                boot_row(
                    4,
                    "s3d-started",
                    Some(&UpgradeMark::Pending("v2.0.0-canary".into()).to_string()),
                    "v2.0.0-canary",
                ),
                boot_row(
                    5,
                    "serving",
                    Some(&UpgradeMark::Rollback("v2.0.0-canary".into()).to_string()),
                    "v1.0.0-canary",
                ),
            ],
        ),
        crashes: rows(&["node_id", "at"], vec![args![5i64, NOW - 2 * HOUR]]),
        certs: rows(
            &["block_id", "not_after"],
            vec![args![1i64, NOW + 60 * DAY], args![2i64, NOW + 60 * DAY]],
        ),
        sealed: rows(
            &["block_id", "epoch"],
            vec![
                args![1i64, cur],
                args![1i64, cur + 1],
                args![2i64, cur],
                args![2i64, cur + 1],
            ],
        ),
        tokens: rows(
            &["id", "token_until", "delivered"],
            vec![args![1i64, NOW + 20 * DAY, None::<i64>]],
        ),
        errors: rows(&["n"], vec![args![2i64]]),
        service: rows(
            &["service", "reported_at", "token_until"],
            vec![args!["token-server", NOW - 600, NOW + 60 * DAY]],
        ),
        canary: rows(&["at", "failed_at"], vec![]),
        capacity: rows(&["at", "growth", "fill", "closed"], vec![]),
        reversals: rows(&["n"], vec![args![1i64]]),
        late: rows(&["n"], vec![args![0i64]]),
        own_certs: rows(&["node_id", "not_after"], vec![]),
        renewals: rows(&["node_id", "phase", "attempts"], vec![]),
        ct: rows(&["n"], vec![args![0i64]]),
        // no export node named, no operator's grant of the last hour
        exported: rows(&["at"], vec![]),
        export_nodes: rows(&["value"], vec![]),
        credentials: rows(&["at"], vec![]),
        unreported: rows(&["at"], vec![]),
        moves: rows(&["bucket", "value", "block_id"], vec![]),
        s3: rows(
            &["block_id", "requests", "errors", "p99_min", "samples"],
            vec![],
        ),
        daily: rows(&["at"], vec![]),
        missing: vec![],
    }
}

/// A node's `tls_pin` event and its metadata disk's `disk_full` (events_sql reads that kind at
/// error level only: a data disk's is a warning) reach its facts, and azctl's
/// `operator_credential` event of the control plane the service's; each opens its page.
#[test]
fn a_pin_refusal_a_full_metadata_disk_and_an_operators_grant_reach_the_facts() {
    let mut t = fixture();
    t.events.rows.push(args![1i64, "tls_pin", NOW - HOUR]);
    t.events.rows.push(args![2i64, "disk_full", NOW - HOUR]);
    t.credentials = rows(&["at"], vec![args![NOW - 600]]);
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let n = |id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(n(1).tls_pin_at, Some(NOW - HOUR));
    assert_eq!(n(2).meta_disk_full_at, Some(NOW - HOUR));
    assert_eq!(n(1).meta_disk_full_at, None);
    assert_eq!(f.service.operator_credential_at, Some(NOW - 600));
    let keys: Vec<String> = alerts::evaluate(&f).iter().map(Alert::key).collect();
    for k in ["tls-pin:n1", "meta-disk-full:n2", "operator-credential"] {
        assert!(keys.iter().any(|x| x == k), "{k}: {keys:?}");
    }
    assert!(
        events_sql().contains("(kind in ('disk_full') and level = 'error')"),
        "a data disk that fills is no page"
    );
    let mut none = fixture();
    none.credentials = rows(&["at"], vec![vec![Value::Null]]);
    let f = facts_from(
        &none,
        NOW,
        crate::units::Secs::new(120),
        Some(NOW + 3 * DAY),
    );
    assert_eq!(
        f.service.operator_credential_at, None,
        "max(at) of no event"
    );
}

/// ARCH29 9.11.5 (R14, lane ARCH31-4R): the token server's `restore_unreported` event of the control plane reaches the service's facts, stamped by the
/// Worker's clock, and opens its page; no event is no fact.
#[test]
fn the_restore_unreported_event_reaches_the_facts_and_pages() {
    let mut t = fixture();
    t.unreported = rows(&["at"], vec![args![NOW - 600]]);
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    assert_eq!(
        f.service.restore_unreported_at.map(|t| t.get()),
        Some(NOW - 600)
    );
    let keys: Vec<String> = alerts::evaluate(&f).iter().map(Alert::key).collect();
    assert!(keys.iter().any(|x| x == "restore-unreported"), "{keys:?}");
    let mut none = fixture();
    none.unreported = rows(&["at"], vec![vec![Value::Null]]);
    let f = facts_from(
        &none,
        NOW,
        crate::units::Secs::new(120),
        Some(NOW + 3 * DAY),
    );
    assert_eq!(f.service.restore_unreported_at, None, "max(at) of no event");
}

/// A control database that records the requests it gets and answers every statement with no rows.
struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl HttpPost for Recorder {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        let text = String::from_utf8_lossy(&body).into_owned();
        let statements = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v["requests"].as_array().map(Vec::len))
            .unwrap_or(1)
            .saturating_sub(1);
        if let Ok(mut seen) = self.0.lock() {
            seen.push(text);
        }
        let ok = serde_json::json!({"type": "ok", "response": {"type": "execute", "result": {"cols": [], "rows": []}}});
        let mut results = vec![ok; statements];
        results.push(serde_json::json!({"type": "ok", "response": {"type": "close"}}));
        let answer = serde_json::to_vec(&serde_json::json!({ "results": results }))
            .map_err(|e| e.to_string())
            .map(|bytes| (200u16, bytes));
        Box::pin(async move { answer })
    }
}

/// Polls `f` to its end; the double's futures are ready at once.
fn block_on<F: std::future::Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    for _ in 0..1000 {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
    panic!("the future did not end");
}

/// REVIEW28 B2-7: a node stamps its events with its own clock, and the watcher read them with no
/// upper bound (`at > ?` alone): a node whose clock ran ahead kept a paged event "recent" for the skew
/// and a day beyond the fault. The read carries the same bound as the S3 samples (`now` plus the
/// clock-ahead bound), through the watcher's own read, and its window is both ends. The time it
/// judges is the database's receipt of the row, else the node's stamp of a row from before.
#[test]
fn events_sql_ignores_a_row_stamped_past_the_clock_ahead_bound() {
    let sql = events_sql();
    assert!(
        sql.contains("coalesce(received_at, at) > ? and coalesce(received_at, at) <= ?"),
        "{sql}"
    );
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let client = crate::hrana::Client::new(Recorder(seen.clone()), "libsql://db.example", None);
    let read = block_on(read_health_tables(&client, NOW, &mut Vec::new()));
    assert!(read.is_ok(), "the double answers every statement");
    let requests = seen.lock().unwrap().clone();
    let events: Vec<&String> = requests
        .iter()
        .filter(|r| r.contains("from node_events") && r.contains("kind in ("))
        .collect();
    assert_eq!(
        events.len(),
        1,
        "one read of the paged events: {requests:?}"
    );
    let back = NOW - alerts::EVENT_WINDOW_SECS.to_i64();
    let ahead = NOW + alerts::CLOCK_AHEAD_SECS.to_i64();
    for end in [back, ahead] {
        assert!(
            events[0].contains(&end.to_string()),
            "{end} is not an argument of the read: {}",
            events[0]
        );
    }
}

/// DURABLE27 round 2: a node's `disks_missing` event (the map names its disks and none mounts)
/// reaches its facts and opens its page; the watcher's query reads that kind.
#[test]
fn round2_a_disks_missing_event_reaches_the_facts_and_pages() {
    let mut t = fixture();
    t.events.rows.push(args![2i64, "disks_missing", NOW - HOUR]);
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let n = |id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(n(2).disks_missing_at, Some(NOW - HOUR));
    assert_eq!(n(1).disks_missing_at, None);
    let keys: Vec<String> = alerts::evaluate(&f).iter().map(Alert::key).collect();
    assert!(keys.iter().any(|x| x == "disks-missing:n2"), "{keys:?}");
    let sql = events_sql();
    assert!(sql.contains("'disks_missing'"), "{sql}");
}

/// REVIEW28 B4-3, B4-5 / X-DELTA-NODE-DATA-1: the copier's two notices were `offsite_error`, an Info
/// kind no rule reads, so nothing paged. As their own paged kinds they reach the facts through the
/// watcher's readers and open their pages, and the watcher's query asks for them.
#[test]
fn x_delta_node_data_1_set_aside_and_purge_burst_events_reach_the_facts_and_page() {
    let mut t = fixture();
    t.events
        .rows
        .push(args![2i64, "offsite_unreadable", NOW - HOUR]);
    t.events
        .rows
        .push(args![2i64, "offsite_purge_burst", NOW - 2 * HOUR]);
    // the old kind, which nothing reads: no page
    t.events.rows.push(args![1i64, "offsite_error", NOW - HOUR]);
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let n = |id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(
        n(2).offsite_unreadable_at.map(|t| t.get()),
        Some(NOW - HOUR)
    );
    assert_eq!(
        n(2).offsite_purge_burst_at.map(|t| t.get()),
        Some(NOW - 2 * HOUR)
    );
    assert_eq!(n(1).offsite_unreadable_at, None);
    assert_eq!(n(1).offsite_purge_burst_at, None);
    let keys: Vec<String> = alerts::evaluate(&f).iter().map(Alert::key).collect();
    assert!(
        keys.iter().any(|x| x == "offsite-unreadable:n2"),
        "{keys:?}"
    );
    assert!(
        keys.iter().any(|x| x == "offsite-purge-burst:n2"),
        "{keys:?}"
    );
    assert!(
        !keys
            .iter()
            .any(|x| x.contains("n1") && x.starts_with("offsite")),
        "{keys:?}"
    );
    let sql = events_sql();
    assert!(
        sql.contains("'offsite_unreadable'") && sql.contains("'offsite_purge_burst'"),
        "{sql}"
    );
}

/// X-AR3-N6: the node's `schema_behind` event reaches its facts through the watcher's reader and opens
/// its page, and the watcher's query asks for the kind.
#[test]
fn x_ar3_n6_the_schema_behind_event_reaches_the_facts_and_pages() {
    let mut t = fixture();
    t.events.rows.push(args![2i64, "schema_behind", NOW - HOUR]);
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let at = |id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.schema_behind_at)
            .map(|t| t.get())
    };
    assert_eq!(at(2), Some(NOW - HOUR));
    assert_eq!(at(1), None);
    let keys: Vec<String> = alerts::evaluate(&f).iter().map(Alert::key).collect();
    assert!(keys.iter().any(|x| x == "schema-behind:n2"), "{keys:?}");
    assert!(!keys.iter().any(|x| x == "schema-behind:n1"), "{keys:?}");
    assert!(events_sql().contains("'schema_behind'"), "{}", events_sql());
}

/// X-DELTA-NODE5-12: the node's `offsite_snapshot_stale` event reaches its facts and opens its page.
#[test]
fn x_delta_node5_12_the_snapshot_stale_event_reaches_the_facts_and_pages() {
    let mut t = fixture();
    t.events
        .rows
        .push(args![2i64, "offsite_snapshot_stale", NOW - HOUR]);
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let at = |id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.offsite_snapshot_stale_at)
            .map(|t| t.get())
    };
    assert_eq!(at(2), Some(NOW - HOUR));
    assert_eq!(at(1), None);
    let keys: Vec<String> = alerts::evaluate(&f).iter().map(Alert::key).collect();
    assert!(
        keys.iter().any(|x| x == "offsite-snapshot-stale:n2"),
        "{keys:?}"
    );
    assert!(events_sql().contains("'offsite_snapshot_stale'"));
}

/// X-DELTA-OFFSITE4-7: the node's `restore_altered` event reaches its facts and opens its page.
#[test]
fn x_delta_offsite4_7_the_restore_altered_event_reaches_the_facts_and_pages() {
    let mut t = fixture();
    t.events
        .rows
        .push(args![2i64, "restore_altered", NOW - HOUR]);
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let at = |id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.restore_altered_at)
            .map(|t| t.get())
    };
    assert_eq!(at(2), Some(NOW - HOUR));
    assert_eq!(at(1), None);
    let keys: Vec<String> = alerts::evaluate(&f).iter().map(Alert::key).collect();
    assert!(keys.iter().any(|x| x == "restore-altered:n2"), "{keys:?}");
    assert!(events_sql().contains("'restore_altered'"));
}

/// The bucket moves' freeze knobs reach their blocks' facts: one that names another block than its
/// bucket's row is a sweep pending onto the row's block (the oldest counts), one that names the
/// row's own block a move in its freeze there; a knob that does not parse says nothing.
#[test]
fn the_bucket_moves_freeze_knobs_reach_their_blocks() {
    let mut t = fixture();
    t.moves = rows(
        &["bucket", "value", "block_id"],
        vec![
            args!["d-a", "1:1000", 2i64],
            args!["d-b", "1:2000", 1i64],
            args!["d-c", "1:500", 2i64],
            args!["d-d", "not a knob", 2i64],
        ],
    );
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let b = |id: i64| {
        f.blocks
            .iter()
            .find(|b| b.id == id)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(b(2).move_sweep_pending_since, Some(500));
    assert_eq!(b(2).move_frozen_since, None);
    assert_eq!(b(1).move_frozen_since, Some(2000));
    assert_eq!(b(1).move_sweep_pending_since, None);
    assert!(MOVES_SQL.contains("bucket_move_freeze:"), "{MOVES_SQL}");
}

/// TESTREVIEW27 watcher_rows_tests.rs:211: the kinds the facts read and the kinds the query asks
/// for were two hand-kept lists. The query is made of [`PAGED_EVENT_KINDS`]; each kind the facts
/// take (`event_at(n.id, "...")` in watcher.rs) is one of them, and each of them is taken.
#[test]
fn every_event_kind_the_facts_read_is_in_events_sql() {
    let src = include_str!("../watcher.rs");
    let read: Vec<&str> = src
        .split("event_at(n.id, \"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    let paged = paged_event_kinds();
    assert!(read.len() >= paged.len(), "{read:?}");
    let sql = events_sql();
    for k in &read {
        assert!(
            paged.contains(k) || *k == "disk_full",
            "the facts read {k}, the query never asks for it"
        );
        assert!(
            sql.contains(&format!("'{k}'")),
            "{k} is not in the query: {sql}"
        );
    }
    for k in &paged {
        assert!(read.contains(k), "the query asks for {k}, no fact takes it");
    }
    // each of them, as a row of the query's answer, reaches ITS fact of the node and no other (P2-TS2): the check
    // here was that "something about node 1 changed", so a kind mapped to the wrong field passed
    let kinds: Vec<&str> = EVENT_FACTS.iter().map(|(k, _)| *k).collect();
    for k in &paged {
        assert!(
            kinds.contains(k),
            "the query asks for {k}: no row of EVENT_FACTS says which fact it sets"
        );
    }
    for k in &kinds {
        assert!(
            *k == "disk_full" || paged.contains(k),
            "{k} is in EVENT_FACTS and the query never asks for it"
        );
    }
    let node_of = |f: &alerts::Facts, id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .cloned()
            .unwrap_or_default()
    };
    let base = facts_from(
        &fixture(),
        NOW,
        crate::units::Secs::new(120),
        Some(NOW + 3 * DAY),
    );
    for (kind, fact) in EVENT_FACTS {
        let mut t = fixture();
        t.events.rows.push(args![1i64, kind, NOW - HOUR]);
        let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
        let n1 = node_of(&f, 1);
        assert_eq!(
            fact(&n1),
            Some(NOW - HOUR),
            "{kind}: the event did not reach its fact"
        );
        for (other, other_fact) in EVENT_FACTS {
            if other != kind {
                assert_eq!(
                    other_fact(&n1),
                    other_fact(&node_of(&base, 1)),
                    "{kind} also set the fact of {other}"
                );
            }
        }
        for n in f.nodes.iter().filter(|n| n.id != 1) {
            assert_eq!(
                fact(n),
                fact(&node_of(&base, n.id)),
                "{kind}: node {} took node 1's event",
                n.id
            );
        }
    }
}

/// The fact of a node each paged event kind sets: the whole mapping, one row per kind (REVIEW28 P2-TS2).
type EventFact = fn(&alerts::NodeFacts) -> Option<i64>;

const EVENT_FACTS: [(&str, EventFact); 20] = [
    ("tls_expired", |n| n.tls_expired_at),
    ("piece_lost", |n| n.piece_lost_at),
    ("map_refused", |n| n.map_refused_at),
    ("operator_orders", |n| n.operator_orders_at),
    ("pg_at_risk", |n| n.pg_at_risk_at),
    ("disk_attention", |n| n.disk_attention_at),
    ("disks_server_wide", |n| n.disks_server_wide_at),
    ("disks_missing", |n| n.disks_missing_at),
    ("meta_corrupt", |n| n.meta_corrupt_at),
    ("offsite_lag", |n| n.offsite_lag_at),
    ("offsite_missing", |n| n.offsite_missing_at),
    ("offsite_gap", |n| n.offsite_gap_at),
    ("offsite_unreadable", |n| {
        n.offsite_unreadable_at.map(crate::units::UnixSecs::get)
    }),
    ("offsite_purge_burst", |n| {
        n.offsite_purge_burst_at.map(crate::units::UnixSecs::get)
    }),
    ("schema_behind", |n| {
        n.schema_behind_at.map(crate::units::UnixSecs::get)
    }),
    ("offsite_snapshot_stale", |n| {
        n.offsite_snapshot_stale_at.map(crate::units::UnixSecs::get)
    }),
    ("restore_altered", |n| {
        n.restore_altered_at.map(crate::units::UnixSecs::get)
    }),
    ("events_dropped", |n| n.events_dropped_at),
    ("tls_pin", |n| n.tls_pin_at),
    ("disk_full", |n| n.meta_disk_full_at),
];

#[test]
fn the_open_reversals_of_the_payment_side_reach_the_facts() {
    let f = facts_from(
        &fixture(),
        NOW,
        crate::units::Secs::new(120),
        Some(NOW + 3 * DAY),
    );
    assert_eq!(f.service.open_reversals, Some(1));
    let mut none = fixture();
    none.reversals = rows(&["n"], vec![]);
    let f = facts_from(
        &none,
        NOW,
        crate::units::Secs::new(120),
        Some(NOW + 3 * DAY),
    );
    assert_eq!(
        f.service.open_reversals, None,
        "a count nobody read is no 0 (an older database without payments): the class is blind"
    );
    assert!(
        f.blind().contains(&Class::PaymentReversal),
        "{:?}",
        f.blind()
    );
}

#[test]
fn fixture_turso_rows_become_the_facts_the_rules_read() {
    let f = facts_from(
        &fixture(),
        NOW,
        crate::units::Secs::new(120),
        Some(NOW + 3 * DAY),
    );
    assert_eq!(f.now, NOW);
    assert_eq!(f.blocks.len(), 2);
    assert_eq!(f.nodes.len(), 6);
    assert_eq!(f.blocks[0].survives_dc_loss, Some(true));
    assert_eq!(f.blocks[1].survives_dc_loss, Some(false));
    assert_eq!(f.blocks[0].cert_not_after, Some(NOW + 60 * DAY));
    assert_eq!(f.blocks[0].sealed_epochs.len(), 2);
    let n = |id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(n(2).failed_disks, 2);
    assert_eq!(n(3).conditions.dns_stale_since, Some(NOW - HOUR));
    assert_eq!(n(2).conditions, NodeConditions::default());
    assert_eq!(n(4).conditions, NodeConditions::default(), "not json");
    assert_eq!(n(1).reported_at, Some(NOW - 10));
    assert_eq!(n(1).token_until, Some(NOW + 20 * DAY));
    assert_eq!(
        n(4).boot.as_ref().and_then(|b| b.upgrade.clone()),
        Some(UpgradeMark::Pending("v2.0.0-canary".into()).to_string())
    );
    assert_eq!(
        n(4).boot.as_ref().map(|b| b.phase.as_str()),
        Some("s3d-started")
    );
    assert_eq!(n(2).boot, None, "no boot row");
    assert_eq!(n(5).crash_rollback_at, Some(NOW - 2 * HOUR));
    assert_eq!(n(6).tls_expired_at, Some(NOW - 600));
    assert_eq!(f.service.server_errors, Some(2));
    assert_eq!(f.service.token_server_tick_at, Some(NOW - 600));
    assert_eq!(f.service.token_server_token_until, Some(NOW + 60 * DAY));
    assert_eq!(f.service.watcher_token_until, Some(NOW + 3 * DAY));
    let mut keys: Vec<String> = alerts::evaluate(&f).iter().map(Alert::key).collect();
    keys.sort();
    // node 2's two failed disks: the first uses block 1's margin, the second is the second
    // problem the block pages for
    assert_eq!(
        keys,
        vec![
            "block-second-fault:b1",
            // no canary round on record, servers for 30 days (M41)
            "canary-stalled",
            "cert-expired:b2",
            "crash-loop-rollback:n5",
            "dc-loss:b2",
            "disk-failed:n2",
            "dns-stale:n3",
            // the fixture's one open SEPA return or chargeback
            "payment-reversal",
            "token-server-errors",
            "upgrade-stuck:n4",
            "watcher-token-ending",
        ]
    );
}

#[test]
fn a_datacenter_unknown_for_one_node_makes_no_claim_either_way() {
    let mut t = fixture();
    t.nodes = rows(
        &["id", "block_id", "slot", "name", "datacenter", "created_at"],
        vec![
            args![1i64, 1i64, 0i64, "n1", "DC-A-1", NOW - DAY],
            args![2i64, 1i64, 1i64, "n2", None::<String>, NOW - DAY],
            args![3i64, 1i64, 2i64, "n3", "DC-A-1", NOW - DAY],
        ],
    );
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), None);
    assert_eq!(f.blocks[0].survives_dc_loss, None);
}

#[test]
fn the_newest_boot_of_a_node_is_the_one_that_started_last_when_two_share_their_update_time() {
    let mut t = fixture();
    let mut older = boot_row(
        1,
        "stopping",
        Some(&UpgradeMark::Handover("v2".into()).to_string()),
        "v1",
    );
    let newer = boot_row(1, "serving", None, "v2");
    if let Some(v) = older.get_mut(2) {
        *v = Value::Integer(NOW - 2 * DAY);
    }
    t.boots.rows = vec![newer, older];
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), None);
    let b = f
        .nodes
        .iter()
        .find(|n| n.id == 1)
        .and_then(|n| n.boot.clone());
    assert_eq!(b.map(|b| b.phase), Some("serving".to_string()));
}

#[test]
fn a_page_row_reads_its_alert_columns_and_an_old_row_reads_without_them() {
    let cols = [
        "id",
        "block_id",
        "kind",
        "message",
        "sent_at",
        "resolved_at",
        "delivered",
        "class",
        "node_id",
        "delivered_at",
        "resolved_sent_at",
        "clear_since",
    ];
    let r = rows(
        &cols,
        vec![
            args![
                1i64,
                2i64,
                "node-down:n7",
                "Azlin warning: node 7 (block 2) stopped reporting. Open AzCtl.",
                NOW - 600,
                None::<i64>,
                1i64,
                "node-down",
                7i64,
                NOW - 590,
                None::<i64>,
                NOW - 60
            ],
            args![
                2i64,
                1i64,
                "block:b1:down",
                "Block b1 can't serve",
                NOW - DAY,
                None::<i64>,
                1i64,
                None::<String>,
                None::<i64>,
                None::<i64>,
                None::<i64>,
                None::<i64>
            ],
        ],
    );
    let pages = page_rows(&r);
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].class, alerts::PageClass::Known(Class::NodeDown));
    assert_eq!(pages[0].key, "node-down:n7");
    assert_eq!(pages[0].node, Some(7));
    assert_eq!(pages[0].block, Some(2));
    assert_eq!(pages[0].opened_at, NOW - 600);
    assert_eq!(pages[0].delivered_at, Some(NOW - 590));
    assert_eq!(pages[0].clear_since, Some(NOW - 60));
    assert_eq!(
        pages[1].class,
        alerts::PageClass::Legacy,
        "a page from before the alerts"
    );
    assert_eq!(pages[1].key, "block:b1:down");
    // a database before the alert columns
    let old = rows(
        &[
            "id",
            "block_id",
            "kind",
            "message",
            "sent_at",
            "resolved_at",
            "delivered",
        ],
        vec![args![
            3i64,
            1i64,
            "token:n1:ending",
            "x",
            NOW - DAY,
            None::<i64>,
            0i64
        ]],
    );
    let pages = page_rows(&old);
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].class, alerts::PageClass::Legacy);
    assert_eq!(pages[0].id, 3);
}

#[test]
fn mutes_and_marks_read_back_and_an_unknown_class_is_skipped() {
    let m = rows(
        &["class", "node_id", "block_id", "until"],
        vec![
            args!["node-down", 7i64, None::<i64>, NOW + HOUR],
            args!["dc-loss", None::<i64>, 2i64, NOW + DAY],
            args![
                "a-class-of-a-newer-watcher",
                None::<i64>,
                None::<i64>,
                NOW + DAY
            ],
        ],
    );
    let mutes = mutes_from(&m);
    assert_eq!(mutes.len(), 2);
    assert_eq!(mutes[0].class, Class::NodeDown);
    assert_eq!(mutes[0].node, Some(7));
    assert_eq!(mutes[0].block, None);
    assert_eq!(mutes[1].block, Some(2));
    assert_eq!(mutes[1].until, NOW + DAY);
    let k = rows(
        &["key", "tag", "value", "at"],
        vec![args!["dropped:n3", "boot-1", 9i64, NOW - 60]],
    );
    assert_eq!(
        marks_from(&k),
        vec![Mark {
            key: "dropped:n3".into(),
            tag: "boot-1".into(),
            value: 9,
            at: NOW - 60
        }]
    );
}

/// A database that lacks the tables `missing`: a statement naming one fails as SQLite says it,
/// every other statement answers no rows.
#[derive(Clone)]
struct Lacking {
    missing: Vec<&'static str>,
}

#[cfg(not(target_family = "wasm"))]
impl HttpPost for Lacking {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let results: Vec<serde_json::Value> = v["requests"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|r| {
                let sql = r["stmt"]["sql"].as_str().unwrap_or("");
                let lacks = self.missing.iter().find(|t| {
                    sql.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .any(|w| w == **t)
                });
                match lacks {
                    Some(t) => json!({"type": "error", "error": {"message": format!("no such table: {t}")}}),
                    // a count answers one row, as every database does
                    None if sql.contains("count(*) as n") => json!({"type": "ok", "response": {"type": "execute", "result": {"cols": [{"name": "n"}], "rows": [[{"type": "integer", "value": "0"}]]}}}),
                    None => json!({"type": "ok", "response": {"type": "execute", "result": {"cols": [], "rows": []}}}),
                }
            })
            .collect();
        let out = serde_json::to_vec(&json!({ "results": results })).unwrap_or_default();
        Box::pin(async move { Ok((200, out)) })
    }
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn a_table_the_database_lacks_is_a_problem_of_the_run_and_the_dead_man_switch_hears_failed() {
    let db = Client::new(
        Lacking {
            missing: vec!["node_boot", "alert_marks", "service_status"],
        },
        "http://turso.invalid",
        None,
    );
    let out = crate::hrana::ready(run_once(&db, NOW, None))
        .expect("a missing table does not stop the run");
    for t in ["node_boot", "alert_marks", "service_status"] {
        assert!(
            out.problems.iter().any(|p| p.text.contains(t)),
            "the rules that read {t} are blind, so the run says so: {:?}",
            out.problems
        );
    }
    assert!(out.notices.is_empty());
    assert!(
        !out.healthy(0),
        "every notice went out, but a rule could not look"
    );
}

/// The control database as the watcher meets it in an outage (CHAOS27): `down` refuses every
/// request at the transport, as Turso unreachable does; otherwise reads answer no rows and every
/// write fails with SQLite's "database is locked", as while another writer holds the lock.
#[derive(Clone)]
struct Outage {
    down: bool,
}

#[cfg(not(target_family = "wasm"))]
impl HttpPost for Outage {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        if self.down {
            return Box::pin(async { Err("connection refused".to_string()) });
        }
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        let results: Vec<serde_json::Value> = v["requests"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|r| {
                let sql = r["stmt"]["sql"].as_str().unwrap_or("").trim_start().to_lowercase();
                let writes = ["insert", "update", "delete", "replace"]
                    .iter()
                    .any(|w| sql.starts_with(w));
                if writes {
                    json!({"type": "error", "error": {"message": "database is locked"}})
                } else {
                    json!({"type": "ok", "response": {"type": "execute", "result": {"cols": [], "rows": []}}})
                }
            })
            .collect();
        let out = serde_json::to_vec(&json!({ "results": results })).unwrap_or_default();
        Box::pin(async move { Ok((200, out)) })
    }
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn turso_down_or_locked_fails_the_run_so_the_dead_man_switch_hears_it() {
    let down = Client::new(Outage { down: true }, "http://turso.invalid", None);
    let r = crate::hrana::ready(run_once(&down, NOW, None));
    assert!(r.is_err(), "a run that read nothing is a failed run: {r:?}");
    let locked = Client::new(Outage { down: false }, "http://turso.invalid", None);
    // REVIEW28 P2-4: the bookkeeping batch is the first write that fails; it costs the marks and the
    // watcher's own row (a problem, so the run is not healthy), not the notices the run decided. The
    // test accepted an error as well, and the run returned one
    let out = crate::hrana::ready(run_once(&locked, NOW, None))
        .expect("the run goes on: its notices are decided");
    assert!(
        out.problems
            .iter()
            .any(|p| p.text.contains("watcher upkeep") && p.text.contains("locked")),
        "{:?}",
        out.problems
    );
    assert!(
        !out.healthy(0),
        "the watcher's own row could not be written, so the run is not healthy: {:?}",
        out.problems
    );
    // nothing was sent, so nothing is marked sent twice later
    let marked = crate::hrana::ready(mark_sent(&locked, &[], NOW));
    assert!(marked.is_ok(), "nothing to mark is no write");
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn a_database_with_every_table_has_no_problem_and_a_run_that_sent_everything_is_healthy() {
    let db = Client::new(Lacking { missing: vec![] }, "http://turso.invalid", None);
    let out = crate::hrana::ready(run_once(&db, NOW, None)).expect("run");
    assert!(out.problems.is_empty(), "{:?}", out.problems);
    assert!(out.healthy(0));
}

#[test]
fn a_run_that_could_not_deliver_a_due_notice_is_not_healthy() {
    let out = Outcome {
        notices: vec![Notice::opening(Some(1), &Alert::plain(Class::Test))],
        ..Default::default()
    };
    assert!(!out.healthy(0));
    assert!(out.healthy(1));
}

/// A silence goes into `alert_silences` with its matchers, reason and author, comes back the same,
/// and `silence expire` ends it now; a row whose matchers this watcher cannot read is skipped.
#[test]
fn silences_round_trip_through_their_rows_and_expire_ends_them_now() {
    let s = alerts::Silence::new(
        0,
        vec![
            alerts::Matcher::parse("alert=offsite-missing").unwrap(),
            alerts::Matcher::parse("node=7").unwrap(),
        ],
        NOW,
        crate::units::Secs::new(14 * DAY as u64),
        "stage 1 keeps no copy",
        "felix",
    )
    .unwrap();
    let insert = silence_insert_stmt(&s, NOW);
    assert!(
        insert.sql.starts_with("insert into alert_silences"),
        "{}",
        insert.sql
    );
    let r = rows(
        &["id", "matchers", "starts_at", "ends_at", "reason", "author"],
        vec![
            args![
                5i64,
                silence_matchers_json(&s.matchers),
                NOW,
                NOW + 14 * DAY,
                "stage 1 keeps no copy",
                "felix"
            ],
            args![6i64, "not json", NOW, NOW + DAY, "x", "y"],
        ],
    );
    let back = silences_from(&r);
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].id, 5);
    assert_eq!(back[0].matchers, s.matchers);
    assert_eq!(back[0].ends_at, NOW + 14 * DAY);
    assert_eq!(back[0].author, "felix");
    let expire = silence_expire_stmt(5, NOW + 60);
    assert!(
        expire.sql.contains("update alert_silences set ends_at"),
        "{}",
        expire.sql
    );
    // the sites the `site` matcher reads
    let n = rows(
        &["id", "site"],
        vec![args![7i64, "ams1"], args![8i64, None::<String>]],
    );
    let sites = sites_from(&n);
    assert_eq!(sites.get(&7).map(String::as_str), Some("ams1"));
    assert!(!sites.contains_key(&8));
}

/// TESTREVIEW27 (alerts_tests.rs:498, its lane update "facts_from untested"; ARCH27 K8-9): the
/// watcher's own reading of `node_status` - the control database's `db_now` and `received_at`
/// beside the node's `reported_at` - reaches the facts. Node 1's clock runs 700 s behind and the
/// database took its heartbeat 10 s ago: up, with time-sync. Node 2's clock ran an hour ahead and
/// it went quiet 15 minutes ago: down, though its own stamp lies in the watcher's future. Node 3,
/// of a release before `received_at`: its age from its own stamp, its clock offset unknown.
#[test]
fn facts_from_reads_the_heartbeat_on_the_control_database_s_clock() {
    let mut t = fixture();
    let status = |id: i64, reported: i64, received: Option<i64>| {
        args![
            id,
            reported,
            received,
            NOW,
            true,
            0i64,
            "",
            NOW + 20 * DAY,
            None::<&str>
        ]
    };
    t.status = rows(
        &[
            "node_id",
            "reported_at",
            "received_at",
            "db_now",
            "ready",
            "missing_pieces",
            "failed_disks",
            "token_until",
            "conditions",
        ],
        vec![
            status(1, NOW - 710, Some(NOW - 10)),
            status(2, NOW + HOUR - 900, Some(NOW - 900)),
            status(3, NOW - 20, None),
        ],
    );
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let n = |id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(n(1).heard_age, Some(crate::units::Secs::new(10)));
    assert_eq!(n(1).clock_offset, Some(-700));
    assert_eq!(
        n(1).heartbeat_age(crate::units::UnixSecs::new(NOW)),
        Some(10)
    );
    assert_eq!(n(2).heard_age, Some(crate::units::Secs::new(900)));
    assert_eq!(n(2).clock_offset, Some(HOUR));
    assert_eq!(
        n(2).heartbeat_age(crate::units::UnixSecs::new(NOW)),
        Some(900)
    );
    assert_eq!(n(3).heard_age, None);
    assert_eq!(n(3).clock_offset, None);
    assert_eq!(
        n(3).heartbeat_age(crate::units::UnixSecs::new(NOW)),
        Some(20)
    );
    let keys: Vec<String> = alerts::evaluate(&f).iter().map(Alert::key).collect();
    let has = |k: &str| keys.iter().any(|x| x == k);
    assert!(has("time-sync:n1"), "{keys:?}");
    assert!(
        !has("node-down:n1"),
        "a node 700 s behind that reports is up: {keys:?}"
    );
    assert!(has("node-down:n2"), "{keys:?}");
    assert!(!has("node-down:n3") && !has("time-sync:n3"), "{keys:?}");
}

/// K5 (TESTREVIEW27 alerts_tests.rs:739): a node's conditions that do not read are a problem of
/// the watcher's run (its dead-man switch hears "failed"), never "no conditions": read as none,
/// the node's firewall, time, DNS and control-age pages stayed silent.
#[test]
fn unreadable_conditions_are_a_problem_of_the_run() {
    let good = NodeConditions {
        dns_stale_since: Some(NOW - HOUR),
        ..Default::default()
    }
    .to_json();
    let t = Tables {
        status: rows(
            &["node_id", "conditions"],
            vec![
                args![1i64, good],
                args![2i64, "{\"firewall_failed_since\": tru"],
                args![3i64, ""],
            ],
        ),
        ..Default::default()
    };
    let problems = conditions_problems(&t);
    assert_eq!(problems.len(), 1, "K5: {problems:?}");
    assert!(problems[0].text.contains("node 2"), "{problems:?}");
}

/// M39: each block's block_stats samples of the window reach its facts summed (requests, server
/// errors), with the lowest p99 and their count; a block without a sample has none.
#[test]
fn m39_the_blocks_s3_samples_reach_their_facts() {
    let mut t = fixture();
    t.s3 = rows(
        &["block_id", "requests", "errors", "p99_min", "samples"],
        vec![args![1i64, 900i64, 60i64, 2_400i64, 3i64]],
    );
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let b = |id: i64| f.blocks.iter().find(|b| b.id == id).cloned();
    let one = b(1).expect("block 1");
    assert_eq!(
        one.s3,
        Some(crate::alerts::S3Window {
            requests: 900,
            errors: 60,
            p99_min_ms: 2_400,
            samples: 3
        })
    );
    assert!(one.s3.is_some_and(|w| w.failing() && w.slow()));
    if let Some(two) = b(2) {
        assert_eq!(two.s3, None, "no sample of block 2");
    }
    assert!(S3_SQL.contains("from block_stats") && S3_SQL.contains("group by block_id"));
}

/// ENTERPRISE27 n14: the status page's edge-cache key is its URL without the query or fragment,
/// so `?nocache=<n>` on every hit cannot make each one read Turso.
#[test]
fn n14_the_status_pages_cache_key_ignores_the_query() {
    let k = status_cache_key;
    assert_eq!(
        k("https://status.azlin.io/status.json?x=1"),
        "https://status.azlin.io/status.json"
    );
    assert_eq!(
        k("https://status.azlin.io/status.json#a?b"),
        "https://status.azlin.io/status.json"
    );
    assert_eq!(k("https://status.azlin.io/"), "https://status.azlin.io/");
    assert_ne!(
        k("https://status.azlin.io/"),
        k("https://status.azlin.io/status.json")
    );
}

/// n19: the newest daily-report page's delivery reaches the facts, read by the page's key.
#[test]
fn n19_the_newest_daily_report_page_reaches_the_facts() {
    let mut t = fixture();
    t.daily = rows(&["at"], vec![args![NOW - HOUR]]);
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    assert_eq!(f.service.daily_report_at, Some(NOW - HOUR));
    t.daily = rows(&["at"], vec![vec![Value::Null]]);
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    assert_eq!(f.service.daily_report_at, None, "no page yet");
    assert!(DAILY_SQL.contains("from pages") && DAILY_SQL.contains("kind = ?"));
    assert_eq!(Class::DailyReport.id(), "daily-report");
}

/// M40: the outside-in probe asks each block's endpoint's /health, its trailing slash or none.
#[test]
fn m40_a_blocks_probe_asks_its_endpoint_health() {
    assert_eq!(
        probe_url("https://b1.s3.azlin.io/"),
        "https://b1.s3.azlin.io/health"
    );
    assert_eq!(
        probe_url(" http://127.0.0.1:9000 "),
        "http://127.0.0.1:9000/health"
    );
}

/// M40: the token server's probe asks its public tiers at its TOKEN_URL.
#[test]
fn m40_the_token_servers_probe_asks_its_tiers() {
    assert_eq!(
        token_probe_url("https://token.azlin.io/"),
        "https://token.azlin.io/v1/tiers"
    );
    assert_eq!(Probes::default().token_server, None, "not asked by default");
}

/// REVIEW28 P2-2: every cluster is a 1+0 block that further servers join past its layout. Its static
/// datacenter verdict read the one slot of the layout, so `dc-loss` stood open for the cluster's whole
/// life, and said "would not survive the loss of one datacenter" of three servers in three. The rows
/// of the servers decide now: stage 0 (one datacenter) still claims it, three datacenters make no claim.
#[test]
fn p2_2_cluster_servers_past_a_one_plus_zero_layout_make_no_static_dc_claim() {
    let cluster = |dcs: &[&str]| {
        let mut t = fixture();
        t.blocks = rows(
            &[
                "id",
                "name",
                "endpoint",
                "box_pubkey",
                "k",
                "m",
                "created_at",
            ],
            vec![args![
                1i64,
                "b1",
                "https://b1.example",
                "pk",
                1i64,
                0i64,
                NOW - 90 * DAY
            ]],
        );
        t.nodes.rows = dcs
            .iter()
            .enumerate()
            .map(|(i, dc)| node_row(i as i64 + 1, 1, i as i64, Some(dc)))
            .collect();
        facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY))
    };
    let claim = |f: &alerts::Facts| f.blocks[0].survives_dc_loss;
    let dc_loss = |f: &alerts::Facts| alerts::evaluate(f).iter().any(|a| a.class == Class::DcLoss);
    let stage0 = cluster(&["DC-A"]);
    assert_eq!(claim(&stage0), Some(false), "one server, one datacenter");
    assert!(dc_loss(&stage0));
    let stage1 = cluster(&["DC-A", "DC-A", "DC-A"]);
    assert_eq!(
        claim(&stage1),
        Some(false),
        "three servers in one datacenter"
    );
    let stage1_prime = cluster(&["DC-A", "DC-B", "DC-C"]);
    assert_eq!(claim(&stage1_prime), None, "before: Some(false)");
    assert!(!dc_loss(&stage1_prime), "no standing page at stage 1'");
}

/// X-AR3-ND2, through the readers: a status row with no missing-pieces value is `NotReported`, one with the
/// node's own "could not read" (-1) is `Unreadable`, a number is `Known`; none of them is `Known(0)`. The
/// run says it for the nodes that report, and a node with no status row at all is not reported either.
#[test]
fn x_ar3_nd2_a_node_that_did_not_report_its_counts_is_unknown_never_zero_missing() {
    let mut t = fixture();
    // columns: node_id, reported_at, ready, missing_pieces, ...
    t.status.rows[0][3] = Value::Null;
    t.status.rows[1][3] = Value::Integer(-1);
    t.status.rows[2][3] = Value::Integer(4);
    t.status.rows.truncate(5);
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let n = |id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(n(1).missing_pieces, Count::NotReported);
    assert_eq!(n(2).missing_pieces, Count::Unreadable);
    assert_eq!(n(3).missing_pieces, Count::Known(4));
    assert_eq!(n(4).missing_pieces, Count::Known(0), "a reported 0 is a 0");
    assert_eq!(
        n(6).missing_pieces,
        Count::NotReported,
        "no status row at all"
    );
    let problems = alerts::evaluate_all(&f).problems();
    let said = |needle: &str| problems.iter().any(|p| p.text.contains(needle));
    assert!(
        said("node 1: it reports no missing-pieces count"),
        "{problems:?}"
    );
    assert!(
        said("node 2: it could not read its missing pieces"),
        "{problems:?}"
    );
    assert!(!said("node 3:"), "{problems:?}");
    // the status page's numbers: unknown is the node's own -1, a node without groups has none short
    let health = f.health();
    let nodes: Vec<_> = health.iter().flat_map(|b| b.nodes.iter()).collect();
    let of = |id: i64| nodes.iter().find(|n| n.node_id == id).copied().cloned();
    assert_eq!(
        of(1).map(|n| (n.missing_pieces, n.pg_short_groups)),
        Some((-1, 0))
    );
    assert!(of(1).is_some_and(|n| n.repair_unknown()));
    assert_eq!(of(3).map(|n| n.missing_pieces), Some(4));
}

/// X-AR3-N9: `NodeStatus::repair_left` summed `unwrap_or(0)` of the nested sentinel: a node that did not
/// report and one that could not read both had "0 to repair". Known, unreadable and not reported are three
/// answers; a node without placed storage reports no groups and none are short.
#[test]
fn x_ar3_n9_node_status_repair_left_is_unknown_not_zero() {
    let st = |missing: Option<i64>, groups: Option<i64>| NodeStatus {
        missing_pieces: missing,
        pg_short_groups: groups,
        ..Default::default()
    };
    assert_eq!(st(Some(5), Some(2)).repair_left(), Count::Known(7));
    assert_eq!(st(Some(5), None).repair_left(), Count::Known(5));
    assert_eq!(st(Some(0), None).repair_left(), Count::Known(0));
    assert_eq!(st(None, Some(2)).repair_left(), Count::NotReported);
    assert_eq!(st(None, None).repair_left(), Count::NotReported);
    assert_eq!(st(Some(-1), None).repair_left(), Count::Unreadable);
    assert_eq!(st(Some(0), Some(-1)).repair_left(), Count::Unreadable);
    assert_eq!(
        Count::from_wire(Some(-7)),
        Count::Unreadable,
        "only -1 is written, any negative does not read"
    );
    assert_eq!(Count::Known(3).known(), Some(3));
    assert_eq!(Count::Unreadable.known(), None);
}

/// REVIEW28 P2-TS3: the address (`203.0.113.9`) and the token (`tok_canary`) had no field in the facts to be
/// planted in, so two of the six canary checks of `no_name_address_release_or_boot_id_of_the_fixture_reaches_a_notice`
/// could never fail. Here they are planted in the ROWS the watcher reads - a node's cluster address, a token in the
/// free text a node's report and a block's columns carry - and the whole path runs: the rows, the facts, the rules,
/// the page rows and the four renderings of every notice.
#[test]
fn p2_ts3_no_address_or_token_planted_in_the_rows_reaches_a_notice() {
    use crate::alerts::{
        discord_body, due_notices, mail, render, webhook_body, Notice, PageClass, PageRow,
    };
    const CANARIES: [&str; 6] = [
        "secret-host",
        "bucket-canary",
        "boot-canary",
        "v1.0.0-canary",
        "203.0.113.9",
        "tok_canary",
    ];
    let mut t = fixture();
    // the token: where a node's free text lands - an unknown field of the conditions it reports - and in a
    // block's endpoint and key columns
    t.status.rows[2][6] = Value::Text(format!(
        r#"{{"dns_stale_since":{},"note":"tok_canary"}}"#,
        NOW - HOUR
    ));
    t.blocks.rows[0][2] = Value::Text("https://bucket-canary-1.example/?token=tok_canary".into());
    t.blocks.rows[1][3] = Value::Text("tok_canary".into());
    // planted: each canary is in some cell the watcher reads, so the check cannot pass on an empty fixture
    let cells: Vec<&Value> = [&t.blocks, &t.nodes, &t.status, &t.boots]
        .into_iter()
        .flat_map(|r| r.rows.iter().flatten())
        .collect();
    for c in CANARIES {
        assert!(
            cells
                .iter()
                .any(|v| matches!(v, Value::Text(s) if s.contains(c))),
            "{c} is in no row of the fixture"
        );
    }
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let n3 = f.nodes.iter().find(|n| n.id == 3).expect("node 3");
    assert!(
        n3.conditions.dns_stale_since.is_some(),
        "the conditions with an unknown field still read: {:?}",
        n3.conditions
    );
    let alerts = alerts::evaluate(&f);
    assert!(alerts.len() >= 5, "{alerts:?}");
    for a in &alerts {
        for resolved in [false, true] {
            let n = Notice {
                page: Some(1),
                key: a.key(),
                class: a.class,
                node: a.node,
                block: a.block,
                resolved,
                text: render(a.class, a.node, a.block, resolved),
                foreign: None,
            };
            let all = format!(
                "{} {} {} {:?}",
                n.text,
                discord_body(&n),
                webhook_body(&n),
                mail(&n)
            );
            for c in CANARIES {
                assert!(!all.contains(c), "{c} in {all}");
            }
        }
    }
    // what a run sends: the due notices of the page rows these alerts open
    let rows: Vec<PageRow> = alerts
        .iter()
        .enumerate()
        .map(|(i, a)| PageRow {
            id: i as i64 + 1,
            key: a.key(),
            class: PageClass::Known(a.class),
            node: a.node,
            block: a.block,
            opened_at: NOW,
            ..Default::default()
        })
        .collect();
    let due = due_notices(&rows, &[], NOW, None);
    assert!(!due.notices.is_empty());
    for n in &due.notices {
        for c in CANARIES {
            assert!(!n.text.contains(c), "{c} in {}", n.text);
        }
    }
}

/// X-AR6-e9b1bdba-3: the pages the watcher reads back reach as far as the longest dedup window (a day today);
/// a longer window with the same lookback would forget a page it must still hold off.
#[test]
fn x_ar6_e9b1bdba_3_the_pages_lookback_covers_the_longest_dedup_window() {
    let longest = alerts::RULES
        .iter()
        .map(|r| r.dedup_secs.to_i64())
        .max()
        .unwrap_or(0);
    assert!(
        PAGES_LOOKBACK_SECS >= longest,
        "the lookback ({PAGES_LOOKBACK_SECS} s) is shorter than a dedup window ({longest} s)"
    );
}

/// X-AR3-ND2 (the failed-disk list): a heartbeat row whose `failed_disks` is null is a node that reported no
/// list; an empty text is a list of none. The first is blind for `disk-failed` and the run says so.
#[test]
fn x_ar3_nd2_a_null_failed_disk_list_is_unreported_and_an_empty_one_is_none_failed() {
    let mut t = fixture();
    t.status.rows[1][4] = Value::Null;
    let f = facts_from(&t, NOW, crate::units::Secs::new(120), Some(NOW + 3 * DAY));
    let node = |id: i64| f.nodes.iter().find(|n| n.id == id).cloned().unwrap();
    assert!(node(2).failed_disks_unreported);
    assert_eq!(node(2).failed_disks, 0);
    assert!(!node(1).failed_disks_unreported, "an empty list is a list");
    assert_eq!(node(1).failed_disks, 0);
    assert!(!node(3).failed_disks_unreported);
    let eval = alerts::evaluate_all(&f);
    assert_eq!(eval.unreported_disks, vec![2], "{:?}", eval.problems());
}
