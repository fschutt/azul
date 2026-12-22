//! The token server's guards in the SQL itself, run by a real SQLite with control.sql
//! (`tests/sqlite_db.rs`, TESTREVIEW27): a voucher spent once, a payment landing between a read
//! and its write, the read-only holds of a bucket - each with the other writer interleaved where
//! the race is, not scripted as the answer the guard would give.

use serde_json::json;

use crate::drives::pending_tests::{body_of, call, T};
use crate::sqlite_db::{
    change_bucket, seed_drive, seed_second_drive, seeded, signed_drive_sql, sqlite_service,
    unwritable_bucket, Sqlite,
};
use crate::tests::ready;
use azlin_proto::control::ReadOnlyWhy;

const DAY: i64 = 86_400;

/// A voucher of one month for any tier, unspent: its code.
fn voucher(db: &Sqlite) -> String {
    let code = azlin_proto::voucher::generate();
    let n = azlin_proto::voucher::normalize(&code).expect("a code");
    db.exec(&format!(
        "insert into vouchers(code_hash, tier, months, value_cents, channel) values('{}', null, 1, 0, 'site')",
        azlin_proto::voucher::hash(&n)
    ));
    code
}

fn redeem_on_drive(code: &str) -> crate::Request {
    let body = json!({"code": code, "drive_id": "d_x"}).to_string();
    call("POST", "/v1/vouchers/redeem", &body)
}

fn period(db: &Sqlite) -> i64 {
    db.column("select period_until from drives where id = 'd_x'")[0]
        .as_deref()
        .and_then(|p| p.parse().ok())
        .expect("a period")
}

/// `(read_only, read_only_reason)` of the bucket row the nodes read.
fn bucket_state(db: &Sqlite) -> (String, Option<String>) {
    let ro = db.column("select read_only from buckets where name = 'd-x'")[0]
        .clone()
        .unwrap_or_default();
    let why = db.column("select read_only_reason from buckets where name = 'd-x'")[0].clone();
    (ro, why)
}

/// A voucher redeemed twice on a drive adds its month once: the second finds it spent.
#[test]
fn a_voucher_redeemed_twice_adds_its_month_once() {
    let (svc, db) = sqlite_service();
    let paid = T + 30 * DAY;
    seed_drive(&db, "active", paid, T);
    let code = voucher(&db);
    let r = ready(svc.handle(redeem_on_drive(&code), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let once = period(&db);
    assert_eq!(
        once,
        paid + 30 * DAY,
        "the month added to the period as it stood"
    );
    let r = ready(svc.handle(redeem_on_drive(&code), T + 60));
    assert_eq!(r.status, 400, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "voucher_invalid");
    assert_eq!(period(&db), once, "added once");
    assert_eq!(db.count("from vouchers where redeemed = 1"), 1);
}

/// TESTREVIEW27: a voucher spent by another request between this one's lookup and its write
/// adds nothing: the spend is guarded in the transaction (it changed no row), so the days, the
/// kept answer and the spend are all left out.
#[test]
fn a_voucher_spent_meanwhile_adds_no_days() {
    let (svc, db) = sqlite_service();
    let paid = T + 30 * DAY;
    seed_drive(&db, "active", paid, T);
    let code = voucher(&db);
    // the other request's spend commits right before this one's transaction
    db.interleave(
        "update vouchers set redeemed = 1",
        "update vouchers set redeemed = 1",
    );
    let r = ready(svc.handle(redeem_on_drive(&code), T));
    assert_eq!(r.status, 400, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "voucher_invalid");
    assert_eq!(period(&db), paid, "no days added");
    assert_eq!(db.count("from idempotent_answers"), 0, "no answer kept");
    assert_eq!(
        db.count("from vouchers where redeemed = 1"),
        1,
        "spent once, by the other"
    );
}

/// TESTREVIEW27: paying an unpaid, read-only drive makes it writable again - its bucket's unpaid
/// hold is lifted.
#[test]
fn a_month_paid_on_an_unpaid_read_only_drive_makes_it_writable() {
    let (svc, db) = sqlite_service();
    let lapsed = T - 20 * DAY;
    seed_drive(&db, "read_only", lapsed, T);
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Unpaid));
    assert_eq!(bucket_state(&db).0, "1");
    let code = voucher(&db);
    let r = ready(svc.handle(redeem_on_drive(&code), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(bucket_state(&db).0, "0", "writable again");
    let status = db.column("select status from drives where id = 'd_x'");
    assert_eq!(status[0].as_deref(), Some("active"));
}

/// ARCH27 K1-1 on Turso's SQL: a month paid on a drive the operator froze lifts the unpaid hold
/// only - the operator's freeze stays, signed, and names the row. Before, the paid path wrote the
/// row writable.
#[test]
fn k1_1_a_payment_leaves_an_operators_freeze_on_the_bucket() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", T - 20 * DAY, T);
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Unpaid));
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Operator));
    let code = voucher(&db);
    let r = ready(svc.handle(redeem_on_drive(&code), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("operator".to_string())),
        "the operator's freeze stays"
    );
    let holds = db.column("select read_only_holds from buckets where name = 'd-x'");
    assert_eq!(
        holds[0].as_deref(),
        Some("operator"),
        "the unpaid hold is lifted"
    );
}

/// ARCH27 K2-18 on Turso's SQL: a payment that lands between a refresh's read of the drive
/// (unpaid past its grace) and its step to read-only keeps the drive writable - the step is
/// guarded by the period it read, and the bucket's unpaid hold goes only with it. Before, the
/// step had no period guard and the bucket was held from the stale read.
#[test]
fn k2_18_a_payment_landing_before_the_refreshs_step_keeps_the_drive_writable() {
    let (svc, db) = sqlite_service();
    let lapsed = T - 20 * DAY;
    seed_drive(&db, "active", lapsed, T);
    let paid = T + 30 * DAY;
    // the payment is a signed write of the drive's row (WO-1): it moves the version the refresh's
    // step is a compare-and-set on
    db.interleave(
        "update drives set tier = ?",
        &signed_drive_sql(&seeded("active", paid), 1),
    );
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let status = db.column("select status from drives where id = 'd_x'");
    assert_eq!(
        status[0].as_deref(),
        Some("active"),
        "the paid drive stays active"
    );
    assert_eq!(bucket_state(&db).0, "0", "its bucket stays writable");
    assert_eq!(
        db.count("from lockdown_log where drive = 'd_x' and action = 'read_only'"),
        0,
        "no read-only step logged"
    );
    // without the payment the step is taken: the control
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", lapsed, T);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let status = db.column("select status from drives where id = 'd_x'");
    assert_eq!(status[0].as_deref(), Some("read_only"));
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("unpaid".to_string()))
    );
}

