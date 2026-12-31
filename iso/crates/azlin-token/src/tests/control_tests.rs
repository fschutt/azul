//! The control plane's trust in Turso (RCONTROL17, iso/docs/REVIEW-CONTROL-2026-10.md): what the
//! token server seals, mints and answers only follows rows a token master signed or MAC'd, so a
//! Turso writer can neither have a secret sealed to itself nor send a client elsewhere.

use azlin_proto::keys::BoxKey;
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig;
use serde_json::{json, Value as J};

use azlin_proto::master::{GenerationRow, DEFAULT_OVERLAP_SECS};

use crate::asks::{body_of, call, T};
use crate::counting_masters;
use crate::tests::{ready, scripted_sent, Row};

/// The scripted server's master (generation 0, `[7; 32]`).
fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

/// iso-rest-H1: whoever holds a full token of the control database deletes the rows of
/// `master_generations`, or puts his own key there. The server took the empty table for a database
/// from before the signatures and sealed the clusters' secrets to every key in it.
#[test]
fn a_table_of_generations_without_our_master_makes_no_row_count() {
    let stranger = MasterKey::new(0, [8; 32]);
    let planted = generation(&GenerationRow::root(&stranger, T - 86_400));
    for rows_there in [vec![], vec![planted]] {
        let (svc, _, _) = scripted_sent(vec![("from master_generations", rows_there)]);
        let signers = ready(svc.signers(T));
        assert_eq!(signers.err().map(|e| e.status), Some(503));
    }
}

/// `master_generations` with the scripted server's master as the root.
pub(crate) fn generations() -> (&'static str, Vec<Row>) {
    let m = master();
    let root: Row = vec![
        ("gen", json!(0)),
        ("pubkey", json!(m.public_b64())),
        ("vouched_by", J::Null),
        ("vouch", J::Null),
        ("activated_at", json!(T - 86_400)),
        ("created_at", json!(T - 86_400)),
    ];
    ("from master_generations", vec![root])
}

/// A `blocks` row with `key` as its box key, signed by `by` (none: unsigned).
pub(crate) fn block_row(id: i64, key: &str, by: Option<&MasterKey>) -> Row {
    let b = azlin_proto::control::Block {
        id,
        name: format!("b{id}"),
        endpoint: "http://127.0.0.1:9000".into(),
        box_pubkey: key.to_string(),
        k: 2,
        m: 1,
        created_at: T - 86_400,
        backend: "local".into(),
    };
    let sig = by.map(|m| m.sign_row(&rowsig::block_msg(&b)));
    vec![
        ("id", json!(b.id)),
        ("name", json!(b.name)),
        ("endpoint", json!(b.endpoint)),
        ("box_pubkey", json!(b.box_pubkey)),
        ("k", json!(2)),
        ("m", json!(1)),
        ("created_at", json!(b.created_at)),
        ("backend", json!("local")),
        ("sig", sig.map(J::from).unwrap_or(J::Null)),
    ]
}

/// The `block_id` of every `block_secrets` row the server wrote.
fn sealed_blocks(sent: &std::sync::Mutex<Vec<J>>) -> Vec<i64> {
    let sent = sent.lock().unwrap();
    sent.iter()
        .filter(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .contains("into block_secrets")
        })
        .filter_map(|s| s["args"][0]["value"].as_str()?.parse().ok())
        .collect()
}

#[test]
fn the_upkeep_seals_block_secrets_only_to_blocks_a_master_signed() {
    let (k1, k2) = (BoxKey::generate(), BoxKey::generate());
    let blocks = vec![
        block_row(1, &k1.public_b64(), Some(&master())),
        block_row(2, &k2.public_b64(), None),
    ];
    let (svc, _, sent) = scripted_sent(vec![generations(), ("from blocks", blocks)]);
    ready(svc.upkeep(T));
    let sealed = sealed_blocks(&sent);
    assert!(!sealed.is_empty(), "the signed block gets its epochs");
    assert!(
        sealed.iter().all(|b| *b == 1),
        "nothing sealed to the unsigned block 2: {sealed:?}"
    );
}

