//! A paid drive picked up on more than one computer (CASHBAN17): each pick-up claims a token
//! family and a member of its own with the ticket the sealed signup carries, at most three within 30 days of
//! the first, each logged; a planted or wrong ticket mints nothing.

use azlin_proto::master::MasterKey;
use azlin_proto::private::rows::remac_token_rows;
use azlin_proto::rowsig;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, logged_actions, rows, writes, T};
use crate::pool::{self, CLAIMS_MAX, CLAIM_WINDOW_SECS};
use crate::tests::{post, ready, scripted, scripted_sent, Row};
use crate::token_hash;

const FIRST: &str = "dt_f_first.0.the-first-token-of-the-pool-drive";

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

#[test]
fn a_claim_ticket_is_derived_from_the_first_token_and_tells_nothing_of_it() {
    let t = pool::claim_ticket(FIRST);
    assert_eq!(
        t,
        pool::claim_ticket(FIRST),
        "the same drive, the same ticket"
    );
    assert_ne!(t, pool::claim_ticket("dt_f_other.0.x"));
    assert!(t.len() >= 43, "256 bits: {t}");
    assert!(!t.contains("dt_") && !t.contains("first"), "{t}");
    let f = pool::claim_fields(FIRST);
    assert_eq!(f["ticket"], t.as_str());
    assert_eq!(f["max"], CLAIMS_MAX);
    assert_eq!(f["window_days"], CLAIM_WINDOW_SECS.to_i64() / 86_400);
}

#[test]
fn a_pool_drive_is_made_with_its_claim_ticket_s_hash_and_a_master_s_mac() {
    let block: Row = vec![
        ("id", json!(1)),
        ("endpoint", json!("http://127.0.0.1:9000")),
        ("backend", json!("local")),
    ];
    // one node of the block, heard from five seconds ago by the database's clock: a block nobody
    // reports for takes no drive (REVIEW28 X-AR2-A1)
    let node: Row = vec![("id", json!(1)), ("block_id", json!(1))];
    let report: Row = vec![
        ("node_id", json!(1)),
        ("ready", json!(1)),
        ("disk_used", json!(10)),
        ("disk_total", json!(1000)),
        ("reported_at", json!(1_000)),
        ("received_at", json!(1_000)),
        ("db_now", json!(1_005)),
    ];
    let (svc, _, sent) = scripted_sent(vec![
        ("from blocks order by id", vec![block]),
        ("select id, block_id from nodes", vec![node]),
        ("from node_status", vec![report]),
    ]);
    let made = ready(pool::provision(&svc, "100GB", 1, T));
    assert!(made.is_ok(), "{:?}", made.err().map(|e| e.status));
    let sent = sent.lock().unwrap().clone();
    let insert = |table: &str| {
        let prefix = format!("insert into {table}");
        sent.iter()
            .find(|s| s["sql"].as_str().unwrap_or("").starts_with(&prefix))
            .cloned()
            .unwrap_or_else(|| panic!("no insert into {table}"))
    };
    let arg = |s: &J, i: usize| s["args"][i]["value"].as_str().unwrap_or("").to_string();
    let slot = insert("drive_pool");
    let key = pool::pool_key(&master());
    let (drive, token) = pool::open_slot(&key, &arg(&slot, 1), &arg(&slot, 4)).expect("opens");
    let claims = insert("drive_claims");
    assert_eq!(arg(&claims, 0), drive, "{claims}");
    let hash = token_hash(&pool::claim_ticket(&token));
    assert_eq!(arg(&claims, 1), hash, "only the ticket's hash: {claims}");
    let msg = rowsig::claim_msg(&drive, &hash);
    assert!(
        rowsig::mac_ok(&[master()], &msg, Some(arg(&claims, 2).as_str())),
        "{claims}"
    );
    // WO-1: the drive's entitlement carries its MAC from the first row, at version 1
    let row = insert("drives");
    let fields = rowsig::DriveFields {
        id: arg(&row, 0),
        bucket: arg(&row, 1),
        tier: arg(&row, 3),
        quota_bytes: azlin_proto::units::ByteSize::from_i64(arg(&row, 4).parse().unwrap_or(-1))
            .unwrap_or_default(),
        status: arg(&row, 5),
        period_until: arg(&row, 6)
            .parse()
            .ok()
            .map(azlin_proto::units::UnixSecs::new),
        recovery_keys: rowsig::RecoveryKeys::NeverHad,
    };
    assert_eq!(arg(&row, 8), "0", "it never had a recovery key: {row}");
    assert_eq!(
        (fields.id.as_str(), fields.status.as_str()),
        (drive.as_str(), "pool")
    );
    assert!(
        fields.period_until.is_some(),
        "a pool drive has a period: {row}"
    );
    assert!(
        rowsig::mac_ok(
            &[master()],
            &rowsig::drive_msg(&fields, 1),
            Some(arg(&row, 9).as_str())
        ),
        "the pool drive's row is MAC'd: {row}"
    );
}