/// The unique index on payment events (RF5): a provider's event recorded twice is refused by
/// the database itself, whatever the code before it checked.
#[test]
fn a_provider_event_is_recorded_once_by_the_database() {
    let (_, db) = sqlite_service();
    let insert = "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref) values(1, 'ck_1', 'paid', 599, 'in_1')";
    db.exec(insert);
    let twice = db.try_exec(insert);
    assert!(
        twice.as_ref().is_err_and(|e| e.contains("UNIQUE")),
        "the second is refused: {twice:?}"
    );
    assert_eq!(db.count("from payment_events"), 1);
    // events without a provider key (a decline in words) are not limited
    let plain = "insert into payment_events(at, checkout_id, kind, amount_cents, reason) values(1, 'ck_1', 'declined', 0, 'x')";
    db.exec(plain);
    db.exec(plain);
    assert_eq!(db.count("from payment_events where kind = 'declined'"), 2);
}

// ---- the provider webhook (`/v1/webhook/provider`) on a real SQLite -------------------------

const SECRET: &str = "whsec_guards";

/// The provider's event `event` (`refund`, `chargeback`, ...) `id` about checkout `ck_1`, of
/// `amount` cents under `provider_ref`, made at `at`, signed with `secret`.
fn provider_event(
    id: &str,
    event: &str,
    amount: i64,
    provider_ref: &str,
    at: i64,
    secret: &str,
) -> crate::Request {
    provider_event_for("ck_1", id, event, amount, provider_ref, at, secret)
}

/// [`provider_event`] about checkout `checkout`.
fn provider_event_for(
    checkout: &str,
    id: &str,
    event: &str,
    amount: i64,
    provider_ref: &str,
    at: i64,
    secret: &str,
) -> crate::Request {
    let body = json!({
        "event": event, "event_id": id, "created_at": at, "checkout_id": checkout,
        "amount_cents": amount, "provider_ref": provider_ref,
    })
    .to_string();
    let sig = crate::payments::webhook_signature(secret, body.as_bytes());
    crate::Request {
        headers: vec![(crate::payments::SIGNATURE_HEADER.into(), sig)],
        ..crate::tests::post("/v1/webhook/provider", &body)
    }
}

/// A development server (the fake provider's webhook carries every method, REVIEW28 T1-9) whose
/// provider webhook takes [`SECRET`], with checkout `ck_1` approved: 59.99 EUR.
fn approved_checkout() -> (crate::Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    {
        let mut cfg = svc.cfg.lock().unwrap();
        cfg.webhook_secret = Some(SECRET.into());
        cfg.dev = true;
    }
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency) values('ck_1', '1TB', 'card', 12, 5999, 'DE', 190, 'approved', {}, 'EUR')",
        T - DAY
    ));
    (svc, db)
}

fn status(db: &Sqlite) -> Option<String> {
    db.column("select status from checkouts where id = 'ck_1'")[0].clone()
}

/// TESTREVIEW27 (cash_tests.rs:240): the provider webhook refuses a body signed with another
/// secret (nothing recorded) and an event older than its window, and counts an event id once -
/// a reversal delivered twice is one reversal.
#[test]
fn the_provider_webhook_refuses_a_bad_signature_and_counts_an_event_id_once() {
    let (svc, db) = approved_checkout();
    let forged = provider_event("ev_1", "refund", 5999, "re_1", T - 5, "not the secret");
    let r = ready(svc.handle(forged, T));
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(db.count("from payment_events"), 0);
    assert_eq!(db.count("from webhook_events"), 0);
    let stale = provider_event("ev_old", "refund", 5999, "re_1", T - 7 * DAY - 1, SECRET);
    let r = ready(svc.handle(stale, T));
    assert_eq!(r.status, 400, "{}", body_of(&r));
    assert_eq!(
        db.count("from payment_events"),
        0,
        "a stale event records nothing"
    );
    for at in [T, T + 60] {
        let r = ready(svc.handle(
            provider_event("ev_1", "refund", 5999, "re_1", T - 5, SECRET),
            at,
        ));
        assert_eq!(r.status, 200, "{}", body_of(&r));
    }
    assert_eq!(
        db.count("from payment_events where kind = 'refund'"),
        1,
        "one reversal"
    );
    assert_eq!(status(&db).as_deref(), Some("reversed"));
    assert_eq!(db.count("from webhook_events where event_id = 'ev_1'"), 1);
}

