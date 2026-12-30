//! `--json` (iso/docs/AZCTL-JSON.md): the envelope, the error kinds, the action document, the
//! documents' shapes (a "schema snapshot": every key with the JSON type of its value), and the pure
//! helpers the new commands (`connections`, `net`, `speed`, `selftest`, `secrets status`) are made
//! of. No Turso, no network: the builders take rows and answer documents.

use super::signed::Signed;
use azlin_proto::control::{Block, Node, NodeStatus};
use azlin_proto::hrana::HranaError;
use azlin_proto::paging::BlockVerdict;
use azlin_proto::units::{ByteSize, Secs};
use serde_json::{json, Value};

use super::out::{self, Action};
use super::{connections, net, ops, release, secrets, speed};

/// Every leaf replaced by its JSON type (`int` and `float` apart), arrays by the shape of their
/// first element: what a consumer of the document relies on, without the values.
fn shape(v: &Value) -> Value {
    match v {
        Value::Null => json!("null"),
        Value::Bool(_) => json!("bool"),
        Value::Number(n) if n.is_f64() => json!("float"),
        Value::Number(_) => json!("int"),
        Value::String(_) => json!("string"),
        Value::Array(a) => Value::Array(a.first().map(shape).into_iter().collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), shape(x))).collect()),
    }
}

fn block(id: i64, name: &str) -> Signed<Block> {
    Signed::for_test(Block {
        id,
        name: name.into(),
        endpoint: format!("http://127.0.0.1:{}", 9000 + id),
        box_pubkey: String::new(),
        k: 2,
        m: 1,
        created_at: 1_759_000_000,
        backend: "local".into(),
    })
}

fn node(id: i64, block_id: i64, slot: u32) -> Signed<Node> {
    Signed::for_test(Node {
        id,
        block_id,
        slot,
        name: format!("n{id}"),
        sign_pubkey: String::new(),
        mesh_id: String::new(),
        box_pubkey: String::new(),
        cluster_addr: format!("127.0.0.1:{}", 17000 + id),
        public_url: format!("http://127.0.0.1:{}", 9000 + id),
        desired_release: None,
        created_at: 1_759_000_000,
        ipv4: Some("127.0.0.1".into()),
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    })
}

fn status(node_id: i64, reported_at: i64, ready: bool) -> NodeStatus {
    NodeStatus {
        node_id,
        release: Some("v0.1.0".into()),
        role: Some("follower".into()),
        term: Some(3),
        applied_index: Some(120),
        missing_pieces: Some(0),
        disk_used: Some(1_000),
        disk_total: Some(64_000_000_000),
        ready,
        reported_at: Some(reported_at),
        ..Default::default()
    }
}

// ---- the envelope and the errors ------------------------------------------------------------------

#[test]
fn every_document_starts_with_the_contract_the_command_the_environment_and_the_time() {
    let doc = out::envelope(
        &json!({"blocks": []}),
        Some("status"),
        Some("dev"),
        azlin_proto::units::UnixSecs::new(1_759_900_000),
    )
    .expect("serializes");
    let v: Value = serde_json::from_str(&doc).expect("one JSON document");
    assert_eq!(v["contract"], 1);
    assert_eq!(v["command"], "status");
    assert_eq!(v["env"], "dev");
    assert_eq!(v["at"], 1_759_900_000);
    assert_eq!(
        v["blocks"],
        json!([]),
        "the body sits beside the envelope, not under it"
    );
    assert!(!doc.contains('\n'), "a document is one line: {doc}");
}

#[test]
fn a_document_without_a_parsed_command_says_null_rather_than_guessing() {
    let v: Value = serde_json::from_str(
        &out::envelope(&json!({}), None, None, azlin_proto::units::UnixSecs::new(1)).unwrap(),
    )
    .unwrap();
    assert_eq!(v["command"], Value::Null);
    assert_eq!(v["env"], Value::Null);
}

#[test]
fn an_error_document_names_its_kind_and_its_message() {
    let e = out::err(out::NOT_FOUND, "no block named b9");
    let body = serde_json::to_value(out::error_body(&e)).unwrap();
    assert_eq!(
        body,
        json!({"error": {"kind": "not_found", "message": "no block named b9"}})
    );
}