/// Drive `d_x` (as `rows` has it) with its claims row: `claims` taken, until `until`, MAC'd
/// (`true`) or planted.
fn answers(claims: i64, until: Option<i64>, mac_ok: bool) -> Vec<(&'static str, Vec<Row>)> {
    let hash = token_hash(&pool::claim_ticket(FIRST));
    let mac = if mac_ok {
        rowsig::row_mac(&master(), &rowsig::claim_msg("d_x", &hash))
    } else {
        format!("g0:{}", "00".repeat(32))
    };
    let row: Row = vec![
        ("drive", json!("d_x")),
        ("ticket_hash", json!(hash)),
        ("claims", json!(claims)),
        ("until", json!(until)),
        ("mac", json!(mac)),
    ];
    let mut a = rows("owner", false);
    a.insert(0, ("from drive_claims where drive", vec![row]));
    a
}

fn claim(ticket: &str) -> String {
    json!({ "ticket": ticket }).to_string()
}

#[test]
fn each_pick_up_of_a_paid_drive_is_its_own_device() {
    let ticket = pool::claim_ticket(FIRST);
    let mut tokens = Vec::new();
    for taken in 0..CLAIMS_MAX {
        let (svc, seen, sent) = scripted_sent(answers(taken, Some(T + 86_400), true));
        let r = ready(svc.handle(post("/v1/drives/d_x/claim", &claim(&ticket)), T));
        let body = body_of(&r);
        assert_eq!(r.status, 201, "pick-up {taken}: {body}");
        // each pick-up its own member: one computer can be removed from another, and removing
        // one leaves the others
        let member = format!("pickup-{}", taken + 1);
        assert_eq!(body["member"], json!(member), "{body}");
        let member_insert = sent
            .lock()
            .unwrap()
            .iter()
            .find(|s| {
                s["sql"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("insert into drive_members")
            })
            .cloned()
            .expect("the pick-up's member");
        assert_eq!(
            member_insert["args"][1]["value"],
            json!(member),
            "{member_insert}"
        );
        assert_eq!(body["claims_left"], CLAIMS_MAX - taken - 1, "{body}");
        let token = body["drive_token"].as_str().unwrap_or("").to_string();
        assert!(token.starts_with("dt_") && token != FIRST, "{body}");
        tokens.push(token);
        let written = writes(&seen);
        let has = |needle: &str| written.iter().any(|s| s.contains(needle));
        assert!(
            has("insert into drive_tokens"),
            "a family of its own: {written:#?}"
        );
        assert!(has("claims = claims + 1"), "{written:#?}");
        let actions = logged_actions(&sent);
        assert!(
            actions.iter().any(|a| a == "claim"),
            "the drive's log: {actions:?}"
        );
    }
    tokens.dedup();
    assert_eq!(tokens.len() as i64, CLAIMS_MAX, "each its own family");
}

#[test]
fn the_first_pick_up_starts_its_30_days() {
    let ticket = pool::claim_ticket(FIRST);
    let (svc, _, sent) = scripted_sent(answers(0, None, true));
    let r = ready(svc.handle(post("/v1/drives/d_x/claim", &claim(&ticket)), T));
    assert_eq!(r.status, 201, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let update = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .starts_with("update drive_claims")
        })
        .cloned()
        .expect("the claim is counted");
    let until = azlin_proto::time::day_start(T) + CLAIM_WINDOW_SECS.to_i64();
    assert_eq!(update["args"][0]["value"], until.to_string(), "{update}");
}

