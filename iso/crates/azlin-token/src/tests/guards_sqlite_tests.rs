//! The token server's guards in the SQL itself, run by a real SQLite with control.sql
//! (`tests/sqlite_db.rs`, TESTREVIEW27): a voucher spent once, a payment landing between a read
//! and its write, the read-only holds of a bucket - each with the other writer interleaved where
//! the race is, not scripted as the answer the guard would give.

use serde_json::json;

use crate::drives::pending_tests::{body_of, call, T};
use crate::sqlite_db::{change_bucket, seed_drive, sqlite_service, Sqlite};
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
    db.interleave(
        "update drives set status = 'read_only'",
        &format!("update drives set period_until = {paid} where id = 'd_x'"),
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
    let body = json!({
        "event": event, "event_id": id, "created_at": at, "checkout_id": "ck_1",
        "amount_cents": amount, "provider_ref": provider_ref,
    })
    .to_string();
    let sig = crate::payments::webhook_signature(secret, body.as_bytes());
    crate::Request {
        headers: vec![(crate::payments::SIGNATURE_HEADER.into(), sig)],
        ..crate::tests::post("/v1/webhook/provider", &body)
    }
}

/// A server whose provider webhook takes [`SECRET`], with checkout `ck_1` approved: 59.99 EUR.
fn approved_checkout() -> (crate::Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    svc.cfg.lock().unwrap().webhook_secret = Some(SECRET.into());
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

/// TESTREVIEW27 (archive_tests.rs:762, redeem_tests.rs:91): the period arithmetic as the
/// database runs it. A locked drive's month counts from its old period end and it stays locked;
/// a lapsed one counts from tomorrow and opens; a paid one adds to its period. A guarded step
/// that changed nothing writes no log line.
#[test]
fn the_period_is_added_by_the_database_as_each_drive_stands() {
    let tomorrow = T + DAY;
    let month = 30 * DAY;
    for (status, was, want, after) in [
        ("archived", T - 120 * DAY, T - 120 * DAY + month, "archived"),
        ("read_only", T - 20 * DAY, tomorrow + month, "active"),
        ("active", T + 10 * DAY, T + 10 * DAY + month, "active"),
    ] {
        let (svc, db) = sqlite_service();
        seed_drive(&db, status, was, T);
        let add = crate::archive::add_period("d_x", tomorrow, month);
        ready(svc.db.execute(&add.sql, add.args)).unwrap();
        assert_eq!(period(&db), want, "{status}");
        let now = db.column("select status from drives where id = 'd_x'");
        assert_eq!(now[0].as_deref(), Some(after), "{status}");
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
        let event = provider_event("cash-ck_1", "paid", 1188, crate::cash::METHOD, T - 5, SECRET);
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
    assert_eq!(db.count("from payment_events where kind = 'paid'"), 1, "booked once");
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
        provider_event("cash-ck_1-n2", "paid", 1188, crate::cash::METHOD, T - 5, SECRET),
        T,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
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
        &format!(
            "update drives set status = 'active', period_until = {} where id = 'd_x'",
            T + 30 * DAY
        ),
    );
    ready(crate::drives::read_only_lapsed(&svc, T)).expect("the tick");
    assert_eq!(bucket_state(&db).0, "0", "the paid drive's bucket stays writable");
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
    db.exec(&format!(
        "insert into leases(name, holder, until, taken_at) values('token-tick', 'another isolate', {}, {T})",
        T + 300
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