/// The Overview asks `block placement` without a block (it was a usage error, exit 2): every
/// block's placement, in the library's struct the GUI reads back.
#[test]
fn block_placement_without_a_block_is_every_blocks() {
    use clap::Parser;
    for c in ["azctl block placement", "azctl block placement b1"] {
        let r = super::Cli::try_parse_from(c.split_whitespace());
        assert!(r.is_ok(), "`{c}`: {:?}", r.err().map(|e| e.to_string()));
    }
    let nodes: Vec<Signed<Node>> = (0..3)
        .map(|i| {
            Signed::for_test(Node {
                datacenter: Some(format!("dc{}", i + 1)),
                ..(*node(i + 1, 1, u32::try_from(i).unwrap())).clone()
            })
        })
        .collect();
    let b = block(1, "b1");
    let doc = super::fleet::PlacementDoc {
        blocks: vec![super::fleet::placement_doc(&b, &nodes, true)],
    };
    let v = serde_json::to_value(&doc).unwrap();
    assert_eq!(v["blocks"][0]["block"], "b1");
    assert_eq!(v["blocks"][0]["slots"][2]["datacenter"], "dc3");
    assert_eq!(v["blocks"][0]["survives_datacenter_loss"], true);
    assert!(v["blocks"][0]["warnings"].as_array().unwrap().is_empty());
    let back: crate::ctl::api::PlacementDoc = serde_json::from_value(v).unwrap();
    assert_eq!(back, doc, "the GUI reads the library's struct back");
}

#[test]
fn the_kind_of_an_error_comes_from_its_cause() {
    assert_eq!(
        out::kind_of(&out::err(out::NO_ENVIRONMENT, "x")),
        "no_environment"
    );
    let turso_down: anyhow::Error = HranaError::Transport("connection refused".into()).into();
    assert_eq!(out::kind_of(&turso_down), "unreachable");
    let bad_token: anyhow::Error = HranaError::Http(401, "unauthorized".into()).into();
    assert_eq!(out::kind_of(&bad_token), "denied");
    let statement: anyhow::Error = HranaError::Stmt("no such table".into(), "select".into()).into();
    assert_eq!(out::kind_of(&statement), "failed");
    assert_eq!(out::kind_of(&anyhow::anyhow!("anything else")), "failed");
    let wrapped = out::err(out::REFUSED, "rollouts are halted").context("rollout start");
    assert_eq!(
        out::kind_of(&wrapped),
        "refused",
        "a context around a typed error keeps its kind"
    );
}

/// The GUI's banners name who did not answer: the control database at its address (the local
/// one on dev, Turso on trial and live), another address otherwise; nobody for a typed error.
#[test]
fn an_error_says_who_did_not_answer_and_where() {
    let local = || -> anyhow::Error {
        HranaError::Transport(
            "error sending request for url (http://127.0.0.1:8080/v2/pipeline)".into(),
        )
        .into()
    };
    let t = out::classify(&local().context("status"));
    assert_eq!(t.kind, "unreachable");
    assert_eq!(t.peer, Some(out::Peer::ControlDb));
    assert_eq!(t.address.as_deref(), Some("127.0.0.1:8080"));
    let turso: anyhow::Error = HranaError::Transport(
        "error sending request for url (https://azlin-live-me.turso.io/v2/pipeline)".into(),
    )
    .into();
    let t = out::classify(&turso);
    assert_eq!(t.peer, Some(out::Peer::ControlDb));
    assert_eq!(t.address.as_deref(), Some("azlin-live-me.turso.io"));
    let bare: anyhow::Error = HranaError::Transport("connection refused".into()).into();
    let t = out::classify(&bare);
    assert_eq!(
        (t.kind, t.peer, t.address),
        ("unreachable", Some(out::Peer::ControlDb), None)
    );
    let typed = out::classify(&out::err(out::NOT_CONFIGURED, "no turso url"));
    assert_eq!((typed.kind, typed.peer), ("not_configured", None));
    let body = serde_json::to_value(out::error_body(&local())).unwrap();
    assert_eq!(body["error"]["peer"], "control_db");
    assert_eq!(body["error"]["address"], "127.0.0.1:8080");
    let plain = serde_json::to_value(out::error_body(&anyhow::anyhow!("x"))).unwrap();
    assert!(
        plain["error"].get("peer").is_none(),
        "absent when nobody is named"
    );
}

