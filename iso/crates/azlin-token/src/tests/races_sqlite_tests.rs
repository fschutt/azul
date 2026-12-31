//! The token server's guards against a write that lands between a request's read and its own
//! write, on Turso's SQL (TESTREVIEW27, TURSO27 P2): each test runs the request on the real
//! SQLite stand-in (`tests/sqlite_db.rs`) with the other writer's statements committed right
//! before the guarded transaction (`Sqlite::interleave`), so the guard's own SQL and arguments
//! decide - not a script answering it with the empty result it would give. Each has its control:
//! the same request without the other writer does its write.

use serde_json::json;

use crate::asks::{body_of, keyed, KEY};
use crate::sqlite_db::{priced_sqlite, Sqlite};
use crate::tests::{post, ready};

const DAY: i64 = 86_400;

pub(crate) fn one(db: &Sqlite, sql: &str) -> Option<String> {
    db.column(sql).first().cloned().flatten()
}

// ---- prices: the lock, one key -------------------------------------------------------------

use crate::price_tests::{at_most, decided, shown, with_price, T0};

/// A server selling ladder 1 (1 TB at 59.99 a year) and, since yesterday, ladder 2 (69.99), with
/// checkout `ck_old` of 1 TB on ladder 1 in `status`: the issue key that renews it.
fn renewable(status: &str, tier: &str) -> (crate::Service<Sqlite>, Sqlite, String) {
    let v2 = with_price(decided(2, T0 - DAY), "1TB", 699, 6999);
    let (svc, db) = priced_sqlite(&[(decided(1, 0), true), (v2, true)]);
    let (key, hash) = crate::payments::new_issue_key();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, ladder_version, currency, issue_key_hash) values('ck_old', '{tier}', 'sepa', 12, 5999, '{status}', {}, 1, 'EUR', '{hash}')",
        T0 - 300 * DAY
    ));
    (svc, db, key)
}

fn renew(svc: &crate::Service<Sqlite>, key: &str) -> crate::Response {
    let (_, public) = azlin_proto::claim::generate();
    let body = json!({
        "tier": "1TB", "method": "sepa", "months": 12, "country": "DE",
        "shown": at_most(5999, "EUR"), "claim_key": azlin_proto::b64(&public),
        "renews": {"checkout_id": "ck_old", "issue_key": key},
    });
    ready(svc.handle(post("/v1/checkout", &body.to_string()), T0))
}

/// TESTREVIEW27 (price_tests.rs:303) on Turso's SQL: a price lock renews once.
/// - Another renewal, paid, takes the lock between this one's read and its claim: the guarded
///   claim changes no row - 409 `lock_used`, no checkout made, the lock stays the other's.
/// - One whose lock a renewal that was never paid holds takes it over.
/// - A lock a paid renewal used, an unpaid earlier checkout and another tier renew nothing.
/// - The control renews at the locked price and holds the lock.
#[test]
fn a_price_lock_renews_once() {
    let renewed_by = |db: &Sqlite| one(db, "select renewed_by from checkouts where id = 'ck_old'");
    let other = |status: &str| {
        format!(
            "insert into checkouts(id, tier, method, months, amount_cents, status, created_at) values('ck_other', '1TB', 'sepa', 12, 5999, '{status}', {T0}); update checkouts set renewed_by = 'ck_other' where id = 'ck_old'"
        )
    };
    // the race: the other renewal, paid, claims the lock in between
    let (svc, db, key) = renewable("approved", "1TB");
    db.interleave("update checkouts set renewed_by", &other("approved"));
    let r = renew(&svc, &key);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "lock_used");
    assert_eq!(db.count("from checkouts"), 2, "no checkout made");
    assert_eq!(renewed_by(&db).as_deref(), Some("ck_other"));
    // the other renewal never paid: its lock is given back to this one
    let (svc, db, key) = renewable("approved", "1TB");
    db.interleave("update checkouts set renewed_by", &other("pending"));
    let r = renew(&svc, &key);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    let id = body_of(&r)["checkout_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(renewed_by(&db), Some(id));
    // used by a paid renewal before the read; an unpaid earlier checkout; another tier
    let (svc, db, key) = renewable("approved", "1TB");
    db.exec(&other("approved"));
    let r = renew(&svc, &key);
    assert_eq!(
        (r.status, body_of(&r)["error"].clone()),
        (409, json!("lock_used"))
    );
    for (status, tier, code, want) in [
        ("pending", "1TB", "not_paid", 409),
        ("approved", "100GB", "lock_tier", 400),
    ] {
        let (svc, db, key) = renewable(status, tier);
        let r = renew(&svc, &key);
        assert_eq!(r.status, want, "{code}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], code);
        assert_eq!(db.count("from checkouts"), 1, "{code}: no checkout made");
    }
    // the control: the locked price, the lock held by the renewal
    let (svc, db, key) = renewable("approved", "1TB");
    let r = renew(&svc, &key);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["amount_cents"], 5999, "ladder 1's price: {body}");
    assert_eq!(body["ladder_version"], 1);
    let id = body["checkout_id"].as_str().unwrap_or_default().to_string();
    assert_eq!(renewed_by(&db), Some(id));
}