/// REVIEW28 T1-9: on a real server `/v1/webhook/provider` carries cash checkouts only (the
/// operator's `azctl payments cash activate`); a provider's payments arrive on its own webhook.
/// Whoever held the signing secret could approve any checkout for free (a drive, and a sale booked
/// without money) or reverse any checkout whose id they knew. A signed `paid` or `refund` event
/// for a card checkout is refused (403 `not_cash`, nothing recorded, its id not noted), a cash
/// checkout still approves, and the development server's fake provider keeps using the channel
/// for every method.
#[test]
fn t1_9_a_signed_paid_event_for_a_card_checkout_is_refused_on_a_real_server() {
    let (svc, db) = approved_checkout();
    svc.cfg.lock().unwrap().dev = false;
    for (id, method, status) in [
        ("ck_2", "card", "pending"),
        ("ck_cash", crate::cash::METHOD, crate::cash::AWAITING),
    ] {
        db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency) values('{id}', '1TB', '{method}', 12, 5999, 'DE', 190, '{status}', {}, 'EUR')",
            T - 60
        ));
    }
    let state =
        |id: &str| db.column(&format!("select status from checkouts where id = '{id}'"))[0].clone();
    // a card checkout: neither a payment nor a reversal is taken
    let paid = provider_event_for("ck_2", "ev_p", "paid", 5999, "pi_1", T - 5, SECRET);
    let r = ready(svc.handle(paid, T));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "not_cash");
    let refund = provider_event_for("ck_1", "ev_r", "refund", 5999, "re_1", T - 5, SECRET);
    let r = ready(svc.handle(refund, T));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(state("ck_2").as_deref(), Some("pending"), "not approved");
    assert_eq!(state("ck_1").as_deref(), Some("approved"), "not reversed");
    assert_eq!(db.count("from payment_events"), 0, "nothing recorded");
    assert_eq!(db.count("from webhook_events"), 0, "no id noted");
    // a cash checkout, the operator's activation: approved and booked
    let cash = provider_event_for(
        "ck_cash",
        "cash-ck_cash",
        "paid",
        5999,
        crate::cash::METHOD,
        T - 5,
        SECRET,
    );
    let r = ready(svc.handle(cash, T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(state("ck_cash").as_deref(), Some("approved"));
    assert_eq!(db.count("from payment_events where kind = 'paid'"), 1);
    // the development server: the fake provider's event approves the card checkout as before
    svc.cfg.lock().unwrap().dev = true;
    let paid = provider_event_for("ck_2", "ev_p", "paid", 5999, "pi_1", T - 5, SECRET);
    let r = ready(svc.handle(paid, T + 60));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(state("ck_2").as_deref(), Some("approved"));
}

/// TESTREVIEW27 (money.rs:246): part refunds leave a checkout paid until together they reach its
/// amount; then it is reversed, and its payer mints no more months. Before, each refund was
/// compared alone, and two parts that made the whole left it approved.
#[test]
fn two_part_refunds_that_reach_the_whole_reverse_the_checkout() {
    let (svc, db) = approved_checkout();
    let r = ready(svc.handle(
        provider_event("ev_a", "refund", 1000, "re_1", T - 5, SECRET),
        T,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status(&db).as_deref(),
        Some("approved"),
        "a part leaves it paid"
    );
    let r = ready(svc.handle(
        provider_event("ev_b", "refund", 4999, "re_2", T - 5, SECRET),
        T,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        status(&db).as_deref(),
        Some("reversed"),
        "the parts together are the whole"
    );
}

/// ARCH27 K2-22: two reversals of one payer at once - the second is recorded while the first
/// decided it was the first - are never both the first: the count each decided by is checked
/// when it commits, so the second stops the mandate. Before, both counted as the first and the
/// mandate was never stopped.
#[test]
fn k2_22_two_reversals_at_once_stop_the_mandate() {
    let (svc, db) = approved_checkout();
    db.exec("update checkouts set mandate_ref = 'MD1' where id = 'ck_1'");
    // another reversal on the mandate commits between this one's count and its write
    db.interleave(
        "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action)",
        &format!(
            "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref) values({T}, 'ck_1', 'chargeback', 5999, 'du_1')"
        ),
    );
    let r = ready(svc.handle(
        provider_event("ev_ret", "sepa_return", 5999, "rt_1", T - 5, SECRET),
        T,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let stopped = db.column("select action from payment_events where kind = 'sepa_return'");
    assert_eq!(
        stopped[0].as_deref(),
        Some(crate::payments::STOP_MANDATE),
        "the second reversal stops the mandate"
    );
}

/// TESTREVIEW27 (redeem_tests.rs:277): a voucher that was voided, or redeemed already, adds no
/// days and is not spent again.
#[test]
fn a_voided_or_spent_voucher_adds_no_days() {
    for column in ["voided", "redeemed"] {
        let (svc, db) = sqlite_service();
        let paid = T + 30 * DAY;
        seed_drive(&db, "active", paid, T);
        let code = voucher(&db);
        db.exec(&format!("update vouchers set {column} = 1"));
        let r = ready(svc.handle(redeem_on_drive(&code), T));
        assert_eq!(r.status, 400, "{column}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "voucher_invalid", "{column}");
        assert_eq!(period(&db), paid, "{column}: no days added");
        assert_eq!(db.count("from idempotent_answers"), 0, "{column}");
    }
}

/// The statement `archive::add_period` was before WO-1: the database added the period to the row
/// as it stood. It stays here as the ORACLE of the arithmetic that moved into Rust (the drive's row
/// is MAC'd now, so the sum is made on the row as read and written with a compare-and-set).
const ADD_PERIOD_SQL: &str = "update drives set period_until = case when status in ('archived', 'restore_pending') then coalesce(period_until, 0) else max(coalesce(period_until, 0), ?) end + ?, status = case when status in ('archived', 'restore_pending') then status else 'active' end where id = ?";

/// TESTREVIEW27 (archive_tests.rs:762, redeem_tests.rs:91), WO-1: the period arithmetic as the
/// database ran it ([`ADD_PERIOD_SQL`]) and as Rust makes it now, on every kind of drive. A locked
/// drive's month counts from its old period end and it stays locked; a lapsed one counts from
/// tomorrow and opens; a paid one adds to its period; none yet counts from tomorrow. A guarded
/// step that changed nothing writes no log line.
#[test]
fn the_period_is_added_in_rust_as_the_database_added_it() {
    let tomorrow = T + DAY;
    let month = 30 * DAY;
    for (status, was, want, after) in [
        (
            "archived",
            Some(T - 120 * DAY),
            T - 120 * DAY + month,
            "archived",
        ),
        (
            "restore_pending",
            Some(T - 100 * DAY),
            T - 100 * DAY + month,
            "restore_pending",
        ),
        ("archived", None, month, "archived"),
        ("read_only", Some(T - 20 * DAY), tomorrow + month, "active"),
        ("active", Some(T + 10 * DAY), T + 10 * DAY + month, "active"),
        ("active", None, tomorrow + month, "active"),
        ("pool", Some(T - 20 * DAY), tomorrow + month, "active"),
    ] {
        // the database's way, the oracle
        let (svc, db) = sqlite_service();
        seed_drive(&db, status, was.unwrap_or(0), T);
        if was.is_none() {
            db.exec("update drives set period_until = null where id = 'd_x'");
        }
        ready(
            svc.db
                .execute(ADD_PERIOD_SQL, azlin_proto::args![tomorrow, month, "d_x"]),
        )
        .unwrap();
        assert_eq!(period(&db), want, "{status} {was:?}: the oracle");
        let by_sql = db.column("select status from drives where id = 'd_x'");
        assert_eq!(by_sql[0].as_deref(), Some(after), "{status}: the oracle");
        // Rust's way
        let mut f = seeded(status, 0);
        f.period_until = was.map(azlin_proto::units::UnixSecs::new);
        crate::archive::add_period(&mut f, tomorrow, azlin_proto::units::Days::new(30).secs());
        assert_eq!(
            f.period_until.map(|p| p.get()),
            Some(want),
            "{status} {was:?}: the period"
        );
        assert_eq!(f.status, after, "{status} {was:?}: the status");
    }
    // a step guarded by a period that moved changes nothing, and logs nothing
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T - 20 * DAY, T);
    let tx = [
        azlin_proto::hrana::Stmt::new(
            "update drives set status = 'read_only' where id = ? and status = 'active' and period_until = ?",
            azlin_proto::args!["d_x", T - 21 * DAY],
        ),
        crate::archive::logged_if_changed("d_x", T, "read_only", "a stale step"),
    ];
    ready(svc.db.transaction(&tx)).unwrap();
    assert_eq!(
        db.count("from lockdown_log"),
        0,
        "no log line for a step not taken"
    );
}

/// TESTREVIEW27 (azctl cash_tests.rs:142): a cash activation run again - its first answer lost,
/// each run naming an event id of its own - books the cash once: the approval holds only while
/// the checkout still waits for it.
#[test]
fn a_retried_cash_activation_credits_the_checkout_once() {
    let (svc, db) = sqlite_service();
    svc.cfg.lock().unwrap().webhook_secret = Some(SECRET.into());
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency) values('ck_1', '1TB', '{}', 12, 1188, 'DE', 190, '{}', {}, 'EUR')",
        crate::cash::METHOD,
        crate::cash::AWAITING,
        T - DAY
    ));
    for run in ["n1", "n2"] {
        let id = format!("cash-ck_1-{run}");
        let r = ready(svc.handle(
            provider_event(&id, "paid", 1188, crate::cash::METHOD, T - 5, SECRET),
            T,
        ));
        assert_eq!(r.status, 200, "{run}: {}", body_of(&r));
    }
    assert_eq!(status(&db).as_deref(), Some("approved"));
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "booked once"
    );
}

/// K2-17, the dev provider's webhook (`/v1/webhook/provider`, its own copy of the dedupe), on
/// Turso's SQL (TESTREVIEW27 cash_tests.rs:328: moved from the script, whose memory of event ids
/// kept only the note after the apply): a `paid` event whose approval failed is booked at the
/// retry, and once - its note went with the failed transaction - and the next delivery is a
/// duplicate. Before (the id noted before the apply), every retry was a "duplicate" and the
/// money was never booked.
#[test]
fn k2_17_the_dev_provider_s_paid_event_whose_booking_failed_is_booked_once_at_its_retry() {
    let (svc, db) = sqlite_service();
    svc.cfg.lock().unwrap().webhook_secret = Some(SECRET.into());
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency) values('ck_1', '1TB', '{}', 12, 1188, 'DE', 190, '{}', {}, 'EUR')",
        crate::cash::METHOD,
        crate::cash::AWAITING,
        T - DAY
    ));
    db.fail_once("update checkouts set status = 'approved'");
    let deliver = |at: i64| {
        let event = provider_event(
            "cash-ck_1",
            "paid",
            1188,
            crate::cash::METHOD,
            T - 5,
            SECRET,
        );
        ready(svc.handle(event, at))
    };
    let r = deliver(T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert_eq!(status(&db).as_deref(), Some(crate::cash::AWAITING));
    assert_eq!(db.count("from payment_events"), 0, "nothing booked");
    assert_eq!(db.count("from webhook_events"), 0, "no note");
    let r = deliver(T + 60);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_ne!(body_of(&r)["duplicate"], true, "{}", body_of(&r));
    assert_eq!(status(&db).as_deref(), Some("approved"));
    assert_eq!(db.count("from payment_events where kind = 'paid'"), 1);
    let r = deliver(T + 120);
    assert_eq!(body_of(&r)["duplicate"], true, "{}", body_of(&r));
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "booked once"
    );
}