#[test]
fn a_block_whose_box_key_a_writer_swapped_gets_no_block_secret() {
    let real = BoxKey::generate();
    let mut swapped = block_row(1, &real.public_b64(), Some(&master()));
    let writer = BoxKey::generate();
    for (col, v) in swapped.iter_mut() {
        if *col == "box_pubkey" {
            *v = json!(writer.public_b64());
        }
    }
    let (svc, _, sent) = scripted_sent(vec![generations(), ("from blocks", vec![swapped])]);
    ready(svc.upkeep(T));
    assert_eq!(sealed_blocks(&sent), Vec::<i64>::new());
}

/// Generation 0 (the scripted server's master, root since `T` - 10 days) and generation 1
/// (`[8; 32]`), vouched for by 0 and activated `ago` seconds before `T`.
pub(crate) fn rotated(ago: i64) -> (MasterKey, MasterKey, Vec<GenerationRow>) {
    let (g0, g1) = (master(), MasterKey::new(1, [8; 32]));
    let rows = vec![
        GenerationRow::root(&g0, T - 10 * 86_400),
        GenerationRow::vouched(&g0, &g1, T - ago),
    ];
    (g0, g1, rows)
}

/// A `master_generations` row as the database answers it.
pub(crate) fn generation(g: &GenerationRow) -> Row {
    vec![
        ("gen", json!(g.gen)),
        ("pubkey", json!(g.pubkey)),
        ("vouched_by", json!(g.vouched_by)),
        ("vouch", json!(g.vouch)),
        ("activated_at", json!(g.activated_at)),
        ("created_at", json!(g.activated_at)),
    ]
}

fn gens(m: &[MasterKey]) -> Vec<u32> {
    m.iter().map(|m| m.gen).collect()
}

#[test]
fn a_generation_counts_until_its_successors_activation_and_the_overlap() {
    let (g0, g1, rows) = rotated(3600);
    let held = vec![g1.clone(), g0.clone()];
    assert_eq!(
        gens(&counting_masters(&held, &rows, T)),
        vec![1, 0],
        "inside the overlap"
    );
    let after = T - 3600 + DEFAULT_OVERLAP_SECS.to_i64();
    assert_eq!(
        gens(&counting_masters(&held, &rows, after)),
        vec![1],
        "retired"
    );
    assert!(
        counting_masters(&held, &[], after).is_empty(),
        "an emptied table names no master"
    );
}

#[test]
fn a_writer_cannot_retire_a_generation_or_bring_in_one_the_server_does_not_hold() {
    let (g0, g1, mut rows) = rotated(2 * DEFAULT_OVERLAP_SECS.to_i64());
    // generation 1's vouch made up: it retires nothing, and it is not listed with its key either
    let forged = GenerationRow {
        vouch: Some(g1.sign_row(b"not a vouch")),
        ..rows[1].clone()
    };
    rows[1] = forged;
    let held = vec![g1.clone(), g0.clone()];
    assert_eq!(gens(&counting_masters(&held, &rows, T)), vec![1, 0]);
    // a generation 2 nobody gave the server retires nothing
    let g2 = MasterKey::new(2, [9; 32]);
    let (_, _, mut rows) = rotated(3600);
    rows.push(GenerationRow::vouched(
        &g1,
        &g2,
        T - 2 * DEFAULT_OVERLAP_SECS.to_i64(),
    ));
    assert_eq!(gens(&counting_masters(&held, &rows, T)), vec![1, 0]);
    // a held generation listed with another key counts not
    let (_, _, mut rows) = rotated(3600);
    rows[1].pubkey = MasterKey::new(1, [1; 32]).public_b64();
    assert_eq!(gens(&counting_masters(&held, &rows, T)), vec![0]);
}