/// A typed read holds the database's error inside its own, with no `source`: it is read as the
/// database's own all the same (the Setup page's first read of a control plane nobody answers on).
#[test]
fn a_typed_reads_database_error_is_read_as_the_databases() {
    let down: anyhow::Error = azlin_proto::q::Error::Db(HranaError::Transport(
        "error sending request for url (http://127.0.0.1:9/v2/pipeline)".into(),
    ))
    .into();
    let t = out::classify(&down);
    assert_eq!(t.kind, "unreachable");
    assert_eq!(t.peer, Some(out::Peer::ControlDb));
    assert_eq!(t.address.as_deref(), Some("127.0.0.1:9"));
    let refused: anyhow::Error =
        azlin_proto::q::Error::Db(HranaError::Http(401, "no".into())).into();
    assert_eq!(out::kind_of(&refused), "denied");
    let other: anyhow::Error = azlin_proto::q::Error::Db(HranaError::Http(500, "no".into())).into();
    assert_eq!(out::kind_of(&other), "failed");
}

#[test]
fn a_question_under_json_is_an_error_that_tells_how_to_answer_it() {
    let e = out::needs_confirmation("order 3 x EX-HDD in dc-a (costs money)?");
    assert_eq!(out::kind_of(&e), "needs_confirmation");
    let m = e.to_string();
    assert!(m.contains("order 3 x EX-HDD"), "{m}");
    assert!(m.contains("--dry-run") && m.contains("--yes"), "{m}");
}

// ---- the action document --------------------------------------------------------------------------

#[test]
fn an_action_document_has_the_fields_the_confirm_dialog_reads() {
    let mut a = Action::destructive(
        "node provision",
        true,
        "Provision server #2345003 as n2345003",
        super::target::Targets::one(super::target::Target::own(
            super::target::TargetKind::Server,
            "server #2345003",
        )),
    );
    a.steps.push("node add".into());
    a.warnings.push("wipes the server's disks".into());
    a.details = json!({"block": "b2", "slot": 0});
    let v = serde_json::to_value(&a).unwrap();
    let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    let mut want = vec![
        "action",
        "costs_money",
        "destructive",
        "details",
        "done",
        "dry_run",
        "result",
        "steps",
        "summary",
        "targets",
        "warnings",
    ];
    want.sort_unstable();
    let mut got = keys.clone();
    got.sort_unstable();
    assert_eq!(got, want);
    assert_eq!(v["done"], false);
    assert_eq!(v["result"], Value::Null, "a plan has no result");
    // X-AR4-25: the confirm names what the action acts on
    assert_eq!(
        v["targets"],
        json!([{ "kind": "server", "words": "server #2345003", "claim": "own" }])
    );
    // any other action's document has no `targets` (the GUI and the pin of this test read none)
    let plain = serde_json::to_value(Action::new("rollout halt", true, "Halt")).unwrap();
    assert!(plain.get("targets").is_none(), "{plain}");
}

#[test]
fn finishing_a_plan_keeps_it_a_plan_and_finishing_a_run_records_its_result() {
    let mut plan = Action::new("rollout halt", true, "Halt every rollout");
    plan.finish(json!({"halted": true}));
    assert!(!plan.done);
    assert_eq!(plan.result, Value::Null);
    let mut run = Action::new("rollout halt", false, "Halt every rollout");
    run.finish(json!({"halted": true}));
    assert!(run.done);
    assert_eq!(run.result, json!({"halted": true}));
}

#[test]
fn a_plan_in_text_lists_its_steps_and_says_nothing_changed() {
    let mut a = Action::new("revoke", true, "Revoke drive d_x");
    a.steps.push("insert a revocation".into());
    a.warnings.push("the drive's devices lose access".into());
    let t = a.text();
    assert!(t.contains("Revoke drive d_x"), "{t}");
    assert!(t.contains("1. insert a revocation"), "{t}");
    assert!(t.contains("the drive's devices lose access"), "{t}");
    assert!(t.contains("dry run"), "{t}");
}

// ---- status ----------------------------------------------------------------------------------------