/// Who can write the database gives himself an old price: a paid checkout of last year that was never sold here, or the old
/// price list on a real one. Neither carries the server's seal, so neither renews anything. The same real checkout, as the
/// server wrote it, does.
#[test]
fn a_price_that_somebody_gave_himself_is_not_renewed() {
    let strict = |change: &str| {
        let (svc, db, key) = renewable("approved", "1TB");
        svc.cfg.lock().unwrap().unsealed_rows_count = false;
        let master = crate::sqlite_db::master_of_these_tests();
        let settings = crate::tax_settings::Settings::default()
            .replace(&master, azlin_tax::Day::from_unix(T0));
        ready(svc.dbs.biz.commit(&settings)).expect("the tax settings");
        let old = "select * from checkouts where id = 'ck_old'";
        let rows = ready(svc.dbs.biz.query(old, vec![])).expect("the old checkout");
        let sold = crate::money_seal::Sale::of("ck_old", &rows.first().expect("one row"));
        let seal = crate::money_seal::seal(&master, &sold.msg());
        db.exec(&format!("update checkouts set mac = '{seal}'"));
        db.exec(&format!("update checkouts set {change}"));
        let r = renew(&svc, &key);
        (r.status, db.count("from checkouts"), body_of(&r))
    };
    let (status, checkouts, said) = strict("months = 12");
    assert_eq!((status, checkouts), (201, 2), "as it was sold: {said}");
    for change in [
        "mac = null",
        "ladder_version = 2",
        "ladder_version = null",
        "currency = 'PLN'",
        "amount_cents = 1",
    ] {
        let (status, checkouts, said) = strict(change);
        assert_eq!((status, checkouts), (500, 1), "{change}: {said}");
    }
}

/// The checkout that a renewal continues is gone when the renewal is paid. Nobody can say any more what its price was, or
/// whether another renewal had it. So the payment buys nothing and is no sale; it is money that goes back.
#[test]
fn a_renewal_with_a_missing_row_pays_nothing_out_and_books_nothing() {
    let (svc, db, key) = renewable("approved", "1TB");
    let r = renew(&svc, &key);
    let id = body_of(&r)["checkout_id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_eq!(r.status, 201, "{}", body_of(&r));
    db.exec("delete from checkouts where id = 'ck_old'");
    let paid = ready(crate::payments::approve(&svc, &id, T0 + 60)).expect_err("not approved");
    assert_eq!(
        (paid.status, body_of(&paid)["error"].clone()),
        (409, json!("lock_used"))
    );
    let status = one(
        &db,
        &format!("select status from checkouts where id = '{id}'"),
    );
    assert_eq!(status.as_deref(), Some("declined"));
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        0,
        "no sale"
    );
    assert_eq!(db.count("from signup_handoff"), 0, "no months");
    // and a renewal that is asked for now finds nothing that it could continue
    assert_eq!(renew(&svc, &key).status, 404);
}

/// TESTREVIEW27 (price_tests.rs:685) on Turso's SQL: two tries of one checkout under one
/// idempotency key at the same moment. The second's lookup finds no kept answer; the first keeps
/// its answer before the second commits; the second's kept answer meets the first's primary key
/// (UNIQUE) and it answers the first's checkout - the app pays that one. (The second's own
/// pending checkout is answered to nobody and expires unpaid, as a try cut off before its answer
/// does.)
#[test]
fn two_checkouts_under_one_key_at_once_answer_the_first() {
    let (svc, db) = priced_sqlite(&[(decided(1, 0), true)]);
    let (_, public) = azlin_proto::claim::generate();
    let order = json!({
        "tier": "1TB", "method": "sepa", "months": 12, "country": "DE",
        "shown": shown(1, 5999, "EUR"), "claim_key": azlin_proto::b64(&public),
    })
    .to_string();
    let send = || ready(svc.handle(keyed(post("/v1/checkout", &order), KEY), T0));
    let first = send();
    assert_eq!(first.status, 201, "{}", body_of(&first));
    let first_id = body_of(&first)["checkout_id"].clone();
    // the second's lookup comes before the first's answer is kept ...
    db.exec(
        "create table held as select * from idempotent_answers; delete from idempotent_answers;",
    );
    // ... which is there by the time the second has made its checkout
    db.interleave(
        "insert into checkouts",
        "insert into idempotent_answers select * from held",
    );
    let second = send();
    assert_eq!(second.status, 201, "{}", body_of(&second));
    assert_eq!(
        body_of(&second)["checkout_id"],
        first_id,
        "the first checkout, not its own"
    );
    assert_eq!(body_of(&second), body_of(&first));
    assert_eq!(db.count("from idempotent_answers"), 1, "one answer kept");
    let made = db
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.starts_with("insert into checkouts"))
        .count();
    assert_eq!(made, 2, "the second made its own, answered to nobody");
    // and the same order once more is answered from the kept answer, making nothing
    let third = send();
    assert_eq!(body_of(&third)["checkout_id"], first_id);
    assert_eq!(db.count("from checkouts"), 2);
}
