//! How the data moves in the local environment (`ctl/rebalance.rs`): the fills, what moved and
//! what is left, the state, and the tracker's rate, time to go and progress over successive
//! looks. No node is asked: the nodes' answers are the documents they send.

use azlin_proto::admin_doc::{DiskMove, DiskUsage, DisksDoc, MoveState as AdminMove};
use azlin_proto::placement::fixture;

use super::*;
use crate::ctl::sites::disk_status_from;
use azlin_proto::units::{ByteSize, UnixSecs};

const GIB: u64 = 1 << 30;

fn disk(label: &str, used: u64, total: u64) -> DiskFill {
    DiskFill {
        label: label.into(),
        used,
        total,
        fill_permille: fill_permille(used, total),
        ..Default::default()
    }
}

#[test]
fn a_fill_is_thousandths_of_the_total_and_nothing_without_one() {
    assert_eq!(fill_permille(GIB / 2, GIB), 500);
    assert_eq!(fill_permille(GIB, GIB), 1000);
    assert_eq!(fill_permille(2 * GIB, GIB), 1000, "never past full");
    assert_eq!(fill_permille(5, 0), 0);
}

#[test]
fn what_a_rebalance_has_left_is_what_lies_above_the_mean_and_its_slack() {
    // three disks of 30 GiB and a new empty one: the mean is 22.5 GiB, the slack 5 % of it
    let disks = vec![
        disk("azlin-data0", 30 * GIB, 64 * GIB),
        disk("azlin-data1", 30 * GIB, 64 * GIB),
        disk("azlin-data2", 30 * GIB, 64 * GIB),
        disk("azlin-data3", 0, 64 * GIB),
    ];
    let mean = 90 * GIB / 4;
    let slack = mean / 20;
    assert_eq!(block_remaining(&disks), 3 * (30 * GIB - mean - slack));
    // even disks, one disk, or nothing above the slack: nothing left, as the node stops there
    let even = vec![disk("a", 10 * GIB, 64 * GIB), disk("b", 10 * GIB, 64 * GIB)];
    assert_eq!(block_remaining(&even), 0);
    assert_eq!(block_remaining(&disks[..1]), 0);
    let close = vec![
        disk("a", 10 * GIB + 100, 64 * GIB),
        disk("b", 10 * GIB - 100, 64 * GIB),
    ];
    assert_eq!(block_remaining(&close), 0);
}

#[test]
fn a_failed_or_evacuating_disk_takes_no_part_in_the_spread() {
    let mut gone = disk("azlin-data0", 60 * GIB, 64 * GIB);
    gone.failed = true;
    let disks = vec![
        gone,
        disk("a", 10 * GIB, 64 * GIB),
        disk("b", 10 * GIB, 64 * GIB),
    ];
    assert_eq!(
        block_remaining(&disks),
        0,
        "the node moves nothing onto or off a failed disk"
    );
}

/// One evacuation or rebalance as `GET /admin/disks` lists it.
fn mv(label: &str, state: AdminMove, moved: u64, bytes: u64) -> DiskMove {
    DiskMove {
        label: label.into(),
        moved,
        bytes: ByteSize::new(bytes),
        state,
        error: None,
        started_at: UnixSecs::new(0),
    }
}

/// `GET /admin/disks` of a block-store node.
fn disks_answer(rebalancing: bool, last: Option<DiskMove>, evacuations: Vec<DiskMove>) -> DisksDoc {
    let usage = |label: &str, used: u64| DiskUsage {
        label: label.into(),
        dir: format!("/data/{label}"),
        failed: false,
        evacuating: false,
        used,
        total: 64 * GIB,
    };
    DisksDoc {
        disks: vec![
            usage("azlin-data0", 30 * GIB),
            usage("azlin-data1", 30 * GIB),
            usage("azlin-data2", 0),
        ],
        evacuations,
        evacuated: vec![],
        rebalancing,
        last_rebalance: last,
    }
}