#[test]
fn a_node_is_up_down_or_not_ready_by_its_heartbeat() {
    let now = 1_759_900_000;
    let n = node(1, 1, 0);
    let fresh = status(1, now - 4, true);
    assert_eq!(
        ops::node_row(&n, Some(&fresh), now, azlin_proto::units::Secs::new(30)).state,
        "up"
    );
    let late = status(1, now - 31, true);
    assert_eq!(
        ops::node_row(&n, Some(&late), now, azlin_proto::units::Secs::new(30)).state,
        "down"
    );
    let starting = status(1, now - 4, false);
    assert_eq!(
        ops::node_row(&n, Some(&starting), now, azlin_proto::units::Secs::new(30)).state,
        "not_ready"
    );
    let never = ops::node_row(&n, None, now, azlin_proto::units::Secs::new(30));
    assert_eq!(never.state, "down");
    assert_eq!(never.heartbeat_age_secs, None);
}

#[test]
fn failed_disks_are_a_list_and_no_repair_has_no_eta() {
    let now = 1_759_900_000;
    let mut st = status(1, now, true);
    st.failed_disks = Some("azlin-data1,azlin-data2".into());
    let row = ops::node_row(
        &node(1, 1, 0),
        Some(&st),
        now,
        azlin_proto::units::Secs::new(30),
    );
    assert_eq!(row.failed_disks, vec!["azlin-data1", "azlin-data2"]);
    assert_eq!(row.repair_eta_secs, None);
    st.missing_pieces = Some(4);
    st.repair_eta = Some(90);
    let row = ops::node_row(
        &node(1, 1, 0),
        Some(&st),
        now,
        azlin_proto::units::Secs::new(30),
    );
    assert_eq!(row.repair_eta_secs, Some(90));
}

#[test]
fn a_blocks_health_is_the_paging_verdict_in_one_word() {
    let v = |can_serve, degraded| BlockVerdict {
        block: "b1".into(),
        failures: 0,
        secondary_problems: 0,
        can_serve,
        degraded,
        page: None,
        class: None,
    };
    assert_eq!(ops::block_health(Some(&v(true, false))), "healthy");
    assert_eq!(ops::block_health(Some(&v(true, true))), "degraded");
    assert_eq!(ops::block_health(Some(&v(false, true))), "cannot_serve");
    assert_eq!(ops::block_health(None), "unknown");
}

#[test]
fn the_status_document_keeps_its_shape() {
    let now = 1_759_900_000;
    let b = block(1, "b1");
    let nodes = vec![node(1, 1, 0)];
    let statuses = vec![status(1, now - 4, true)];
    let doc = ops::StatusDoc {
        control_url: "libsql://127.0.0.1:8080?tls=0".into(),
        blocks: vec![ops::block_status(
            &b,
            &nodes,
            &statuses,
            None,
            now,
            azlin_proto::units::Secs::new(30),
        )],
        open_pages: vec![ops::OpenPage {
            kind: "node-down".into(),
            message: "n2 is down".into(),
            sent_at: now,
        }],
    };
    assert_eq!(
        shape(&serde_json::to_value(&doc).unwrap()),
        json!({
            "control_url": "string",
            "blocks": [{
                "name": "string", "id": "int", "k": "int", "m": "int", "endpoint": "string",
                "backend": "string", "health": "string", "page": "null", "fill": "float",
                "used_bytes": "int", "total_bytes": "int",
                "nodes": [{
                    "name": "string", "id": "int", "slot": "int", "state": "string",
                    "role": "string", "term": "int", "applied_index": "int",
                    "release": "string", "desired_release": "null",
                    "heartbeat_age_secs": "int", "disk_used": "int", "disk_total": "int",
                    "missing_pieces": "int", "pg_short_groups": "int", "repair_bytes_left": "int", "repair_rate": "int",
                    "repair_eta_secs": "null", "failed_disks": [], "live": "null",
                    "live_error": "null"
                }]
            }],
            "open_pages": [{"kind": "string", "message": "string", "sent_at": "int"}]
        })
    );
}

