//! The tick's retention, run over rows (REVIEW28 T1-TS3): `retention(now)` is the statements
//! that delete what only grows - the books' 10 years among them. The tests that read its SQL for
//! words (`period_until`, `payment_events`) pass for an inverted comparison or a wrong join; this
//! runs every statement on the SQLite stand-in over a row that must go and a row that must stay
//! of each rule, and over the tables retention must never touch.
//!
//! A child of `repeats_sqlite_tests`.

use super::*;
use crate::sqlite_db::sqlite_service;

const DAY: i64 = 86_400;

/// A checkout `id` in `status`, created `created` seconds before now; `plan`: a monthly plan that
/// runs.
fn checkout(db: &Sqlite, id: &str, status: &str, created: i64, plan: bool) {
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, approved_at, recurring, currency) values('{id}', '100GB', 'card', 12, 599, 'DE', 190, '{status}', {c}, {a}, {p}, 'EUR')",
        c = T - created,
        a = if status == "approved" { (T - created).to_string() } else { "null".into() },
        p = i64::from(plan),
    ));
}

/// A payment event of `kind` for `checkout`, `ago` seconds before now.
fn event(db: &Sqlite, checkout: &str, kind: &str, ago: i64) {
    db.exec(&format!(
        "insert into payment_events(at, checkout_id, kind, amount_cents) values({}, '{checkout}', '{kind}', 599)",
        T - ago
    ));
}

/// The evidence and a provider object of `checkout`, linked `ago` seconds ago.
fn evidence(db: &Sqlite, checkout: &str, ago: i64) {
    db.exec(&format!(
        "insert into tax_evidence(checkout_id, item, country, day) values('{checkout}', 'declared', 'DE', {})",
        (T - ago).div_euclid(DAY)
    ));
    db.exec(&format!(
        "insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', 'cs_{checkout}', '{checkout}', {})",
        (T - ago).div_euclid(DAY)
    ));
}

/// A refund the operator asked for, `ago` seconds ago: only a sale has one.
fn refund(db: &Sqlite, checkout: &str, ago: i64) {
    db.exec(&format!(
        "insert into refund_requests(checkout_id, payment, cents, day) values('{checkout}', 'pi_{checkout}', 100, {})",
        (T - ago).div_euclid(DAY)
    ));
}

/// What is left of `table`'s rows that `which` selects, as their `key` column, sorted.
fn left(db: &Sqlite, table: &str, key: &str) -> Vec<String> {
    let mut rows: Vec<String> = db
        .column(&format!("select {key} from {table}"))
        .into_iter()
        .flatten()
        .collect();
    rows.sort();
    rows
}

/// REVIEW28 T1-TS3: every rule of the tick's retention over a row it deletes and a row it keeps.
#[test]
fn t1_ts3_retention_run_over_rows_deletes_what_it_says_and_nothing_else() {
    let (svc, db) = sqlite_service();
    // pages: resolved ones after 90 days, open ones never
    for (id, resolved) in [(1, Some(100 * DAY)), (2, Some(10 * DAY)), (3, None)] {
        db.exec(&format!(
            "insert into pages(id, block_id, kind, message, sent_at, resolved_at) values({id}, 1, 'k', 'm', 1, {})",
            resolved.map_or("null".into(), |ago| (T - ago).to_string())
        ));
    }
    // checkouts that moved no money go after 90 days with their evidence; a sale stays 10 years
    checkout(&db, "ck_unpaid", "pending", 100 * DAY, false);
    evidence(&db, "ck_unpaid", 100 * DAY);
    event(&db, "ck_unpaid", "declined", 100 * DAY);
    checkout(&db, "ck_fresh", "pending", 10 * DAY, false);
    evidence(&db, "ck_fresh", 10 * DAY);
    event(&db, "ck_fresh", "declined", 10 * DAY);
    checkout(&db, "ck_paid", "approved", 100 * DAY, false);
    evidence(&db, "ck_paid", 100 * DAY);
    event(&db, "ck_paid", "paid", 100 * DAY);
    refund(&db, "ck_paid", 100 * DAY);
    // a sale whose last money is older than the links' 548 days: its provider objects and refund requests go, the books stay
    checkout(&db, "ck_quiet", "approved", 600 * DAY, false);
    evidence(&db, "ck_quiet", 600 * DAY);
    event(&db, "ck_quiet", "paid", 600 * DAY);
    refund(&db, "ck_quiet", 600 * DAY);
    // a monthly plan that still runs keeps its links however old its first payment
    checkout(&db, "ck_plan", "approved", 600 * DAY, true);
    evidence(&db, "ck_plan", 600 * DAY);
    event(&db, "ck_plan", "paid", 600 * DAY);
    refund(&db, "ck_plan", 600 * DAY);
    // kept answers: 30 days
    for (i, ago) in [40 * DAY, 5 * DAY].into_iter().enumerate() {
        db.exec(&format!(
            "insert into idempotent_answers(scope, key_hash, caller_hash, answer, mac, day) values('s', 'k{i}', 'c', '{{}}', 'm', {})",
            (T - ago).div_euclid(DAY)
        ));
    }
    // capacity history: 400 days
    for (i, ago) in [450 * DAY, 100 * DAY].into_iter().enumerate() {
        db.exec(&format!(
            "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes) values(1, {}, {}, 1, 1)",
            T - ago,
            i + 1
        ));
        db.exec(&format!(
            "insert into capacity_refusals(day, tier, n) values({}, 't{i}', 1)",
            (T - ago).div_euclid(DAY)
        ));
    }
    // what retention must never touch: what an account has paid for, also long after its end
    db.exec("insert into paid_accounts(account, rev, tier, period_until, version, handed_over, seen, pending, mac) values('0a', 1, '1TB', 1, 1, 1, '', '', 'm')");

    let sweep = ready(svc.db.execute_many(&crate::retention(T)));
    assert!(sweep.is_ok(), "{:?}", sweep.err());

    assert_eq!(
        left(&db, "pages", "id"),
        ["2", "3"],
        "resolved long ago goes, open and recent stay"
    );
    assert_eq!(
        left(&db, "checkouts", "id"),
        ["ck_fresh", "ck_paid", "ck_plan", "ck_quiet"],
        "an unpaid checkout goes after 90 days; every sale stays"
    );
    assert_eq!(
        left(&db, "tax_evidence", "checkout_id"),
        ["ck_fresh", "ck_paid", "ck_plan", "ck_quiet"],
        "the evidence goes with its unpaid checkout and stays with a sale"
    );
    assert_eq!(
        left(&db, "payment_events", "checkout_id"),
        ["ck_fresh", "ck_paid", "ck_plan", "ck_quiet"],
        "a declined attempt goes with its unpaid checkout, the sales' events stay"
    );
    assert_eq!(
        left(&db, "provider_objects", "checkout_id"),
        ["ck_fresh", "ck_paid", "ck_plan"],
        "a sale's links go once nothing can reverse it - not a plan that still runs"
    );
    assert_eq!(
        left(&db, "refund_requests", "checkout_id"),
        ["ck_paid", "ck_plan"]
    );
    assert_eq!(left(&db, "idempotent_answers", "key_hash"), ["k1"]);
    assert_eq!(left(&db, "quota_usage", "quota_bytes"), ["2"]);
    assert_eq!(left(&db, "capacity_refusals", "tier"), ["t1"]);
    assert_eq!(left(&db, "paid_accounts", "account"), ["0a"]);
}

