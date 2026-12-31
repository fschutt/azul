//! A request whose answer was lost, asked again, on Turso's SQL: the first try runs on the real SQLite stand-in
//! (`tests/sqlite_db.rs`) and loses its answer or fails after its transaction, and the same request again meets what that try left
//! in the database, not rows a script stitched together. So the guards decide as the database runs them: the lookup of the kept
//! answer, `insert or ignore`, the counts. A checkout and the issue of a period token.

use serde_json::json;

use crate::asks::{body_of, keyed, KEY, T};
use crate::races_sqlite_tests::one;
use crate::sqlite_db::Sqlite;
use crate::tests::{post, ready};
use crate::{Request, Response, Service};

/// A database behind the code: the guards that read "no rows" from a missing table (X-AR3-N6).
#[path = "schema_gap_tests.rs"]
mod schema_gap_tests;

/// The tick's retention, run over rows (T1-TS3).
#[path = "retention_rows_tests.rs"]
mod retention_rows_tests;

/// The router's refusals, as a real database answers them (T1-TS6).
#[path = "router_refusals_tests.rs"]
mod router_refusals_tests;

/// Another idempotency key.
const OTHER: &str = "DwwODQsKCQgHBgUEAwIBAA";

fn ask(svc: &Service<Sqlite>, req: Request, now: i64) -> Response {
    ready(svc.handle(req, now))
}

// ---- a checkout asked again ----------------------------------------------------------------------

/// A checkout asked again with its idempotency key and the same order gets the first checkout
/// back, and none is made; the same key with another order is refused and makes none either. The
/// script answered the kept answer's lookup with the first try's row; here it is the row the
/// first try wrote.
#[test]
fn a_checkout_asked_again_with_its_key_is_one_checkout() {
    use crate::price_tests::{decided, shown, T0};
    let (svc, db) = crate::sqlite_db::priced_sqlite(&[(decided(1, 0), true)]);
    let (_, public) = azlin_proto::claim::generate();
    let order = |months: i64| {
        json!({
            "tier": "1TB", "method": "sepa", "months": months, "country": "DE",
            "shown": shown(1, 5999, "EUR"),
            "claim_key": azlin_proto::b64(&public),
        })
        .to_string()
    };
    let send =
        |months: i64, now: i64| ask(&svc, keyed(post("/v1/checkout", &order(months)), KEY), now);
    let first = send(12, T0);
    let body = body_of(&first);
    assert_eq!(first.status, 201, "{body}");
    assert_eq!(db.count("from checkouts"), 1);
    assert_eq!(db.count("from idempotent_answers"), 1, "the answer is kept");
    // the answer never arrived: the same order again, under the same key
    let again = send(12, T0 + 60);
    assert_eq!(again.status, 201, "{}", body_of(&again));
    assert_eq!(body_of(&again), body, "the first checkout");
    assert_eq!(db.count("from checkouts"), 1, "no second checkout");
    // another order under the same key: refused, nothing made
    let other = send(6, T0 + 60);
    let refused = body_of(&other);
    assert_eq!(other.status, 422, "{refused}");
    assert_eq!(
        refused["error"],
        azlin_contract::IDEMPOTENCY_KEY_REUSED,
        "{refused}"
    );
    assert_eq!(db.count("from checkouts"), 1, "none made");
}

// ---- a period-token issue asked again ------------------------------------------------------------