#[test]
fn the_status_text_still_reads_as_before() {
    let now = 1_759_900_000;
    let b = block(1, "b1");
    let nodes = vec![node(1, 1, 0)];
    let statuses = vec![status(1, now - 4, true)];
    let doc = ops::StatusDoc {
        control_url: String::new(),
        blocks: vec![ops::block_status(
            &b,
            &nodes,
            &statuses,
            None,
            now,
            azlin_proto::units::Secs::new(30),
        )],
        open_pages: vec![],
    };
    let t = ops::status_text(&doc);
    assert!(
        t.starts_with("block b1   2+1  http://127.0.0.1:9001  1 nodes  fill "),
        "{t}"
    );
    assert!(
        t.contains("  n1   slot 0  up        follower term 3    applied 120"),
        "{t}"
    );
    assert!(t.contains("heartbeat 4s ago"), "{t}");
}

#[test]
fn the_live_figures_come_from_the_nodes_admin_status() {
    let live = ops::live_from(&azlin_proto::admin_doc::NodeAdminStatus {
        uptime_secs: Secs::new(60),
        objects: Some(7),
        stored_bytes: Some(ByteSize::new(4096)),
        garbage_bytes: Some(ByteSize::new(0)),
        tombstones: Some(1),
        requests: 120,
        errors: 2,
        control_fresh: true,
        s3_connections: 3,
        ..Default::default()
    });
    assert_eq!(live.objects, 7);
    assert_eq!(live.s3_connections, Some(3));
    assert_eq!((live.requests, live.errors, live.uptime_secs), (120, 2, 60));
    assert!(live.control_fresh);
    assert_eq!(live.started_by, None, "its init has said nothing yet");
}