/// TESTREVIEW27 (guards_sqlite_tests.rs:391): two cash activations of one checkout at once -
/// the other's approval and its paid row commit between this one's read of the checkout
/// (awaiting cash) and its own approval. The approval guarded on the status changes no row and
/// books nothing: one paid row. Before the guard (a read from before), both approved and booked.
#[test]
fn two_cash_activations_at_once_book_once() {
    let (svc, db) = sqlite_service();
    svc.cfg.lock().unwrap().webhook_secret = Some(SECRET.into());
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency) values('ck_1', '1TB', '{}', 12, 1188, 'DE', 190, '{}', {}, 'EUR')",
        crate::cash::METHOD,
        crate::cash::AWAITING,
        T - DAY
    ));
    db.interleave(
        "update checkouts set status = 'approved'",
        &format!(
            "update checkouts set status = 'approved', approved_at = {T} where id = 'ck_1'; insert into payment_events(at, checkout_id, kind, amount_cents) values({T}, 'ck_1', 'paid', 1188);"
        ),
    );
    let r = ready(svc.handle(
        provider_event(
            "cash-ck_1-n2",
            "paid",
            1188,
            crate::cash::METHOD,
            T - 5,
            SECRET,
        ),
        T,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    db.assert_spent();
    let tried = db
        .sent
        .lock()
        .unwrap()
        .iter()
        .any(|s| s.starts_with("update checkouts set status = 'approved'"));
    assert!(tried, "this one's approval reached its guarded write");
    assert_eq!(status(&db).as_deref(), Some("approved"));
    assert_eq!(
        db.count("from payment_events where kind = 'paid'"),
        1,
        "booked once, by the other"
    );
}

/// TESTREVIEW27 (unpaid_tests.rs:121, ARCH27 K2-18): the tick finds a read-only drive whose
/// bucket missed its unpaid hold; the drive is paid (active, a new period) between the tick's
/// query and the bucket's write. The hold is written only while the drive is still unpaid: the
/// paid drive's bucket stays writable. Before, the bucket was frozen from the stale read, and no
/// later tick selected the active drive again. The control, still unpaid, takes the hold.
#[test]
fn a_read_only_drive_paid_while_the_tick_ran_keeps_its_bucket_writable() {
    let lapsed = T - 20 * DAY;
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", lapsed, T);
    db.interleave(
        "update buckets set",
        &signed_drive_sql(&seeded("active", T + 30 * DAY), 1),
    );
    ready(crate::drives::read_only_lapsed(&svc, T)).expect("the tick");
    assert_eq!(
        bucket_state(&db).0,
        "0",
        "the paid drive's bucket stays writable"
    );
    let now = db.column("select status from drives where id = 'd_x'");
    assert_eq!(now[0].as_deref(), Some("active"));
    // the control: still unpaid, its bucket takes the hold
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", lapsed, T);
    ready(crate::drives::read_only_lapsed(&svc, T)).expect("the tick");
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("unpaid".to_string()))
    );
}