#[test]
fn a_rebalancing_node_shows_its_moves_so_far_and_what_is_left() {
    let v = disks_answer(
        true,
        Some(mv("*", AdminMove::Running, 120, 3 * GIB)),
        vec![],
    );
    let n = node_fill_block(&disk_status_from("n1", &v));
    assert_eq!(n.state, MoveState::Rebalancing);
    assert_eq!((n.moved_pieces, n.moved_bytes), (120, 3 * GIB));
    assert_eq!(n.remaining_bytes, block_remaining(&n.disks));
    assert!(n.remaining_bytes > 0);
    assert_eq!((n.used, n.total), (60 * GIB, 192 * GIB));
    assert_eq!(n.fill_permille, 312);
    assert_eq!(n.disks[2].fill_permille, 0);
    assert_eq!(
        n.rate, None,
        "the block store reports no rate: the tracker measures it"
    );
}

#[test]
fn an_evacuating_node_has_the_disks_bytes_left_that_did_not_move_yet() {
    let mut v = disks_answer(
        false,
        None,
        vec![mv("azlin-data1", AdminMove::Running, 40, 10 * GIB)],
    );
    v.disks[1].evacuating = true;
    let n = node_fill_block(&disk_status_from("n1", &v));
    assert_eq!(n.state, MoveState::Evacuating);
    assert_eq!((n.moved_pieces, n.moved_bytes), (40, 10 * GIB));
    assert_eq!(n.remaining_bytes, 20 * GIB);
    let d = n.disks.iter().find(|d| d.label == "azlin-data1").unwrap();
    assert!(d.evacuating);
    assert_eq!(d.moved_bytes, Some(10 * GIB));
}

#[test]
fn an_idle_node_has_nothing_left_and_keeps_what_its_last_rebalance_moved() {
    let v = disks_answer(false, Some(mv("*", AdminMove::Done, 300, 9 * GIB)), vec![]);
    let n = node_fill_block(&disk_status_from("n1", &v));
    assert_eq!(n.state, MoveState::Idle);
    assert_eq!(n.remaining_bytes, 0);
    assert_eq!((n.moved_pieces, n.moved_bytes), (300, 9 * GIB));
}