/// X-DELTA-SCHEMA-MONEY2-22: the capacity history is kept by the control database's receipt of a
/// row, not by the node's own stamp. A node whose clock is far ahead stamped rows that were never
/// old enough to go, one far behind had its rows deleted the hour they came. Over rows: the row a
/// node stamped a year and a half ago that the database received yesterday stays, the row stamped
/// now that the database received 450 days ago goes, and a row from before the receipts (no
/// `received_at`) is judged by its own stamp as before.
#[test]
fn x_delta_schema_money2_22_the_capacity_history_is_kept_by_the_receipt() {
    let (svc, db) = sqlite_service();
    // (quota_bytes names the row) stamped T and received 450 days ago: a clock far ahead
    db.exec(&format!(
        "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes, received_at) values(1, {}, 1, 1, 1, {})",
        T,
        T - 450 * DAY
    ));
    // stamped 450 days ago and received yesterday: a clock far behind
    db.exec(&format!(
        "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes, received_at) values(1, {}, 2, 1, 1, {})",
        T - 450 * DAY,
        T - DAY
    ));
    // from before the receipts: its own stamp decides, old, and recent
    db.exec(&format!(
        "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes) values(1, {}, 3, 1, 1)",
        T - 450 * DAY
    ));
    db.exec(&format!(
        "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes) values(1, {}, 4, 1, 1)",
        T - 100 * DAY
    ));
    let sweep = ready(svc.db.execute_many(&crate::retention(T)));
    assert!(sweep.is_ok(), "{:?}", sweep.err());
    assert_eq!(
        left(&db, "quota_usage", "quota_bytes"),
        ["2", "4"],
        "by the receipt where there is one, by the stamp where there is none"
    );
}

/// The fill trend's window is the control database's receipt of the daily sample, not the node's
/// stamp (the same X-DELTA-SCHEMA-MONEY2-22): two samples a node whose clock is far behind stamped
/// 100 and 99 days ago that the database received yesterday are in the window, and one a node whose
/// clock is far ahead stamped yesterday that the database received 100 days ago is not. By `at` the
/// trend read the one and missed the two.
#[test]
fn x_delta_schema_money2_22_the_fill_trend_windows_its_samples_by_the_receipt() {
    let (svc, db) = sqlite_service();
    let ladder = crate::price_tests::decided(1, 0);
    let tier = ladder
        .tiers
        .iter()
        .find(|t| t.watch_fill)
        .expect("a tier whose fill is watched");
    let midnight = |days_ago: i64| (T.div_euclid(DAY) - days_ago) * DAY;
    let sample = |at: i64, received: i64| {
        db.exec(&format!(
            "insert into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes, received_at) values(1, {at}, {}, 1, 1000, {received})",
            tier.quota_bytes
        ));
    };
    sample(midnight(100), T - DAY);
    sample(midnight(99), T - DAY);
    sample(midnight(1), T - 100 * DAY);
    let reports = ready(crate::tiers::fills(&svc, &ladder, T)).expect("the fills");
    let report = reports
        .iter()
        .find(|r| r.tier == tier.id)
        .expect("the watched tier's report");
    assert_eq!(report.samples, 2, "windowed by the receipt");
}