/// RF5 (ARCH27 K2 PATTERN, the Worker tick): one tick at a time across the token server's
/// isolates. While another isolate holds the tick's lease, a tick does nothing - here the account
/// policy's step to read-only waits - and once that lease is given back the next tick takes it.
#[test]
fn a_tick_while_another_isolate_ticks_does_nothing() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T - 20 * DAY, T);
    // the lease runs for five minutes more by the database's own clock (REVIEW28 P1-4)
    let now = azlin_proto::control::DB_NOW_SQL;
    db.exec(&format!(
        "insert into leases(name, holder, until, taken_at) values('token-tick', 'another isolate', {now} + 300, {now})"
    ));
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    let status = || db.column("select status from drives where id = 'd_x'")[0].clone();
    assert_eq!(
        status().as_deref(),
        Some("active"),
        "the other isolate's turn"
    );
    assert_eq!(db.count("from leases where holder = 'another isolate'"), 1);
    db.exec("delete from leases where name = 'token-tick'");
    ready(svc.tick(T + 60, &crate::SchedulerToken::scheduler()));
    assert_eq!(
        status().as_deref(),
        Some("read_only"),
        "this tick took its turn"
    );
    assert_eq!(db.count("from leases"), 0, "and gave the lease back");
}

/// X-DELTA-OPS-CMD-29, the control of the skipped turn: a database that has no leases table (schema
/// apply has not reached it) is the one case that ticks unguarded, as before - the account
/// policy's step to read-only runs - and it is said in the log. A tick that cannot ask at all
/// skips its turn (control_tests).
#[test]
fn x_delta_ops_cmd_29_a_tick_on_a_database_without_the_leases_table_runs_unguarded() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T - 20 * DAY, T);
    db.exec("drop table leases");
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    let status = db.column("select status from drives where id = 'd_x'")[0].clone();
    assert_eq!(
        status.as_deref(),
        Some("read_only"),
        "no leases table: the tick ran"
    );
}

/// TESTREVIEW27 (guards_sqlite_tests.rs:420): an isolate that died holding the tick's lease
/// holds it only until the lease's end: the next tick after that takes it over and does its
/// work - here the account policy's step to read-only - and gives it back. The end is the
/// database's clock's (REVIEW28 P1-4): planted as a dead isolate leaves it.
#[test]
fn a_tick_takes_over_the_lease_of_an_isolate_that_died_holding_it() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T - 20 * DAY, T);
    let now = azlin_proto::control::DB_NOW_SQL;
    db.exec(&format!(
        "insert into leases(name, holder, until, taken_at) values('token-tick', 'a dead isolate', {now} + 300, {now})"
    ));
    let status = || db.column("select status from drives where id = 'd_x'")[0].clone();
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    assert_eq!(status().as_deref(), Some("active"), "its lease still runs");
    assert_eq!(db.count("from leases where holder = 'a dead isolate'"), 1);
    db.exec(&format!(
        "update leases set until = {now} - 1 where name = 'token-tick'"
    ));
    ready(svc.tick(T + 60, &crate::SchedulerToken::scheduler()));
    assert_eq!(
        status().as_deref(),
        Some("read_only"),
        "the lease over, this tick took it and its turn"
    );
    assert_eq!(db.count("from leases"), 0, "and gave the lease back");
}

// ---- a period token, and a voucher at sign-up, on Turso's SQL --------------------------------

/// One issuer key for the tests here (an RSA key is slow to make).
fn issuer() -> &'static crate::blind::Issuer {
    static ISSUER: std::sync::OnceLock<crate::blind::Issuer> = std::sync::OnceLock::new();
    ISSUER.get_or_init(|| crate::blind::Issuer::generate_dev().expect("an issuer key"))
}

/// A 100GB/2026 period token as AzDrive presents it (the redeem body), its issuer's key in
/// `issuer_keys`.
pub(crate) fn period_token(db: &Sqlite) -> serde_json::Value {
    let pem = issuer().public_pem().expect("a pem");
    db.exec(&format!(
        "insert or ignore into issuer_keys(tier, year, pubkey_pem) values('100GB', 2026, '{pem}')"
    ));
    let (tok, blinded) = crate::blind::client_blind(&pem, "100GB", 2026).expect("blinded");
    let raw = azlin_proto::b64_decode(&blinded).expect("base64");
    let blind_sig = issuer().sk.blind_sign(&raw).expect("signed");
    let (sig, randomizer) =
        crate::blind::client_finalize(&pem, "100GB", 2026, &tok, &azlin_proto::b64(&blind_sig))
            .expect("finalized");
    json!({"tier": "100GB", "year": 2026, "nonce": tok.nonce_hex, "signature": sig,
           "randomizer": randomizer})
}