/// The `(kind, message)` of every event of node 0 the server wrote.
fn server_events(sent: &std::sync::Mutex<Vec<J>>) -> Vec<(String, String)> {
    let sent = sent.lock().unwrap();
    sent.iter()
        .filter(|s| {
            let sql = s["sql"].as_str().unwrap_or("");
            // stmts::node_event's arguments: node, at, level, kind, message, count
            sql.starts_with("insert into node_events") && s["args"][2]["value"] == "error"
        })
        .map(|s| {
            let arg = |i: usize| s["args"][i]["value"].as_str().unwrap_or("").to_string();
            (arg(3), arg(4))
        })
        .collect()
}

#[test]
fn a_tick_records_what_failed_where_the_watcher_sees_it_and_names_no_checkout() {
    // generations exist and block 1's row is unsigned: the upkeep seals nothing for it
    let key = BoxKey::generate();
    let blocks = vec![block_row(1, &key.public_b64(), None)];
    let (svc, _, sent) = scripted_sent(vec![generations(), ("from blocks", blocks)]);
    let checkout = "ck_aaaaaaaaaaaaaaaaaaaaaaaaaa";
    svc.state
        .lock()
        .unwrap()
        .pending_approvals
        .insert(checkout.into(), T - 1);
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    let events = server_events(&sent);
    let kinds: Vec<&str> = events.iter().map(|(k, _)| k.as_str()).collect();
    assert!(kinds.contains(&"token_upkeep"), "{events:#?}");
    assert!(
        kinds.contains(&"token_tick"),
        "the failed approval: {events:#?}"
    );
    assert!(
        events.iter().all(|(_, m)| !m.contains(checkout)),
        "no checkout id next to an exact time (D37): {events:#?}"
    );
}

/// X-DELTA-OPS-CMD-29: the tick took ANY failure to ask for its lease for "no table, tick
/// unguarded" - a rate limit, a 5xx, a locked blip - and two isolates then
/// booked the journal side by side, which is what the lease is for. Only a database
/// without the table ticks unguarded now; one that cannot be asked skips its turn, and sends
/// nothing else: the lease is the only statement of this tick.
#[test]
fn x_delta_ops_cmd_29_a_tick_that_cannot_ask_for_its_lease_skips_its_turn() {
    let (svc, seen, _sent, _applied) =
        crate::tests::scripted_failing(vec![], vec!["insert into leases"]);
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    let seen = seen.lock().unwrap();
    assert!(
        seen.iter().any(|s| s.contains("insert into leases")),
        "it asked for the lease: {seen:?}"
    );
    assert!(
        seen.iter().all(|s| s.contains("leases")),
        "nothing else of the tick ran beside an isolate that may hold the lease: {seen:?}"
    );
}

/// REVIEW28 T2-4: a tax journal run that fails reaches the watcher as a problem of the tick (with
/// no checkout or SQL in it, D37). It was only logged, the Worker keeps no log, and the books
/// stopped without anyone hearing of it.
#[test]
fn t2_4_a_failing_post_reaches_the_watcher() {
    let (svc, _, sent, _) =
        crate::tests::scripted_failing(vec![generations()], vec!["from tax_journal"]);
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    let events = server_events(&sent);
    assert!(
        events
            .iter()
            .any(|(k, m)| k == "token_tick" && m == "the tax journal could not post"),
        "{events:#?}"
    );
}

#[test]
fn a_tick_reports_itself_and_when_its_turso_token_ends_where_the_watcher_looks() {
    let (svc, _, sent) = scripted_sent(vec![generations()]);
    let claims = br#"{"a":"rw","exp":1798588800}"#;
    svc.db
        .set_token(Some(format!("h.{}.s", azlin_proto::b64url(claims))));
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    let sent = sent.lock().unwrap();
    let sql = |s: &J| s["sql"].as_str().unwrap_or("").to_string();
    let made = sent
        .iter()
        .position(|s| sql(s).starts_with("create table if not exists service_status"));
    let row = sent
        .iter()
        .position(|s| sql(s).starts_with("insert or replace into service_status"));
    let (Some(made), Some(row)) = (made, row) else {
        panic!("no service_status row: {sent:#?}");
    };
    assert!(made < row, "the table is made before the row goes in");
    let args = &sent[row]["args"];
    assert_eq!(args[0]["value"], "token-server");
    assert_eq!(args[1]["value"], T.to_string());
    assert_eq!(args[2]["value"], "1798588800");
}