#[test]
fn a_fourth_pick_up_or_one_past_the_30_days_mints_nothing() {
    let ticket = pool::claim_ticket(FIRST);
    let cases = [
        (
            answers(CLAIMS_MAX, Some(T + 86_400), true),
            409,
            "claims_used",
        ),
        (answers(1, Some(T - 1), true), 410, "claim_expired"),
    ];
    for (a, status, error) in cases {
        let (svc, seen) = scripted(a);
        let r = ready(svc.handle(post("/v1/drives/d_x/claim", &claim(&ticket)), T));
        let body = body_of(&r);
        assert_eq!(r.status, status, "{body}");
        assert_eq!(body["error"], error, "{body}");
        assert!(writes(&seen).is_empty(), "{error}: {:#?}", writes(&seen));
    }
}

#[test]
fn a_wrong_or_planted_ticket_mints_nothing() {
    let ticket = pool::claim_ticket(FIRST);
    let cases = [
        (answers(0, None, true), "a-made-up-ticket".to_string()),
        (answers(0, None, false), ticket.clone()),
        (rows("owner", false), ticket),
    ];
    for (a, t) in cases {
        let (svc, seen) = scripted(a);
        let r = ready(svc.handle(post("/v1/drives/d_x/claim", &claim(&t)), T));
        assert_eq!(r.status, 401, "{}", body_of(&r));
        assert!(writes(&seen).is_empty(), "{:#?}", writes(&seen));
    }
}

#[test]
fn a_banned_drive_takes_no_pick_up() {
    let ticket = pool::claim_ticket(FIRST);
    let until = T + 3600;
    let reason = "spam";
    let ban_mac = rowsig::row_mac(&master(), &rowsig::ban_msg("d_x", reason, until));
    let banned: Row = vec![
        ("id", json!("d_x")),
        ("bucket", json!("d-x")),
        ("block_id", json!(1)),
        ("tier", json!("100GB")),
        ("quota_bytes", json!(1)),
        ("status", json!("active")),
        ("ban_reason", json!(reason)),
        ("ban_until", json!(until)),
        ("ban_mac", json!(ban_mac)),
    ];
    let mut a = answers(0, None, true);
    a.insert(0, ("from drives d", vec![banned]));
    let (svc, seen) = scripted(a);
    let r = ready(svc.handle(post("/v1/drives/d_x/claim", &claim(&ticket)), T));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "drive_banned");
    assert!(writes(&seen).is_empty());
}

#[test]
fn a_member_name_the_server_gives_itself_is_never_a_member_s() {
    for name in ["recovery-pending", "ctl:alice", "recovery:rk_1", "bridge-k7m2p9qx-owner", ""] {
        let (svc, seen) = scripted(rows("owner", false));
        let body = json!({ "member": name }).to_string();
        let r = ready(svc.handle(call("POST", "/v1/drives/d_x/members", &body), T));
        if name.is_empty() {
            assert_eq!(r.status, 201, "no name: a random one");
            continue;
        }
        assert_eq!(r.status, 400, "{name}: {}", body_of(&r));
        assert!(writes(&seen).is_empty(), "{name}");
    }
    let (svc, _) = scripted(rows("owner", false));
    let body = json!({ "member": "Alice's laptop" }).to_string();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/members", &body), T));
    assert_eq!(r.status, 201, "{}", body_of(&r));
}

#[test]
fn a_rotation_macs_the_drives_claim_tickets_again() {
    let next = MasterKey::new(1, [8; 32]);
    let held = [next.clone(), master()];
    let hash = token_hash(&pool::claim_ticket(FIRST));
    let good: Row = vec![
        ("drive", json!("d_x")),
        ("ticket_hash", json!(hash.clone())),
        (
            "mac",
            json!(rowsig::row_mac(&master(), &rowsig::claim_msg("d_x", &hash))),
        ),
    ];
    let planted: Row = vec![
        ("drive", json!("d_y")),
        ("ticket_hash", json!(hash.clone())),
        ("mac", json!(format!("g0:{}", "00".repeat(32)))),
    ];
    let (svc, _, sent) = scripted_sent(vec![("from drive_claims", vec![good, planted])]);
    let done = ready(remac_token_rows(&svc.db, &held, &next, false));
    let done = done.expect("MAC'd again");
    assert_eq!(done.claims, 1, "{done:?}");
    assert_eq!(done.left, 1, "{done:?}");
    let sent = sent.lock().unwrap().clone();
    let update = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .starts_with("update drive_claims set mac")
        })
        .cloned()
        .expect("the ticket MAC'd by the new generation");
    let mac = update["args"][0]["value"].as_str().unwrap_or("");
    assert!(rowsig::mac_ok(
        &[next],
        &rowsig::claim_msg("d_x", &hash),
        Some(mac)
    ));
}