/// TESTREVIEW27 (guards_sqlite_tests.rs:98, redeem_tests.rs:64): a period token redeemed on a
/// drive read-only for being unpaid makes it writable: active again, its month counted from
/// tomorrow, its bucket's unpaid hold lifted. Before, only a voucher was shown to do it.
#[test]
fn a_period_token_on_an_unpaid_read_only_drive_makes_it_writable() {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", T - 20 * DAY, T);
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Unpaid));
    assert_eq!(bucket_state(&db).0, "1");
    let body = period_token(&db).to_string();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/redeem", &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let tomorrow = azlin_proto::time::day_start(T) + DAY;
    assert_eq!(period(&db), tomorrow + 30 * DAY, "a month from tomorrow");
    let status = db.column("select status from drives where id = 'd_x'");
    assert_eq!(status[0].as_deref(), Some("active"));
    assert_eq!(bucket_state(&db).0, "0", "writable again");
    assert_eq!(db.count("from period_tokens"), 1, "the token spent");
}

/// TESTREVIEW27 (races_sqlite_tests.rs:194): the heal path ARCH27 K3-3 relies on, run - a redeem
/// retried after its reopen failed. A proven locked drive (its files still on the servers), one
/// month short of its three months, redeems a period token: the token is spent with its month,
/// and the reopen's bucket write fails (503). The app's retry of the same token is answered from
/// the spent token and runs the restore again: 200, the drive active, its bucket writable, its
/// archive row restored, the token spent once. Before, the next try was the test calling
/// `archive::reopen` itself.
#[test]
fn a_redeem_retried_after_its_reopen_failed_opens_the_drive() {
    let locked_at = T - 10 * DAY;
    let through = azlin_contract::pay_through(locked_at);
    let (svc, db) = sqlite_service();
    seed_drive(&db, "archived", through - 30 * DAY, T);
    db.exec(&format!(
        "insert into drive_archives(drive, bucket, locked_at, period_until, state, proof_at, proof_key) values('d_x', 'd-x', {locked_at}, {}, 'locked', {}, 'recovery_key:rk_kit')",
        through - 30 * DAY,
        T - DAY
    ));
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Archived));
    let body = period_token(&db).to_string();
    let redeem = || ready(svc.handle(call("POST", "/v1/drives/d_x/redeem", &body), T));
    let archive =
        |db: &Sqlite| db.column("select state from drive_archives where drive = 'd_x'")[0].clone();
    db.fail_once("update buckets set");
    let r = redeem();
    assert!(
        r.status >= 500,
        "the reopen's bucket write failed: {}",
        body_of(&r)
    );
    db.assert_spent();
    assert_eq!(
        period(&db),
        through,
        "the month went in with the spent token"
    );
    assert_eq!(db.count("from period_tokens"), 1);
    assert_eq!(
        drive_status(&db).as_deref(),
        Some("archived"),
        "still locked"
    );
    assert_eq!(bucket_state(&db).0, "1");
    // the app's retry of the same token
    let r = redeem();
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(drive_status(&db).as_deref(), Some("active"), "open");
    assert_eq!(bucket_state(&db).0, "0", "its bucket writable");
    assert_eq!(archive(&db).as_deref(), Some("restored"));
    assert_eq!(db.count("from period_tokens"), 1, "the token spent once");
}

/// Pool drive `d_x` of 100GB in slot `p_1`, made today: what a voucher's sign-up hands out.
fn pool_drive(db: &Sqlite) -> i64 {
    let day = T.div_euclid(DAY);
    let made = crate::pool::pool_period_until(day);
    seed_drive(db, "active", made, T);
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let key = crate::pool::pool_key(&master);
    let sealed = crate::pool::seal_slot(&key, "p_1", "d_x", crate::sqlite_db::TOKEN);
    db.exec(&format!(
        "insert into drive_pool(rowid, slot, tier, gen, sealed, day) values(1, 'p_1', '100GB', 0, '{sealed}', {day})"
    ));
    made
}

/// The decided ladder sold in zloty (every tier at 4.35 times its euro price), its 100GB tier
/// also priced in euros at `eur_month` a month when given.
fn zloty_ladder(eur_month: Option<i64>) -> azlin_proto::prices::Ladder {
    let mut l = crate::price_tests::decided(1, 0);
    l.currency = "PLN".into();
    for t in l.tiers.iter_mut() {
        let eur = t.prices.get("EUR").cloned();
        t.prices.clear();
        if let Some(p) = eur {
            t.prices.insert(
                "PLN".into(),
                azlin_proto::prices::TierPrice {
                    month_cents: p.month_cents * 435 / 100,
                    year_cents: p.year_cents * 435 / 100,
                },
            );
        }
    }
    match eur_month {
        Some(m) => crate::price_tests::with_price(l, "100GB", m, m * 10),
        None => l,
    }
}

/// A voucher of `months` or of `value_cents` (euros) for the 100GB tier, redeemed for a new drive.
fn signup_voucher(
    svc: &crate::Service<Sqlite>,
    db: &Sqlite,
    months: i64,
    value_cents: i64,
) -> crate::Response {
    let code = azlin_proto::voucher::generate();
    let n = azlin_proto::voucher::normalize(&code).expect("a code");
    db.exec(&format!(
        "insert into vouchers(code_hash, tier, months, value_cents, channel) values('{}', '100GB', {months}, {value_cents}, 'site')",
        azlin_proto::voucher::hash(&n)
    ));
    let body = json!({ "code": code }).to_string();
    ready(svc.handle(crate::tests::post("/v1/vouchers/redeem", &body), T))
}

/// TESTREVIEW27 (price_tests.rs:746, payments.rs:1879): an amount voucher at sign-up on a ladder
/// sold in zloty buys its worth in the tier's euro price - EUR 10 at EUR 1.49 a month is 201
/// days, not the 46 a zloty price would give - and on a ladder with no euro price it buys nothing:
/// refused, unspent, the pool's drive left in the pool.
#[test]
fn an_amount_voucher_at_signup_on_a_zloty_ladder_buys_its_euro_worth() {
    let (svc, db) = crate::sqlite_db::priced_sqlite(&[(zloty_ladder(Some(149)), true)]);
    let made = pool_drive(&db);
    let r = signup_voucher(&svc, &db, 0, 1000);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(body_of(&r)["drive"]["id"], "d_x", "the pool's drive");
    assert_eq!(period(&db), made + 201 * DAY, "1000 x 30 / 149 days");
    assert_eq!(db.count("from vouchers where redeemed = 1"), 1);
    // zloty only: no euro price to read the voucher's euros against
    let (svc, db) = crate::sqlite_db::priced_sqlite(&[(zloty_ladder(None), true)]);
    pool_drive(&db);
    let r = signup_voucher(&svc, &db, 0, 1000);
    assert_eq!(r.status, 400, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "bad_tier");
    assert_eq!(db.count("from vouchers where redeemed = 1"), 0, "unspent");
    assert_eq!(
        db.count("from drive_pool"),
        1,
        "the drive stays in the pool"
    );
}

