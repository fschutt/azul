//! The token server's guards in the SQL itself, run by a real SQLite with control.sql
//! (`tests/sqlite_db.rs`, TESTREVIEW27): an event of a provider that comes twice, two reversals and
//! two activations at once, two ticks at once - each with the other writer interleaved where the
//! race is, not scripted as the answer the guard would give.

use serde_json::json;

use crate::asks::{body_of, T};
use crate::sqlite_db::{sqlite_service, Sqlite};
use crate::tests::{post, ready};

const DAY: i64 = 86_400;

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
/// Whoever held the signing secret could approve any checkout for free (its months, and a sale booked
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

/// An order that nobody paid, so old that the next tick forgets it.
fn forgotten_by_a_tick(db: &Sqlite) {
    let old = T - crate::kept::UNPAID_CHECKOUTS_SECS.to_i64() - 1;
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at) values('ck_old', '1TB', 'card', 1, 499, 'pending', {old})"
    ));
}

/// RF5 (ARCH27 K2 PATTERN, the Worker tick): one tick at a time across the token server's
/// isolates. While another isolate holds the tick's lease, a tick does nothing - here an order that
/// nobody paid stays - and once that lease is given back the next tick takes it.
#[test]
fn a_tick_while_another_isolate_ticks_does_nothing() {
    let (svc, db) = sqlite_service();
    forgotten_by_a_tick(&db);
    // the lease runs for five minutes more by the database's own clock (REVIEW28 P1-4)
    let now = azlin_proto::control::DB_NOW_SQL;
    db.exec(&format!(
        "insert into leases(name, holder, until, taken_at) values('token-tick', 'another isolate', {now} + 300, {now})"
    ));
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    let orders = || db.count("from checkouts");
    assert_eq!(orders(), 1, "the other isolate's turn");
    assert_eq!(db.count("from leases where holder = 'another isolate'"), 1);
    db.exec("delete from leases where name = 'token-tick'");
    ready(svc.tick(T + 60, &crate::SchedulerToken::scheduler()));
    assert_eq!(orders(), 0, "this tick took its turn");
    assert_eq!(db.count("from leases"), 0, "and gave the lease back");
}

/// X-DELTA-OPS-CMD-29, the control of the skipped turn: a database that has no leases table (schema
/// apply has not reached it) is the one case that ticks unguarded, as before, and it is said in the log. A tick that cannot ask at all
/// skips its turn (control_tests).
#[test]
fn x_delta_ops_cmd_29_a_tick_on_a_database_without_the_leases_table_runs_unguarded() {
    let (svc, db) = sqlite_service();
    forgotten_by_a_tick(&db);
    db.exec("drop table leases");
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    assert_eq!(
        db.count("from checkouts"),
        0,
        "no leases table: the tick ran"
    );
}

/// TESTREVIEW27 (guards_sqlite_tests.rs:420): an isolate that died holding the tick's lease
/// holds it only until the lease's end: the next tick after that takes it over and does its
/// work - here it forgets an order that nobody paid - and gives it back. The end is the
/// database's clock's (REVIEW28 P1-4): planted as a dead isolate leaves it.
#[test]
fn a_tick_takes_over_the_lease_of_an_isolate_that_died_holding_it() {
    let (svc, db) = sqlite_service();
    forgotten_by_a_tick(&db);
    let now = azlin_proto::control::DB_NOW_SQL;
    db.exec(&format!(
        "insert into leases(name, holder, until, taken_at) values('token-tick', 'a dead isolate', {now} + 300, {now})"
    ));
    let orders = || db.count("from checkouts");
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    assert_eq!(orders(), 1, "its lease still runs");
    assert_eq!(db.count("from leases where holder = 'a dead isolate'"), 1);
    db.exec(&format!(
        "update leases set until = {now} - 1 where name = 'token-tick'"
    ));
    ready(svc.tick(T + 60, &crate::SchedulerToken::scheduler()));
    assert_eq!(
        orders(),
        0,
        "the lease over, this tick took it and its turn"
    );
    assert_eq!(db.count("from leases"), 0, "and gave the lease back");
}

// ---- a period token ---------------------------------------------------------------------------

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

/// REVIEW28 X-AR1-13: a declined dev payment's status and the event that says why are one write.
/// The status went first: a failing event left a declined checkout with no word why.
#[test]
fn x_ar1_13_a_declined_dev_payment_and_its_event_are_one_write() {
    let (svc, db) = sqlite_service();
    svc.cfg.lock().unwrap().dev = true;
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency) values('ck_p', '1TB', 'card', 12, 5999, 'DE', 190, 'pending', {}, 'EUR')",
        T - 60
    ));
    let pay = || {
        let body = json!({"card_number": "4000 0000 0000 0002"}).to_string();
        post("/v1/checkout/ck_p/pay", &body)
    };
    let status =
        |db: &Sqlite| db.column("select status from checkouts where id = 'ck_p'")[0].clone();
    db.fail_once("insert into payment_events");
    let r = ready(svc.handle(pay(), T));
    assert!(r.status >= 500, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(
        status(&db),
        Some("pending".into()),
        "not declined without its event"
    );
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_p'"),
        0
    );
    // the control: both
    let r = ready(svc.handle(pay(), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status(&db), Some("declined".into()));
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_p' and kind = 'declined'"),
        1
    );
}