/// A period-token issue whose count and kept answer went in but whose answer was lost, asked
/// again: the same blind signatures, the month counted once. The script answered the earlier
/// issue's lookup with a row; here it is the row the first try wrote with its count.
#[test]
fn a_token_issue_asked_again_gets_the_same_answer() {
    let (svc, db) = crate::sqlite_db::sqlite_service();
    svc.cfg.lock().unwrap().year = 2026;
    let issuer = crate::blind::Issuer::generate_dev().expect("an issuer key");
    let pem = issuer.public_pem().expect("a pem");
    svc.state
        .lock()
        .unwrap()
        .issuer_keys
        .insert("100GB/2026".into(), issuer);
    let (key, hash) = crate::payments::new_issue_key();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, approved_at, currency, issue_key_hash) values('ck_1', '100GB', 'card', 12, 2990, 'DE', 190, 'approved', {}, {}, 'EUR', '{hash}')",
        T - 86_400,
        T - 86_400
    ));
    let (_, blinded) = crate::blind::client_blind(&pem, "100GB", 2026).expect("blinded");
    let body = json!({"checkout_id": "ck_1", "issue_key": key, "key_id": "100GB/2026",
                      "blinded": [blinded]})
    .to_string();
    let issue = |now: i64| ask(&svc, post("/v1/tokens/issue", &body), now);
    let issued = |db: &Sqlite| one(db, "select tokens_issued from checkouts where id = 'ck_1'");
    db.lose_answer_once("insert into token_issues");
    let r = issue(T);
    assert!(r.status >= 500, "the answer was lost: {}", body_of(&r));
    db.assert_spent();
    assert_eq!(
        issued(&db),
        Some("1".into()),
        "counted with its kept answer"
    );
    let r = issue(T + 5);
    let v = body_of(&r);
    assert_eq!(r.status, 200, "{v}");
    let kept = one(&db, "select signatures from token_issues").expect("the kept answer");
    let kept: serde_json::Value = serde_json::from_str(&kept).expect("signatures");
    assert_eq!(v["blind_signatures"], kept, "the first try's signatures");
    assert_eq!(v["key_id"], "100GB/2026");
    assert_eq!(issued(&db), Some("1".into()), "counted once");
    assert_eq!(db.count("from token_issues"), 1);
}

/// TESTREVIEW27 lib.rs:1757 (the instalment guard ran only as a script's answer): another
/// request counts the one month due between this request's read and its count. On Turso's SQL
/// the count's guard (`tokens_issued + ? <= ?`) refuses the second: it is told to ask again, the
/// month stays counted once, and no second answer is kept. Without the guard both counted, and a
/// month was signed before its instalment was due.
#[test]
fn two_issues_of_the_one_month_due_at_once_count_it_once() {
    let (svc, db) = crate::sqlite_db::sqlite_service();
    svc.cfg.lock().unwrap().year = 2026;
    let issuer = crate::blind::Issuer::generate_dev().expect("an issuer key");
    let pem = issuer.public_pem().expect("a pem");
    svc.state
        .lock()
        .unwrap()
        .issuer_keys
        .insert("100GB/2026".into(), issuer);
    let (key, hash) = crate::payments::new_issue_key();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, approved_at, currency, issue_key_hash) values('ck_1', '100GB', 'card', 12, 2990, 'DE', 190, 'approved', {}, {}, 'EUR', '{hash}')",
        T - 86_400,
        T - 86_400
    ));
    let (_, blinded) = crate::blind::client_blind(&pem, "100GB", 2026).expect("blinded");
    let body = json!({"checkout_id": "ck_1", "issue_key": key, "key_id": "100GB/2026",
                      "blinded": [blinded]})
    .to_string();
    // the other request's count lands after this one read 0 issued of the 1 due
    db.interleave(
        "update checkouts set tokens_issued",
        "update checkouts set tokens_issued = tokens_issued + 1 where id = 'ck_1'",
    );
    let r = ask(&svc, post("/v1/tokens/issue", &body), T);
    db.assert_spent();
    let v = body_of(&r);
    assert_eq!(v["error"], "try_again", "{} {v}", r.status);
    assert!(v["blind_signatures"].is_null(), "nothing signed out: {v}");
    assert_eq!(
        one(&db, "select tokens_issued from checkouts where id = 'ck_1'"),
        Some("1".into()),
        "the month due is counted once"
    );
    assert_eq!(db.count("from token_issues"), 0, "no answer kept for it");
}