/// TESTREVIEW27 (price_tests.rs:746): a voucher of whole months at sign-up needs no price - on a
/// ladder with no euro price it still gives its month.
#[test]
fn a_month_voucher_at_signup_needs_no_price() {
    let (svc, db) = crate::sqlite_db::priced_sqlite(&[(zloty_ladder(None), true)]);
    let made = pool_drive(&db);
    let r = signup_voucher(&svc, &db, 1, 0);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(period(&db), made + 30 * DAY, "its month");
    assert_eq!(db.count("from vouchers where redeemed = 1"), 1);
    assert_eq!(
        db.count("from drive_pool"),
        0,
        "the pool's drive handed out"
    );
}

// ---- the policy's tick on Turso's SQL (moved from the script of unpaid_tests and expiry_tests) --

fn drive_status(db: &Sqlite) -> Option<String> {
    db.column("select status from drives where id = 'd_x'")[0].clone()
}

/// The tick found an active drive unpaid past its grace, and a payment landed before its step to
/// read-only: the step is guarded by the period the tick read, so the paid drive stays active, its
/// bucket writable, and nothing is logged. The script answered the guarded update with no row
/// (unpaid_tests.rs); here the database runs the guard. The control, still unpaid, turns
/// read-only with its bucket's unpaid hold and one log line.
#[test]
fn a_drive_paid_while_the_tick_ran_stays_writable() {
    let lapsed = T - 20 * DAY;
    let paid = T + 30 * DAY;
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", lapsed, T);
    db.interleave(
        "update drives set tier = ?",
        &signed_drive_sql(&seeded("active", paid), 1),
    );
    ready(crate::drives::read_only_lapsed(&svc, T)).expect("the tick");
    assert_eq!(period(&db), paid, "the payment landed meanwhile");
    assert_eq!(drive_status(&db).as_deref(), Some("active"));
    assert_eq!(bucket_state(&db).0, "0", "its bucket stays writable");
    assert_eq!(
        db.count("from lockdown_log where drive = 'd_x'"),
        0,
        "nothing logged"
    );
    // the control: still unpaid at the step
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", lapsed, T);
    ready(crate::drives::read_only_lapsed(&svc, T)).expect("the tick");
    ready(crate::drives::read_only_lapsed(&svc, T + 60)).expect("a second tick");
    assert_eq!(drive_status(&db).as_deref(), Some("read_only"));
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("unpaid".to_string()))
    );
    assert_eq!(
        db.count("from lockdown_log where drive = 'd_x' and action = 'read_only'"),
        1,
        "logged once over two ticks"
    );
}

/// A drive unpaid past its read-only time is locked once by two ticks: the drive archived, one
/// row in the archive's index locked at the end of its read-only time (no date promised), its
/// bucket read-only for the archive and not deleted, one log line, nothing revoked. The script
/// (expiry_tests.rs) checked the statements' words; here their effect.
#[test]
fn a_drive_unpaid_past_its_read_only_time_is_locked_once_and_nothing_is_deleted() {
    let lapsed = T - 105 * DAY;
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", lapsed, T);
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Unpaid));
    ready(crate::archive::lock_lapsed(&svc, T)).expect("the tick");
    ready(crate::archive::lock_lapsed(&svc, T + 60)).expect("a second tick");
    assert_eq!(drive_status(&db).as_deref(), Some("archived"));
    let locked_at = lapsed + 104 * DAY;
    assert_eq!(
        db.column("select locked_at || ' ' || state || ' ' || coalesce(keep_until, 'none') from drive_archives where drive = 'd_x'"),
        vec![Some(format!("{locked_at} locked none"))],
        "one row in the archive's index, no date promised"
    );
    assert_eq!(
        bucket_state(&db),
        ("1".to_string(), Some("archived".to_string()))
    );
    assert_eq!(
        db.column("select deleted_at from buckets where name = 'd-x'"),
        vec![None],
        "nothing deleted"
    );
    assert_eq!(
        db.count("from drives where id = 'd_x' and deleted_at is null"),
        1
    );
    let logged =
        db.column("select detail from lockdown_log where drive = 'd_x' and action = 'archived'");
    assert_eq!(logged.len(), 1, "logged once: {logged:?}");
    let detail = logged[0].clone().unwrap_or_default();
    assert!(detail.contains("one offline copy"), "{detail}");
    assert!(
        !detail.contains("kept until"),
        "no time is promised: {detail}"
    );
    assert_eq!(db.count("from revocations"), 0, "no credential is revoked");
    // a day before the end of its read-only time it is not locked yet
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", T - 103 * DAY, T);
    ready(crate::archive::lock_lapsed(&svc, T)).expect("the tick");
    assert_eq!(drive_status(&db).as_deref(), Some("read_only"));
    assert_eq!(db.count("from drive_archives"), 0);
}

/// A drive paid while the lock's tick ran is not locked: the lock is guarded by the period the
/// tick read, and the archive row, the log line and the bucket's lock go only with it. The
/// script answered the guarded update with no row (expiry_tests.rs); here the database runs it.
#[test]
fn a_drive_paid_while_the_tick_ran_is_not_locked() {
    let lapsed = T - 105 * DAY;
    let paid = T + 30 * DAY;
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", lapsed, T);
    db.interleave(
        "update drives set tier = ?",
        &signed_drive_sql(&seeded("active", paid), 1),
    );
    ready(crate::archive::lock_lapsed(&svc, T)).expect("the tick");
    assert_eq!(period(&db), paid, "the payment landed meanwhile");
    assert_eq!(drive_status(&db).as_deref(), Some("active"));
    assert_eq!(db.count("from drive_archives"), 0, "no archive row");
    assert_ne!(
        bucket_state(&db).1.as_deref(),
        Some("archived"),
        "its bucket is not locked"
    );
    assert_eq!(db.count("from lockdown_log where action = 'archived'"), 0);
    // the control: still unpaid at the lock
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", lapsed, T);
    ready(crate::archive::lock_lapsed(&svc, T)).expect("the tick");
    assert_eq!(drive_status(&db).as_deref(), Some("archived"));
    assert_eq!(db.count("from drive_archives"), 1);
}