fn pg(bytes_left: u64, rate: u64, bytes_moved: u64, settled: bool) -> PgHealth {
    PgHealth {
        bytes_left,
        rate,
        bytes_moved,
        repaired: 77,
        settled,
        disks: vec![azlin_proto::pghealth::DiskHealth {
            disk: 2,
            label: "azlin-data1".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn a_v1_server_moves_what_its_pg_engine_says_at_the_rate_it_says() {
    let v = disks_answer(false, None, vec![]);
    let d = disk_status_from("n1", &v);
    let n = node_fill_v1(&d, Some(&pg(5 * GIB, 50 << 20, 2 * GIB, false)), &[]);
    assert_eq!(n.state, MoveState::Rebalancing);
    assert_eq!(
        (n.moved_bytes, n.moved_pieces, n.remaining_bytes),
        (2 * GIB, 77, 5 * GIB)
    );
    assert_eq!(n.rate, Some(50 << 20));
    let settled = node_fill_v1(&d, Some(&pg(0, 0, 2 * GIB, true)), &[]);
    assert_eq!(settled.state, MoveState::Idle);
    assert_eq!(settled.remaining_bytes, 0);
}

#[test]
fn a_v1_disk_the_map_drains_is_evacuating() {
    let v = disks_answer(false, None, vec![]);
    let d = disk_status_from("n1", &v);
    let n = node_fill_v1(&d, Some(&pg(5 * GIB, 1, 0, false)), &[2]);
    assert_eq!(n.state, MoveState::Evacuating);
    let drained = n.disks.iter().find(|x| x.label == "azlin-data1").unwrap();
    assert!(
        drained.evacuating,
        "map disk 2 is azlin-data1 on this server"
    );
    // a server without its PG engine yet (it is not in the map): its fills, nothing moving
    let fresh = node_fill_v1(&d, None, &[]);
    assert_eq!(fresh.state, MoveState::Idle);
    assert_eq!(fresh.disks.len(), 3);
}

#[test]
fn the_document_adds_up_its_nodes_and_its_state_is_the_busiest() {
    let v = disks_answer(true, Some(mv("*", AdminMove::Running, 10, GIB)), vec![]);
    let a = node_fill_block(&disk_status_from("n1", &v));
    let b = node_fill_block(&disk_status_from(
        "n2",
        &disks_answer(false, Some(mv("*", AdminMove::Done, 1, 5)), vec![]),
    ));
    let gone = NodeFill::unanswered("n3", "connection refused");
    let doc = combine(
        StoreKind::Block,
        1_000,
        vec![a.clone(), b.clone(), gone],
        None,
        None,
    );
    assert_eq!(doc.state, MoveState::Rebalancing);
    assert_eq!(doc.moved_bytes, a.moved_bytes + b.moved_bytes);
    assert_eq!(doc.remaining_bytes, a.remaining_bytes);
    assert_eq!(
        doc.nodes.len(),
        3,
        "a node that did not answer is listed with why"
    );
    assert_eq!(doc.nodes[2].error.as_deref(), Some("connection refused"));
    assert_eq!(doc.eta_secs, None, "no rate from the block store");
    let v1 = combine(
        StoreKind::V1,
        1_000,
        vec![node_fill_v1(
            &disk_status_from("n1", &v),
            Some(&pg(10 * GIB, GIB, 0, false)),
            &[],
        )],
        Some(4),
        Some(false),
    );
    assert_eq!(v1.rate, Some(GIB));
    assert_eq!(v1.eta_secs, Some(azlin_proto::units::Secs::new(10)));
    assert_eq!(v1.map_epoch, Some(4));
}

/// A map of three servers (ids 1-3) with one disk each, all in, at `epoch`; server 4's only
/// disk is out.
fn three_servers(epoch: u64) -> ClusterMap {
    use azlin_proto::placement::map::{Dc, Disk, Rule, Server};
    let mut m = fixture::first("eu1", Rule::ONE_SERVER, 0);
    m.epoch = epoch;
    m.dcs.push(Dc {
        id: 1,
        name: "dc1".into(),
        metro: String::new(),
    });
    for id in 1..=4u32 {
        m.servers.push(Server {
            id,
            dc: 1,
            name: format!("n{id}"),
            sign_pubkey: format!("key{id}"),
            cluster_addr: format!("10.0.0.{id}:9100"),
            ..fixture::server(id, 1)
        });
        m.disks.push(Disk {
            id,
            server: id,
            tag: "bay0".into(),
            capacity_gb: 16_000,
            state: if id == 4 {
                DiskState::Out
            } else {
                DiskState::In
            },
            weight_milli: 1000,
        });
    }
    m
}

/// A PG report taken at `at`, settled under `settled_epoch`.
fn report(at: i64, settled: bool, settled_epoch: Option<u64>) -> PgHealth {
    PgHealth {
        at,
        epoch: settled_epoch,
        settled,
        settled_epoch,
        ..PgHealth::default()
    }
}

/// ARCH27 K1-4, TESTREVIEW27 (rebalance_tests.rs:189): `settled` was every report's `settled`
/// ANDed, so a server that did not answer, had no report, or settled under an older version
/// left it true, and the watch stopped before any server had polled the new version.
#[test]
fn settled_needs_every_server_fresh_and_settled_under_the_published_epoch() {
    const NOW: i64 = 1_760_000_000;
    let m = three_servers(7);
    let all = |r: PgHealth| -> std::collections::BTreeMap<ServerId, PgHealth> {
        (1..=3).map(|id| (id, r.clone())).collect()
    };
    let good = report(NOW - 30, true, Some(7));
    assert!(
        map_settled(&m, &all(good.clone()), NOW),
        "every server, fresh, under 7"
    );
    // a later version settled counts for this one; server 4 (all disks out) is never asked
    assert!(map_settled(&m, &all(report(NOW, true, Some(8))), NOW));
    // one server did not answer or never reported
    let mut missing = all(good.clone());
    missing.remove(&2);
    assert!(!map_settled(&m, &missing, NOW));
    // one settled under the version before: it has not taken 7 yet
    let mut older = all(good.clone());
    older.insert(3, report(NOW - 30, true, Some(6)));
    assert!(!map_settled(&m, &older, NOW));
    // one still moves
    let mut busy = all(good.clone());
    busy.insert(1, report(NOW - 30, false, Some(7)));
    assert!(!map_settled(&m, &busy, NOW));
    // one whose report is stale, and one stamped far ahead: neither says anything about now
    let fresh = i64::try_from(azlin_proto::pghealth::SETTLED_FRESH.get()).unwrap();
    let mut stale = all(good.clone());
    stale.insert(1, report(NOW - fresh - 1, true, Some(7)));
    assert!(!map_settled(&m, &stale, NOW));
    let mut ahead = all(good.clone());
    ahead.insert(1, report(NOW + 3600, true, Some(7)));
    assert!(!map_settled(&m, &ahead, NOW));
    let mut edge = all(good.clone());
    edge.insert(1, report(NOW - fresh, true, Some(7)));
    assert!(
        map_settled(&m, &edge, NOW),
        "at the bound it is still fresh"
    );
    // a report from before settled_epoch: settled while working under 7
    let old_node = PgHealth {
        at: NOW,
        epoch: Some(7),
        settled: true,
        settled_epoch: None,
        ..PgHealth::default()
    };
    assert!(settled_under(Some(&old_node), 7, NOW));
    assert!(!settled_under(Some(&old_node), 8, NOW));
    assert!(!settled_under(None, 7, NOW), "no report is not settled");
}

/// A document of a run at `at_ms` with `moved` bytes moved and `left` to go.
fn look(at_ms: i64, state: MoveState, moved: u64, left: u64) -> RebalanceDoc {
    RebalanceDoc {
        at_ms,
        store: StoreKind::Block,
        state,
        moved_bytes: moved,
        remaining_bytes: left,
        ..Default::default()
    }
}

#[test]
fn the_tracker_measures_the_rate_and_the_time_to_go_from_the_bytes_moved() {
    let mut t = Tracker::default();
    let first = t.push(look(0, MoveState::Rebalancing, 0, 100 * GIB));
    assert_eq!(first.rate, None, "one look measures nothing");
    assert_eq!(first.done_permille, Some(0));
    let v = t.push(look(10_000, MoveState::Rebalancing, 10 * GIB, 90 * GIB));
    assert_eq!(v.rate, Some(GIB), "10 GiB in 10 s");
    assert_eq!(v.eta_secs, Some(azlin_proto::units::Secs::new(90)));
    assert_eq!(v.done_permille, Some(100));
    assert_eq!(v.moved_run_bytes, 10 * GIB);
}

#[test]
fn without_moves_reported_the_rate_comes_from_what_is_left() {
    let mut t = Tracker::default();
    t.push(look(0, MoveState::Rebalancing, 0, 40 * GIB));
    let v = t.push(look(20_000, MoveState::Rebalancing, 0, 20 * GIB));
    assert_eq!(v.rate, Some(GIB), "20 GiB less to go in 20 s");
    assert_eq!(v.eta_secs, Some(azlin_proto::units::Secs::new(20)));
}

#[test]
fn the_nodes_own_rate_wins_over_the_measured_one() {
    let mut t = Tracker::default();
    t.push(look(0, MoveState::Rebalancing, 0, 100 * GIB));
    let mut doc = look(10_000, MoveState::Rebalancing, 10 * GIB, 90 * GIB);
    doc.rate = Some(3 * GIB);
    let v = t.push(doc);
    assert_eq!(v.rate, Some(3 * GIB));
    assert_eq!(v.eta_secs, Some(azlin_proto::units::Secs::new(30)));
}

#[test]
fn the_rate_is_measured_over_the_last_minute() {
    let mut t = Tracker::default();
    // a fast start, then a minute and more at 1 GiB/s
    t.push(look(0, MoveState::Rebalancing, 0, 500 * GIB));
    t.push(look(1_000, MoveState::Rebalancing, 50 * GIB, 450 * GIB));
    let mut moved = 50 * GIB;
    let mut at = 1_000;
    let mut last = None;
    for _ in 0..14 {
        at += 5_000;
        moved += 5 * GIB;
        last = Some(t.push(look(at, MoveState::Rebalancing, moved, 500 * GIB - moved)));
    }
    assert_eq!(
        last.unwrap().rate,
        Some(GIB),
        "the fast start fell out of the window"
    );
}

#[test]
fn a_new_run_starts_the_tracker_again() {
    let mut t = Tracker::default();
    t.push(look(0, MoveState::Rebalancing, 0, 10 * GIB));
    t.push(look(10_000, MoveState::Rebalancing, 10 * GIB, 0));
    let idle = t.push(look(20_000, MoveState::Idle, 10 * GIB, 0));
    assert_eq!(
        (idle.rate, idle.done_permille),
        (None, None),
        "nothing moves"
    );
    let again = t.push(look(30_000, MoveState::Rebalancing, 2 * GIB, 8 * GIB));
    assert_eq!(again.rate, None, "a fresh run: one look");
    assert_eq!(again.done_permille, Some(0), "its own 100 %");
    // counters that went back (a node restarted) start it again too
    t.push(look(40_000, MoveState::Rebalancing, 4 * GIB, 6 * GIB));
    let back = t.push(look(50_000, MoveState::Rebalancing, GIB, 6 * GIB));
    assert_eq!(back.rate, None);
}

#[test]
fn the_text_says_the_state_the_moves_and_each_node() {
    let v = disks_answer(true, Some(mv("*", AdminMove::Running, 10, GIB)), vec![]);
    let doc = combine(
        StoreKind::Block,
        0,
        vec![node_fill_block(&disk_status_from("n1", &v))],
        None,
        None,
    );
    let mut t = Tracker::default();
    let view = t.push(doc);
    let text = view_text(&view);
    assert!(text.starts_with("rebalancing"), "{text}");
    assert!(text.contains("n1"), "{text}");
    assert!(text.contains("azlin-data2"), "{text}");
    assert!(!text.contains('`'), "{text}");
}

/// ARCH27 K8-5 (the heartbeat side of `dev rebalance`): a server's PG report is stamped by its
/// own clock and was judged against this computer's. A server whose clock runs 700 s behind,
/// reporting a settled map 30 s ago, counted as stale; it is moved onto the control database's
/// clock by the offset its heartbeat showed, and judged against that clock.
#[test]
fn k8_5_a_pg_report_is_judged_on_the_control_database_s_clock() {
    const DB_NOW: i64 = 1_760_000_000;
    let m = three_servers(7);
    // the node's clock is 700 s behind: its report "30 s ago" says DB_NOW - 730 by its clock
    let heard = azlin_proto::control::Heard::new(DB_NOW, Some(DB_NOW - 30), Some(DB_NOW - 730));
    let raw = report(DB_NOW - 730, true, Some(7));
    let all = |r: PgHealth| -> std::collections::BTreeMap<ServerId, PgHealth> {
        (1..=3).map(|id| (id, r.clone())).collect()
    };
    assert!(
        !map_settled(&m, &all(raw.clone()), DB_NOW),
        "the node's own stamp reads as stale"
    );
    let moved = on_db_clock(&raw, Some(heard));
    assert_eq!(moved.at, DB_NOW - 30);
    assert!(map_settled(&m, &all(moved), DB_NOW));
    // a node running an hour ahead that went quiet 11 minutes ago is stale on the database's clock
    let ahead = azlin_proto::control::Heard::new(DB_NOW, Some(DB_NOW - 660), Some(DB_NOW + 2_940));
    let quiet = on_db_clock(&report(DB_NOW + 2_940, true, Some(7)), Some(ahead));
    assert_eq!(quiet.at, DB_NOW - 660);
    assert!(!map_settled(&m, &all(quiet), DB_NOW));
    // a node of a release before received_at: its report as it is
    assert_eq!(on_db_clock(&raw, None).at, raw.at);
}

/// TESTREVIEW27 (rebalance_tests.rs:189, :289, ARCH27 K1-4): `of_heartbeats` itself, on the
/// stand-in database - each map server's newest heartbeat (`node_status`, node id = server id)
/// read, a node the map does not list left out. Settled only when every server of the map has a
/// fresh report settled under the published epoch: none reported, one missing, one stale, or one
/// settled under the epoch before is not settled.
#[test]
fn of_heartbeats_settles_only_with_every_servers_fresh_report() {
    use azlin_proto::pghealth::PgHealth;
    use azlin_proto::placement::map::{DiskState, Rule, Server};
    use azlin_proto::server_word::PlacedPieces;

    use super::super::words::tests::{pubkey_of, says};
    let dir = tempfile::tempdir().unwrap();
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let (key, _) = super::super::map::key_init_with(
            &ctl,
            "trial",
            super::super::map::Root::Open(&fixture::root()),
        )
        .await
        .unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let mut first = fixture::first("eu1", Rule::ONE_SERVER, now);
        let dc = super::super::map::ensure_dc(&mut first, "ams1", "ams");
        for id in [7u32, 8] {
            super::super::map::put_server(
                &mut first,
                Server {
                    id,
                    dc,
                    name: format!("s{id}"),
                    sign_pubkey: pubkey_of(u64::from(id)),
                    cluster_addr: format!("10.0.0.{id}:9001"),
                    ..fixture::server(id, dc)
                },
            )
            .unwrap();
            for t in 0..3 {
                let disk =
                    super::super::map::add_disk(&mut first, id, &format!("t{id}{t}"), 16_000, 1000)
                        .unwrap();
                super::super::map::set_disk_state(&mut first, disk, DiskState::BurnIn).unwrap();
                super::super::map::set_disk_state(&mut first, disk, DiskState::In).unwrap();
            }
        }
        super::super::map::publish(&ctl, &key.sign(&first).unwrap())
            .await
            .unwrap();
        // server `node` signed its report `ago` seconds ago
        let beat = |node: u64, ago: i64, settled: Option<u64>| {
            let ctl = &ctl;
            async move {
                says(ctl, node, |facts| {
                    facts.said_at -= ago;
                    facts.placed = PlacedPieces::Report(Box::new(PgHealth {
                        at: facts.said_at,
                        epoch: settled,
                        settled: settled.is_some(),
                        settled_epoch: settled,
                        ..Default::default()
                    }));
                })
                .await;
            }
        };
        let settled = || {
            let ctl = &ctl;
            async move {
                let doc = of_heartbeats(ctl, "trial", "eu1").await.unwrap();
                (doc.map_epoch, doc.settled, doc.nodes.len())
            }
        };
        // nobody reported
        assert_eq!(settled().await, (Some(1), Some(false), 0));
        // a node the map does not list, settled: neither counted nor listed
        beat(9, 0, Some(1)).await;
        assert_eq!(settled().await, (Some(1), Some(false), 0));
        // one of the two servers settled, the other silent
        beat(7, 0, Some(1)).await;
        assert_eq!(settled().await, (Some(1), Some(false), 1));
        // both: settled
        beat(8, 0, Some(1)).await;
        assert_eq!(settled().await, (Some(1), Some(true), 2));
        // server 8's report gone stale
        beat(8, 3_600, Some(1)).await;
        assert_eq!(settled().await.1, Some(false), "a stale report settled it");
        // somebody writes the report of server 7 and the time of now into its row
        ctl.client
            .execute(
                "update node_status set pg_health = (select pg_health from node_status where node_id = 7), received_at = (select received_at from node_status where node_id = 7) where node_id = 8",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(settled().await.1, Some(false), "it did not sign it now");
        // a new epoch both servers settled only under the one before
        beat(8, 0, Some(1)).await;
        let mut second = first.successor(now);
        second.disks[0].weight_milli = 900;
        super::super::map::publish(&ctl, &key.sign(&second).unwrap())
            .await
            .unwrap();
        assert_eq!(
            settled().await,
            (Some(2), Some(false), 2),
            "settled under the epoch before"
        );
        beat(7, 0, Some(2)).await;
        beat(8, 0, Some(2)).await;
        assert_eq!(settled().await, (Some(2), Some(true), 2));
    });
}