#[test]
fn the_status_names_a_server_whose_iso_is_still_in_the_drive() {
    use azlin_proto::admin_doc::{NetStatus, NodeAdminStatus, StartedBy};
    let text = |started_by| {
        let status = NodeAdminStatus {
            net: Some(NetStatus {
                started_by,
                ..Default::default()
            }),
            ..Default::default()
        };
        ops::status_text(&ops::StatusDoc {
            blocks: vec![ops::BlockStatus {
                nodes: vec![ops::NodeRow {
                    live: Some(ops::live_from(&status)),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        })
    };
    assert!(text(StartedBy::Iso).contains("the ISO is still in the drive"));
    assert!(!text(StartedBy::Disk).contains("ISO"));
}

// ---- capacity ----------------------------------------------------------------------------------------

#[test]
fn the_capacity_level_follows_the_40_50_85_thresholds() {
    assert_eq!(ops::capacity_level(0.10).0, "ok");
    assert_eq!(ops::capacity_level(0.40).0, "warn");
    assert_eq!(ops::capacity_level(0.50).0, "order");
    assert_eq!(ops::capacity_level(0.85).0, "stop_placing");
    assert_eq!(ops::capacity_level(0.50).1, "ORDER THE NEXT BLOCK (50 %)");
}

#[test]
fn growth_per_day_is_the_slope_of_the_daily_rollups_and_never_negative() {
    let day = 86_400.0;
    assert_eq!(ops::growth_per_day(None, None), 0.0);
    assert_eq!(
        ops::growth_per_day(Some((0.0, 100.0)), Some((0.0, 100.0))),
        0.0,
        "one point: no slope"
    );
    assert!((ops::growth_per_day(Some((0.0, 0.0)), Some((2.0 * day, 200.0))) - 100.0).abs() < 1e-9);
    assert_eq!(
        ops::growth_per_day(Some((0.0, 500.0)), Some((day, 100.0))),
        0.0,
        "shrinking is no growth"
    );
}

#[test]
fn the_order_date_is_when_the_fill_reaches_the_order_threshold() {
    let now = 1_759_900_000;
    let b = block(1, "b1");
    let total = 3_000_000_000_000_i64; // 3 TB raw, 2+1: 2 TB usable, 1.6 TB sellable
                                       // nothing used, 10 GB a day: the order point (50 % of 1.6 TB = 800 GB) in 80 days
    let usable_per_day = 10_000_000_000.0;
    let c = ops::capacity_block(&b, 3, 0, total, 0, usable_per_day, now);
    assert_eq!(c.level, "ok");
    assert_eq!(
        c.order_by.as_deref(),
        Some(azlin_proto::time::ymd(now + 80 * 86_400).as_str())
    );
    let no_growth = ops::capacity_block(&b, 3, 0, total, 0, 0.0, now);
    assert_eq!(no_growth.order_by, None);
    // past the order point: now
    let full = ops::capacity_block(&b, 3, total * 6 / 10, total, 0, 0.0, now);
    assert_eq!(full.level, "order");
    assert_eq!(full.order_by.as_deref(), Some("now"));
}

/// REVIEW28 C1-13: growth of a fraction of a byte a day made the days to the order point about
/// 1e15; the cast saturated, `now + i64::MAX` overflowed (a panic in a test build, a wrap to a date
/// in 1677 in a release one). A date past a century is none.
#[test]
fn c1_13_a_block_that_grows_by_a_fraction_of_a_byte_a_day_has_no_order_date_and_no_overflow() {
    let now = 1_759_900_000;
    let b = block(1, "b1");
    let total = 3_000_000_000_000_i64;
    for per_day in [1e-9, 1e-3, 1e-30, f64::MIN_POSITIVE] {
        let c = ops::capacity_block(&b, 3, 0, total, 0, per_day, now);
        assert_eq!(c.level, "ok");
        assert_eq!(c.order_by, None, "{per_day} bytes a day");
    }
    // a date within the century is still a date
    let slow = ops::capacity_block(&b, 3, 0, total, 0, 800_000_000_000.0 / 36_000.0, now);
    assert_eq!(
        slow.order_by.as_deref(),
        Some(azlin_proto::time::ymd(now + 36_000 * 86_400).as_str())
    );
    let late = ops::capacity_block(&b, 3, 0, total, 0, 800_000_000_000.0 / 100_000.0, now);
    assert_eq!(late.order_by, None, "past a hundred years");
}

#[test]
fn a_block_at_the_order_threshold_suggests_ordering_servers_for_its_layout() {
    let now = 1_759_900_000;
    let b = block(1, "b1");
    let total = 3_000_000_000_000_i64;
    let full = ops::capacity_block(&b, 3, total * 6 / 10, total, 0, 0.0, now);
    let s = ops::capacity_suggestions(&[full]);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].level, "order");
    assert_eq!(s[0].command, vec!["block", "order", "--count", "3"]);
    let stop = ops::capacity_block(&b, 3, total * 9 / 10, total, 0, 0.0, now);
    let s = ops::capacity_suggestions(&[stop]);
    assert!(
        s.iter().any(|x| x.command == vec!["overflow", "up"]),
        "at 85 % the overflow block is the way out: {s:?}"
    );
    let calm = ops::capacity_block(&b, 3, 0, total, 0, 0.0, now);
    assert!(ops::capacity_suggestions(&[calm]).is_empty());
}

#[test]
fn the_capacity_document_keeps_its_shape() {
    let now = 1_759_900_000;
    let total = 3_000_000_000_000_i64;
    let blocks = vec![ops::capacity_block(
        &block(1, "b1"),
        3,
        total * 6 / 10,
        total,
        5,
        1.0,
        now,
    )];
    let doc = ops::CapacityDoc {
        thresholds: ops::thresholds(),
        suggestions: ops::capacity_suggestions(&blocks),
        blocks,
        cold: Vec::new(),
    };
    assert_eq!(
        shape(&serde_json::to_value(&doc).unwrap()),
        json!({
            "thresholds": {"fill_target": "float", "warn": "float", "order": "float", "stop_placing": "float"},
            "blocks": [{
                "name": "string", "id": "int", "k": "int", "m": "int", "backend": "string",
                "nodes": "int", "fill": "float", "used_bytes": "int", "total_bytes": "int",
                "sellable_bytes": "int", "quota_sold_bytes": "int", "growth_bytes_per_day": "float",
                "order_by": "string", "level": "string", "flag": "string"
            }],
            "suggestions": [{"block": "string", "level": "string", "message": "string", "command": ["string"]}]
        })
    );
}

// ---- disks, reports, rollouts -------------------------------------------------------------------------

#[test]
fn disks_are_listed_worst_first() {
    let row = |node: &str, state: &str, pending: i64, reallocated: i64| ops::DiskRow {
        node: node.into(),
        node_id: 1,
        disk: "azlin-data0".into(),
        state: state.into(),
        pending: Some(pending),
        reallocated: Some(reallocated),
        temp_c: None,
        power_on_hours: None,
        io_errors: 0,
        at: 0,
        score: ops::disk_score(
            state == "failed",
            state != "unhealthy",
            Some(pending),
            Some(reallocated),
        ),
    };
    let mut rows = vec![
        row("n1", "ok", 0, 0),
        row("n2", "ok", 3, 0),
        row("n3", "unhealthy", 0, 0),
        row("n4", "failed", 0, 0),
    ];
    ops::sort_disks(&mut rows);
    let order: Vec<&str> = rows.iter().map(|r| r.node.as_str()).collect();
    assert_eq!(order, vec!["n4", "n3", "n2", "n1"]);
}

/// K5 (TESTREVIEW27 model_tests.rs:309, azctl's side): a `disk_health` row without its SMART
/// counts (the disk did not report them, or its reading did not read) shows them as unknown,
/// never 0. Before the fix `int(..)` made them 0 and AzCtl never saw the null it now shows as
/// "-".
#[test]
fn an_unreported_smart_count_is_unknown_not_0() {
    let row = |pending: Option<&str>| -> std::collections::BTreeMap<String, String> {
        let mut r: std::collections::BTreeMap<String, String> = [
            ("node_id", "1"),
            ("disk", "azlin-data0"),
            ("healthy", "1"),
            ("io_errors", "0"),
            ("at", "1"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        if let Some(p) = pending {
            r.insert("pending".into(), p.into());
            r.insert("reallocated".into(), p.into());
        }
        r
    };
    let known = ops::disk_row(&row(Some("3")), &[], &[]);
    assert_eq!(
        (known.pending, known.reallocated),
        (Some(3), Some(3)),
        "setup"
    );
    let unknown = ops::disk_row(&row(None), &[], &[]);
    assert_eq!(
        (unknown.pending, unknown.reallocated),
        (None, None),
        "K5: an unreported SMART count reads as 0"
    );
    let text = ops::disks_text(&ops::DisksDoc {
        disks: vec![unknown],
    });
    assert!(text.contains("pending -"), "{text}");
}

#[test]
fn a_reported_url_names_its_link_by_the_last_path_segment() {
    assert_eq!(ops::link_id_of("https://dl.azlin.io/l/abc123"), "abc123");
    assert_eq!(ops::link_id_of("https://dl.azlin.io/l/abc123/"), "abc123");
    assert_eq!(ops::link_id_of("abc123"), "abc123");
}

#[test]
fn a_rollout_goes_canary_first_and_skips_the_nodes_already_on_the_version() {
    let blocks = vec![block(1, "b1")];
    let nodes = vec![node(1, 1, 0), node(2, 1, 1), node(3, 1, 2)];
    let mut statuses = vec![status(1, 0, true), status(2, 0, true), status(3, 0, true)];
    statuses[1].release = Some("v0.2.0".into());
    let order = release::rollout_order(&blocks, &nodes, &statuses, "v0.2.0");
    let names: Vec<&str> = order.iter().map(|s| s.node.as_str()).collect();
    assert_eq!(
        names,
        vec!["n3", "n1"],
        "the highest slot first, n2 is there already"
    );
    assert_eq!(order[0].from.as_deref(), Some("v0.1.0"));
    assert_eq!(order[0].to, "v0.2.0");
    assert_eq!(order[0].block, "b1");
}

// ---- connections, net, speed, selftest, secrets -------------------------------------------------------------

#[test]
fn the_connection_total_sums_what_the_nodes_reported() {
    assert_eq!(
        connections::sum_reported(&[Some(2), None, Some(3)]),
        Some(5)
    );
    assert_eq!(
        connections::sum_reported(&[None, None]),
        None,
        "nobody reported: unknown, not 0"
    );
    assert_eq!(connections::sum_reported(&[]), None);
}

#[test]
fn a_pings_round_trip_is_read_from_its_output_on_macos_and_linux() {
    let mac = "PING 127.0.0.1 (127.0.0.1): 56 data bytes\n64 bytes from 127.0.0.1: icmp_seq=0 ttl=64 time=0.045 ms\n";
    assert_eq!(net::ping_ms(mac), Some(0.045));
    let linux = "64 bytes from 203.0.113.10: icmp_seq=1 ttl=57 time=12.3 ms\n";
    assert_eq!(net::ping_ms(linux), Some(12.3));
    assert_eq!(
        net::ping_ms("1 packets transmitted, 0 packets received, 100.0% packet loss"),
        None
    );
}

#[test]
fn a_urls_host_and_port_are_its_scheme_default_when_it_names_none() {
    assert_eq!(
        net::host_port("http://127.0.0.1:9001"),
        Some(("127.0.0.1".to_string(), 9001))
    );
    assert_eq!(
        net::host_port("https://n1.s3.azlin.io/health"),
        Some(("n1.s3.azlin.io".to_string(), 443))
    );
    assert_eq!(
        net::host_port("http://b1.s3.azlin.io"),
        Some(("b1.s3.azlin.io".to_string(), 80))
    );
    assert_eq!(
        net::host_port("https://[2001:db8::1]:9000/"),
        Some(("2001:db8::1".to_string(), 9000))
    );
    assert_eq!(net::host_port("not a url"), None);
}

#[test]
fn reverse_dns_asks_the_arpa_name_and_skips_private_addresses() {
    assert_eq!(
        net::arpa_name("203.0.113.10").as_deref(),
        Some("10.113.0.203.in-addr.arpa")
    );
    assert_eq!(
        net::arpa_name("2001:db8::1").as_deref(),
        Some("1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa")
    );
    assert_eq!(net::arpa_name("n1.s3.azlin.io"), None);
    assert!(!net::is_public("127.0.0.1".parse().unwrap()));
    assert!(!net::is_public("10.0.2.15".parse().unwrap()));
    assert!(!net::is_public("192.168.1.4".parse().unwrap()));
    assert!(net::is_public("8.8.8.8".parse().unwrap()));
}

#[test]
fn a_dns_over_https_answer_gives_the_records_of_the_asked_type() {
    let answer = json!({"Status": 0, "Answer": [
        {"name": "10.113.0.203.in-addr.arpa.", "type": 12, "data": "n1.s3.azlin.io."},
        {"name": "x", "type": 5, "data": "cname.example."}
    ]});
    assert_eq!(net::doh_answers(&answer, 12), vec!["n1.s3.azlin.io"]);
    assert!(net::doh_answers(&json!({"Status": 3}), 12).is_empty());
}

#[test]
fn a_name_is_ok_when_the_resolver_and_cloudflare_answer_what_turso_says() {
    let want = vec!["203.0.113.10".to_string()];
    let (ok, problems) = net::name_check(&want, Some(want.as_slice()), &want);
    assert!(ok && problems.is_empty());
    let (ok, problems) = net::name_check(&want, None, &["198.51.100.1".to_string()]);
    assert!(!ok);
    assert!(problems[0].contains("resolver"), "{problems:?}");
    let (ok, problems) = net::name_check(&want, Some(&[][..]), &want);
    assert!(!ok);
    assert!(problems[0].contains("Cloudflare"), "{problems:?}");
    let (ok, problems) = net::name_check(&want, None, &[]);
    assert!(!ok, "a name that does not resolve: {problems:?}");
}

#[test]
fn throughput_is_bytes_over_seconds_and_nothing_measured_is_zero() {
    assert_eq!(speed::rate(8_000_000, 2.0), 4_000_000.0);
    assert_eq!(speed::rate(8_000_000, 0.0), 0.0);
}

#[test]
fn the_test_bytes_are_the_same_for_the_same_seed_and_differ_between_seeds() {
    let a = speed::test_body(7, 4096);
    assert_eq!(a.len(), 4096);
    assert_eq!(a, speed::test_body(7, 4096));
    assert_ne!(a, speed::test_body(8, 4096));
    assert!(a.iter().any(|b| *b != a[0]), "not a constant fill");
}

#[test]
fn a_selftest_key_lives_under_its_own_prefix() {
    let k = speed::selftest_key(1_759_900_000, 0x4f2a);
    assert_eq!(k, "azctl-selftest/1759900000-4f2a.bin");
}

#[test]
fn the_issuer_year_is_complete_when_every_tier_has_a_key_for_it() {
    let rows = vec![
        ("100GB".to_string(), 2026),
        ("1TB".to_string(), 2026),
        ("100GB".to_string(), 2025),
    ];
    assert!(secrets::issuer_year_complete(
        &rows,
        &["100GB", "1TB"],
        2026
    ));
    assert!(!secrets::issuer_year_complete(
        &rows,
        &["100GB", "1TB", "12TB"],
        2026
    ));
    assert!(!secrets::issuer_year_complete(&rows, &["100GB"], 2027));
}