// ---- one drive that cannot be written does not hold the others back (MONEY-APPS-14) ------------

/// The status of drive `id`.
fn status_of_drive(db: &Sqlite, id: &str) -> Option<String> {
    db.column(&format!("select status from drives where id = '{id}'"))[0].clone()
}

/// `(read_only, read_only_reason)` of bucket `name`.
fn bucket_of(db: &Sqlite, name: &str) -> (String, Option<String>) {
    let ro = db.column(&format!(
        "select read_only from buckets where name = '{name}'"
    ))[0]
        .clone()
        .unwrap_or_default();
    let why = db.column(&format!(
        "select read_only_reason from buckets where name = '{name}'"
    ))[0]
        .clone();
    (ro, why)
}

/// MONEY-APPS-14, the unpaid hold (`read_only_lapsed`): the tick returned at the first drive whose
/// write failed - here the bucket row of a reason only a newer build knows, which this build
/// refuses to change - so the unpaid hold was never put on the drives behind it (the query takes a
/// hundred, in no order). The failing drive is the tick's error and is left as it was; the drive
/// behind it is read-only with its bucket's unpaid hold and its log line.
#[test]
fn x_delta_money_apps_14_one_unpaid_drive_whose_bucket_will_not_change_does_not_stop_the_hold_of_the_others(
) {
    let lapsed = T - 20 * DAY;
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", lapsed, T);
    seed_second_drive(&db, "active", lapsed, T);
    unwritable_bucket(&db, "d-x");
    let done = ready(crate::drives::read_only_lapsed(&svc, T));
    assert!(done.is_err(), "the failure is the tick's");
    assert_eq!(
        status_of_drive(&db, "d_y").as_deref(),
        Some("read_only"),
        "the drive behind the failing one is held"
    );
    assert_eq!(
        bucket_of(&db, "d-y"),
        ("1".to_string(), Some("unpaid".to_string()))
    );
    assert_eq!(
        db.count("from lockdown_log where drive = 'd_y' and action = 'read_only'"),
        1
    );
    assert_eq!(
        status_of_drive(&db, "d_x").as_deref(),
        Some("active"),
        "the failing drive is left as it was"
    );
    assert_eq!(db.count("from lockdown_log where drive = 'd_x'"), 0);
}

/// MONEY-APPS-14, the lock (`lock_lapsed`): the same loop with the same `?`. The drive whose bucket
/// would not take the lock stays as `lock_rows` left it (archived, its bucket found again by the
/// next tick); the drive behind it is locked in full.
#[test]
fn x_delta_money_apps_14_one_unpaid_drive_that_cannot_be_locked_does_not_stop_the_lock_of_the_others(
) {
    let lapsed = T - 105 * DAY;
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", lapsed, T);
    seed_second_drive(&db, "read_only", lapsed, T);
    unwritable_bucket(&db, "d-x");
    let done = ready(crate::archive::lock_lapsed(&svc, T));
    assert!(done.is_err(), "the failure is the tick's");
    assert_eq!(
        status_of_drive(&db, "d_y").as_deref(),
        Some("archived"),
        "the drive behind the failing one is locked"
    );
    assert_eq!(
        bucket_of(&db, "d-y"),
        ("1".to_string(), Some("archived".to_string())),
        "and its bucket"
    );
    assert_eq!(db.count("from drive_archives where drive = 'd_y'"), 1);
}

// ---- MONEY2-8: a paid drive does not stay read-only on its bucket ---------------------------------

/// MONEY2-8 (the old code: only the redemption's own retry lifted the bucket's unpaid hold): a
/// lapsed, read-only drive is paid with a period token. The redemption commits - the token spent,
/// the month added, the drive active - and the lift of the bucket's unpaid hold, a statement of its
/// own after that commit, fails (the bucket update answers 503; the invocation may be cut). The
/// nodes hold every key of a bucket to its read-only flag, so the customer who paid stayed
/// read-only until the app retried the same token - and if it never retried (closed, a replaced
/// computer) nothing else lifted it. The app's next refresh of its credentials now does, whichever
/// way the month was paid; a bucket that has no hold is not written again by the refresh.
#[test]
fn x_delta_money2_8_a_paid_drive_whose_unpaid_hold_was_not_lifted_gets_it_lifted_at_its_next_refresh(
) {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "read_only", T - 20 * DAY, T);
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Unpaid));
    let body = period_token(&db).to_string();
    db.fail_once("update buckets set");
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/redeem", &body), T));
    assert!(
        r.status >= 500,
        "the lift's bucket write failed: {}",
        body_of(&r)
    );
    db.assert_spent();
    let tomorrow = azlin_proto::time::day_start(T) + DAY;
    assert_eq!(period(&db), tomorrow + 30 * DAY, "setup: the month went in");
    assert_eq!(drive_status(&db).as_deref(), Some("active"), "setup: paid");
    assert_eq!(db.count("from period_tokens"), 1, "setup: the token spent");
    assert_eq!(
        bucket_state(&db).0,
        "1",
        "setup: the lift did not go in, the customer who paid is read-only"
    );
    // the app never retries the token; its refresh, an hour later
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T + 3_600));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        bucket_state(&db).0,
        "0",
        "a drive that paid stayed read-only on its bucket"
    );
    // a refresh of a bucket that has no hold writes nothing: no new signed version each time
    let version = db.column("select version from buckets where name = 'd-x'");
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T + 7_200));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        db.column("select version from buckets where name = 'd-x'"),
        version
    );
    // and an operator's freeze on the same bucket is not the unpaid hold: it stays
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 20 * DAY, T);
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Operator));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(bucket_state(&db).0, "1", "the operator's hold holds on");
}