#[test]
fn a_body_over_the_limit_is_refused_413_before_anything_is_read_or_written() {
    let (svc, seen, _) = scripted_sent(vec![]);
    let mut req = call("POST", "/v1/checkout", "");
    req.body = vec![b' '; crate::MAX_BODY_BYTES.to_usize() + 1];
    let r = ready(svc.handle(req, T));
    let out = body_of(&r);
    assert_eq!(r.status, 413, "{out}");
    assert_eq!(out["error"], "body_too_large", "{out}");
    assert!(seen.lock().unwrap().is_empty(), "the database is not asked");
    let mut ok = call("POST", "/v1/checkout", "");
    ok.body = vec![b' '; crate::MAX_BODY_BYTES.to_usize()];
    assert_ne!(
        ready(svc.handle(ok, T)).status,
        413,
        "the limit itself is fine"
    );
}

#[test]
fn the_rate_limit_still_limits_and_its_memory_forgets_old_windows_and_stays_bounded() {
    let svc = crate::tests::service(false);
    let ip = |i: usize| format!("10.{}.{}.{}", i / 65_536, (i / 256) % 256, i % 256);
    let max = crate::limits::Class::Strict.per_window();
    for i in 0..crate::RATE_MAP_MAX + 50 {
        svc.counted("checkout", max, &ip(i), T);
    }
    let size = svc.state.lock().unwrap().rate.len();
    assert!(size <= crate::RATE_MAP_MAX, "{size}");
    let limited: Vec<bool> = (0..21)
        .map(|_| svc.counted("pay", max, "192.0.2.1", T))
        .collect();
    assert!(
        !limited[19] && limited[20],
        "the 21st in 10 minutes is refused"
    );
    // ten minutes later every earlier window is over and forgotten
    svc.counted("checkout", max, "192.0.2.9", T + 601);
    let st = svc.state.lock().unwrap();
    assert!(
        st.rate.values().all(|(start, _)| *start == T + 601),
        "{}",
        st.rate.len()
    );
}

#[test]
fn a_config_printed_for_a_log_shows_no_master_and_no_issuer_key() {
    let mut cfg = crate::tests::service(false).config();
    cfg.token_masters = vec![master().entry().into()];
    cfg.issuer_keys.insert(
        "100GB/2026".into(),
        "-----BEGIN PRIVATE KEY-----\ns3cr3t-pem-body\n".into(),
    );
    cfg.webhook_secret = Some("whsec".into());
    let shown = format!("{cfg:?}");
    assert!(!shown.contains(&azlin_proto::b64(&[7u8; 32])), "{shown}");
    assert!(
        !shown.contains("PRIVATE KEY") && !shown.contains("s3cr3t-pem-body"),
        "{shown}"
    );
    assert!(!shown.contains("whsec"), "{shown}");
    assert!(
        shown.contains("100GB/2026"),
        "it names what it holds: {shown}"
    );
}

#[test]
fn only_the_scheduler_makes_the_token_the_periodic_work_takes() {
    // The hosts' loops (other crates) and the dev route in lib.rs make it; no route of the
    // server's own files may, or a request would wait for the whole periodic work again.
    fn walk(dir: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("the source folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n != "tests") {
                    walk(&path, found);
                }
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            if text.contains("SchedulerToken::scheduler()") {
                found.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    let mut found = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert_eq!(found, ["lib.rs"], "made outside the scheduler's places");
}
