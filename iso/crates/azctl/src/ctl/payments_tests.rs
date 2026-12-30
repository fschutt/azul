//! `azctl payments`' pure parts: where a provider's payment is shown, in memory.

use super::*;

#[test]
fn a_stripe_or_gocardless_payment_links_to_the_dashboard_of_the_environment_s_mode() {
    let objects = vec!["cs_test_a".to_string(), "pi_123".to_string()];
    assert_eq!(
        dashboard_url("trial", "stripe", None, &objects).as_deref(),
        Some("https://dashboard.stripe.com/test/payments/pi_123")
    );
    assert_eq!(
        dashboard_url("live", "stripe", None, &objects).as_deref(),
        Some("https://dashboard.stripe.com/payments/pi_123")
    );
    // a month of a plan names its own payment
    let gc = vec!["BRQ1".to_string(), "PM1".to_string()];
    assert_eq!(
        dashboard_url("trial", "gocardless", Some("PM2"), &gc).as_deref(),
        Some("https://manage-sandbox.gocardless.com/payments/PM2")
    );
    assert_eq!(
        dashboard_url("live", "gocardless", None, &gc).as_deref(),
        Some("https://manage.gocardless.com/payments/PM1")
    );
}

/// `payments refund` asks the provider with the token server's own settings: an EBANX account
/// moved to signed requests refunds with the JWS key and its id from the secrets repo, not with
/// the integration key in the body the account no longer takes.
#[test]
fn a_refund_signs_with_the_jws_key_the_token_server_has() {
    let repo = |what: &str| match what {
        "secret_key" => Some("integration".to_string()),
        "webhook_secret" => Some("token-of-16-chars".to_string()),
        "jws_key" => {
            Some("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----".to_string())
        }
        "jws_kid" => Some("kid-1".to_string()),
        _ => None,
    };
    let s = secrets_of("trial", "ebanx", repo).expect("settings");
    assert_eq!(s.secret_key.expose(), "integration");
    assert_eq!(s.jws_kid.as_deref(), Some("kid-1"));
    assert!(
        s.jws_key
            .as_ref()
            .is_some_and(|k| k.expose().contains("PRIVATE KEY")),
        "{:?}",
        s.jws_key
    );
    assert!(matches!(s.mode, azlin_token::providers::Mode::Test));
    let none = secrets_of("live", "ebanx", |_: &str| None::<String>);
    assert!(none.is_err(), "no secret key, no refund");
}

#[test]
fn a_provider_without_a_documented_link_to_one_payment_gets_none_made_up() {
    let objects = vec!["D-4-abc".to_string()];
    assert_eq!(dashboard_url("live", "dlocal", None, &objects), None);
    assert_eq!(
        dashboard_url(
            "live",
            "ebanx",
            None,
            &["5ef6208cc0ae84cee0a3850148e1417a0a2e70495c6b2807".to_string()]
        ),
        None
    );
    assert_eq!(
        dashboard_url("trial", "stripe", None, &["cs_test_only".to_string()]),
        None,
        "no payment yet"
    );
}

// ---- the payment side's retention, run on SQLite with the real schema ----

const DAY: i64 = 86_400;
const NOW: i64 = 1_791_590_400;

/// An in-memory database with the schema files (the control and tax tables among them).
fn control_db() -> rusqlite::Connection {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(azlin_token::SCHEMA_SQL).unwrap();
    db
}

fn sql_value(v: &azlin_proto::hrana::Value) -> rusqlite::types::Value {
    use azlin_proto::hrana::Value;
    match v.clone() {
        Value::Null => rusqlite::types::Value::Null,
        Value::Integer(i) => rusqlite::types::Value::Integer(i),
        Value::Float(f) => rusqlite::types::Value::Real(f),
        Value::Text(s) => rusqlite::types::Value::Text(s),
        Value::Blob(b) => rusqlite::types::Value::Blob(b),
    }
}

fn checkout(
    db: &rusqlite::Connection,
    id: &str,
    status: &str,
    created_days_ago: i64,
    recurring: bool,
    ended: bool,
) {
    db.execute(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, provider, provider_ref, recurring, recurring_ended) values(?1, '1TB', 'card', 12, 5999, ?2, ?3, 'stripe', ?4, ?5, ?6)",
        rusqlite::params![id, status, NOW - created_days_ago * DAY, format!("pr_{id}"), recurring as i64, ended.then_some(NOW - DAY)],
    )
    .unwrap();
    db.execute("insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', ?1, ?2, 0)", rusqlite::params![format!("obj_{id}"), id]).unwrap();
    db.execute(
        "insert into tax_evidence(checkout_id, item, country, day) values(?1, 'declared', 'DE', 0)",
        rusqlite::params![id],
    )
    .unwrap();
}

fn event(db: &rusqlite::Connection, id: &str, kind: &str, days_ago: i64) {
    let cents = if kind == "declined" { 0 } else { 5999 };
    db.execute(
        "insert into payment_events(at, checkout_id, kind, amount_cents) values(?1, ?2, ?3, ?4)",
        rusqlite::params![NOW - days_ago * DAY, id, kind, cents],
    )
    .unwrap();
}

fn count(db: &rusqlite::Connection, sql: &str, id: &str) -> i64 {
    db.query_row(sql, rusqlite::params![id], |r| r.get(0))
        .unwrap()
}

#[test]
fn checkouts_that_moved_no_money_go_with_their_traces_and_the_books_stay() {
    let db = control_db();
    checkout(&db, "paid", "approved", 400, false, false);
    event(&db, "paid", "declined", 401);
    event(&db, "paid", "paid", 400);
    checkout(&db, "paid_long_ago", "approved", 700, false, false);
    event(&db, "paid_long_ago", "paid", 700);
    checkout(&db, "plan", "approved", 700, true, false);
    event(&db, "plan", "paid", 700);
    checkout(&db, "expired", "expired", 100, false, false);
    event(&db, "expired", "declined", 100);
    checkout(&db, "declined_today", "declined", 10, false, false);
    event(&db, "declined_today", "declined", 10);
    checkout(&db, "pending_declined", "pending", 100, false, false);
    event(&db, "pending_declined", "declined", 100);
    db.execute("insert into refund_requests(checkout_id, payment, cents, day) values('paid_long_ago', 'pi_old', 5999, ?1)", rusqlite::params![(NOW - 700 * DAY).div_euclid(DAY)]).unwrap();
    db.execute("insert into refund_requests(checkout_id, payment, cents, day) values('paid', 'pi_new', 5999, ?1)", rusqlite::params![(NOW - 30 * DAY).div_euclid(DAY)]).unwrap();
    for s in azlin_token::retention(NOW) {
        let args: Vec<rusqlite::types::Value> = s.args.iter().map(sql_value).collect();
        db.execute(&s.sql, rusqlite::params_from_iter(args))
            .unwrap_or_else(|e| panic!("{}: {e}", s.sql));
    }
    let checkouts = |id: &str| count(&db, "select count(*) from checkouts where id = ?1", id);
    let objects = |id: &str| {
        count(
            &db,
            "select count(*) from provider_objects where checkout_id = ?1",
            id,
        )
    };
    let events = |id: &str, kind: &str| {
        count(
            &db,
            &format!(
                "select count(*) from payment_events where checkout_id = ?1 and kind = '{kind}'"
            ),
            id,
        )
    };
    let evidence = |id: &str| {
        count(
            &db,
            "select count(*) from tax_evidence where checkout_id = ?1",
            id,
        )
    };
    // the books (a sale's checkout, its money events, its evidence) stay their 10 years
    for id in ["paid", "paid_long_ago", "plan"] {
        assert_eq!(
            (checkouts(id), events(id, "paid"), evidence(id)),
            (1, 1, 1),
            "{id}"
        );
    }
    // an attempt that failed is no money: it goes after 90 days, from a paid checkout too
    assert_eq!(events("paid", "declined"), 0);
    // the provider's objects stay while a reversal can still come (18 months), and for a running plan
    assert_eq!(
        (objects("paid"), objects("paid_long_ago"), objects("plan")),
        (1, 0, 1)
    );
    // a checkout that ended without money goes with its evidence, its attempts and its objects
    for id in ["expired", "pending_declined"] {
        assert_eq!(
            (
                checkouts(id),
                events(id, "declined"),
                objects(id),
                evidence(id)
            ),
            (0, 0, 0, 0),
            "{id}"
        );
    }
    assert_eq!(checkouts("declined_today"), 1, "not before its 90 days");
    // a refund the operator asked for is in the books by then; its note goes with the objects
    assert_eq!(
        count(
            &db,
            "select count(*) from refund_requests where checkout_id = ?1",
            "paid_long_ago"
        ),
        0
    );
    assert_eq!(
        count(
            &db,
            "select count(*) from refund_requests where checkout_id = ?1",
            "paid"
        ),
        1
    );
}

/// TESTREVIEW27 (payments_tests.rs:137): an expired or pending checkout past its 90 days that did
/// move money (a payment that arrived after the checkout expired, a refund of it) keeps its books:
/// only the `not exists (... kind != 'declined')` guard of the retention tells it from one that
/// moved none, and without it the books lost a sale.
#[test]
fn an_expired_checkout_with_money_keeps_its_books() {
    let db = control_db();
    checkout(&db, "late_paid", "expired", 200, false, false);
    event(&db, "late_paid", "declined", 200);
    event(&db, "late_paid", "paid", 150);
    checkout(&db, "refunded", "pending", 200, false, false);
    event(&db, "refunded", "paid", 199);
    event(&db, "refunded", "refund", 190);
    checkout(&db, "returned", "declined", 200, false, false);
    event(&db, "returned", "sepa_return", 190);
    // and one that moved nothing, beside them, does go
    checkout(&db, "nothing", "expired", 200, false, false);
    event(&db, "nothing", "declined", 200);
    for s in azlin_token::retention(NOW) {
        let args: Vec<rusqlite::types::Value> = s.args.iter().map(sql_value).collect();
        db.execute(&s.sql, rusqlite::params_from_iter(args))
            .unwrap_or_else(|e| panic!("{}: {e}", s.sql));
    }
    let n = |sql: &str, id: &str| count(&db, sql, id);
    for (id, kind) in [
        ("late_paid", "paid"),
        ("refunded", "paid"),
        ("refunded", "refund"),
        ("returned", "sepa_return"),
    ] {
        assert_eq!(
            n("select count(*) from checkouts where id = ?1", id),
            1,
            "{id}: its checkout stays"
        );
        assert_eq!(
            n(
                &format!(
                    "select count(*) from payment_events where checkout_id = ?1 and kind = '{kind}'"
                ),
                id
            ),
            1,
            "{id}: its {kind} stays"
        );
        assert_eq!(
            n(
                "select count(*) from tax_evidence where checkout_id = ?1",
                id
            ),
            1,
            "{id}: its evidence stays"
        );
    }
    assert_eq!(
        n("select count(*) from checkouts where id = ?1", "nothing"),
        0,
        "the retention ran: a checkout without money went"
    );
}

// ---- through the database: the stop of a mandate, the cut lists -------------------------------

/// One checkout of the mandate `MD1` and `events` (`id`, `kind`, `action`), in a fresh stand-in.
async fn seed_mandate(ctl: &Ctl, events: &[(i64, &str, Option<&str>)]) {
    ctl.apply_schema().await.unwrap();
    let checkout = "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, mandate_ref, currency, provider) \
                    values('ck_1', '100GB', 'sepa_debit', 1, 499, 'approved', 0, 'MD1', 'EUR', 'gocardless')";
    ctl.client.execute(checkout, vec![]).await.unwrap();
    let insert = "insert into payment_events(id, at, checkout_id, kind, amount_cents, action) \
                  values(?, 86400, 'ck_1', ?, 499, ?)";
    for (id, kind, action) in events {
        let row = args![*id, *kind, action.map(String::from)];
        ctl.client.execute(insert, row).await.unwrap();
    }
}

async fn action_of(ctl: &Ctl, id: i64) -> Option<String> {
    let rows = ctl
        .client
        .query("select action from payment_events where id = ?", args![id])
        .await
        .unwrap();
    rows.first().and_then(|r| r.opt_str("action"))
}

/// REVIEW28 C6-11: `stop-mandate` wrote its action over whatever the event held, so an
/// "accepted; <note>" decision (or the webhook's own stop) was lost with no trace but the audit row.
/// The stop goes on an event without a decision; the decision stays.
#[test]
fn c6_11_a_stop_never_overwrites_a_decision() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let accepted = format!("{ACCEPTED}; the first one");
        seed_mandate(
            &ctl,
            &[
                (1, "paid", None),
                (2, "sepa_return", Some(accepted.as_str())),
            ],
        )
        .await;
        let plan = stop_mandate(&ctl, 2, true, true).await.unwrap();
        assert_eq!(plan.details["carrier"], 1, "{:?}", plan.details);
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("carries a decision")),
            "{:?}",
            plan.warnings
        );
        assert_eq!(action_of(&ctl, 1).await, None, "a plan changes nothing");
        let done = stop_mandate(&ctl, 2, true, false).await.unwrap();
        assert_eq!(done.result["carrier"], 1);
        assert_eq!(action_of(&ctl, 2).await.as_deref(), Some(accepted.as_str()));
        assert_eq!(action_of(&ctl, 1).await.as_deref(), Some(STOP_MANDATE));
        let shown = show_doc(&ctl, 2).await.unwrap();
        assert!(
            shown.mandate.is_some_and(|m| m.stopped),
            "the mandate reads stopped"
        );
    });
}

/// The event the operator names carries the stop when it has no decision on it.
#[test]
fn c6_11_the_named_open_event_carries_the_stop() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        seed_mandate(&ctl, &[(1, "paid", None), (2, "sepa_return", None)]).await;
        stop_mandate(&ctl, 2, true, false).await.unwrap();
        assert_eq!(action_of(&ctl, 2).await.as_deref(), Some(STOP_MANDATE));
        assert_eq!(
            action_of(&ctl, 1).await,
            None,
            "the paid event stays as it was"
        );
    });
}

/// No event left without a decision: refused, nothing overwritten.
#[test]
fn c6_11_a_mandate_whose_events_all_carry_a_decision_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let accepted = format!("{ACCEPTED}; only one");
        seed_mandate(&ctl, &[(1, "sepa_return", Some(accepted.as_str()))]).await;
        let refused = stop_mandate(&ctl, 1, true, false)
            .await
            .expect_err("refused");
        let said = format!("{refused:#}");
        assert!(said.contains("no event left"), "{said}");
        assert_eq!(action_of(&ctl, 1).await.as_deref(), Some(accepted.as_str()));
    });
}

/// REVIEW28 C6-12: a window of more than 500 events was cut at 500 with no word, and the counts
/// of the summary were those of the rows kept.
#[test]
fn c6_12_a_list_cut_at_its_limit_says_so() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let day = azlin_proto::time::day_start(now());
        let many = |n: usize| {
            format!(
                "with recursive n(i) as (select 1 union all select i + 1 from n where i < {n}) \
                 insert into payment_events(at, checkout_id, kind, amount_cents) \
                 select ?, 'ck_x', 'paid', 100 from n"
            )
        };
        let days = azlin_proto::units::Days::new(90);
        ctl.client
            .execute(&many(LIST_MAX + 1), args![day])
            .await
            .unwrap();
        let cut = list_doc(&ctl, true, None, days).await.unwrap();
        assert!(cut.truncated);
        assert_eq!(
            (cut.events.len(), cut.total),
            (LIST_MAX, LIST_MAX as i64 + 1)
        );
        let text = list_text(&cut);
        assert!(text.contains("showing the newest 500 of 501"), "{text}");
        // exactly the limit is not a cut
        ctl.client
            .execute("delete from payment_events where id = 1", vec![])
            .await
            .unwrap();
        let whole = list_doc(&ctl, true, None, days).await.unwrap();
        assert!(!whole.truncated);
        assert_eq!(
            (whole.events.len(), whole.total),
            (LIST_MAX, LIST_MAX as i64)
        );
        assert!(!list_text(&whole).contains("showing the newest"));
    });
}

/// REVIEW28 C6-12: `payments unsettled` kept the first 500 and said nothing of the others.
#[test]
fn c6_12_the_unsettled_list_cut_at_its_limit_says_so() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let n = LIST_MAX + 1;
        let events = format!(
            "with recursive n(i) as (select 1 union all select i + 1 from n where i < {n}) \
             insert into payment_events(at, checkout_id, kind, amount_cents) \
             select 86400, 'ck_x', 'paid', 100 from n"
        );
        ctl.client.execute(&events, vec![]).await.unwrap();
        let fx = "insert into payment_fx(event_id, currency, charged_cents) \
                  select id, 'PLN', 2150 from payment_events";
        ctl.client.execute(fx, vec![]).await.unwrap();
        let doc = unsettled_doc(&ctl).await.unwrap();
        assert!(doc.truncated);
        assert_eq!((doc.events.len(), doc.total), (LIST_MAX, n as i64));
        assert_eq!(
            doc.events.first().map(|e| e.id),
            Some(1),
            "the oldest first"
        );
        let text = unsettled_text(&doc);
        assert!(text.contains("showing the oldest 500 of 501"), "{text}");
    });
}

#[test]
fn c6_12_cut_keeps_the_first_rows_and_says_whether_it_dropped_any() {
    assert_eq!(cut(vec![1, 2, 3], 3), (vec![1, 2, 3], false));
    assert_eq!(cut(vec![1, 2, 3, 4], 3), (vec![1, 2, 3], true));
    assert_eq!(cut(Vec::<u8>::new(), 3), (vec![], false));
}

// ---- a refund whose answer is lost (REVIEW28 C6-5) -----------------------------------------------

/// A provider's API that answers as scripted (`Err`: no answer at all) and remembers what it was
/// asked and with which idempotency key.
struct Scripted {
    answers: std::sync::Mutex<std::collections::VecDeque<Result<(u16, String), String>>>,
    asked: std::sync::Mutex<Vec<(String, Option<String>)>>,
}

impl Scripted {
    fn answering(answers: Vec<Result<(u16, &str), &str>>) -> Scripted {
        Scripted {
            answers: std::sync::Mutex::new(
                answers
                    .into_iter()
                    .map(|a| a.map(|(s, b)| (s, b.to_string())).map_err(String::from))
                    .collect(),
            ),
            asked: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<(String, Option<String>)> {
        self.asked.lock().unwrap().clone()
    }
}

impl Http for Scripted {
    fn send<'a>(
        &'a self,
        req: azlin_token::providers::HttpRequest<'a>,
    ) -> azlin_token::providers::BoxFut<'a, Result<azlin_token::providers::Reply, String>> {
        let key = req
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("idempotency-key"))
            .map(|(_, v)| v.clone());
        self.asked.lock().unwrap().push((req.url.to_string(), key));
        let next = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err("no answer scripted".to_string()));
        Box::pin(async move {
            next.map(|(status, body)| azlin_token::providers::Reply {
                status,
                headers: Vec::new(),
                body: body.into_bytes(),
            })
        })
    }
}

fn stripe_provider() -> Provider {
    let keys = secrets_of("trial", "stripe", |what| {
        (what == "secret_key").then(|| "sk_test_refund".to_string())
    })
    .expect("a Stripe key");
    Provider {
        keys,
        adapter: Box::new(azlin_token::providers::stripe::Stripe::new(
            "stripe",
            "https://api.stripe.test",
            None,
        )),
    }
}

fn the_checkout() -> Checkout {
    Checkout {
        provider_ref: "pr_1".into(),
        currency: "EUR".into(),
        ..Checkout::default()
    }
}

fn the_ask() -> Ask<'static> {
    Ask {
        event: 7,
        provider: "stripe",
        checkout: "ck_1",
        payment: "pi_123",
        cents: 499,
        today: now().div_euclid(86_400),
    }
}

async fn requests(ctl: &Ctl) -> i64 {
    let rows = ctl
        .client
        .query("select count(*) as n from refund_requests", vec![])
        .await
        .unwrap();
    rows.first().map_or(-1, |r| r.i64("n"))
}

/// REVIEW28 C6-5: any error of the provider released the note of the refund, a timeout included.
/// The refund may exist then; its webhook found no note and booked it as a reversal nobody asked
/// for, and a mandate's other drives lost their period tokens for it. A call that may have applied
/// keeps its note and says the outcome is unknown.
#[test]
fn c6_5_a_refund_that_may_have_applied_keeps_its_request() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        // no answer at all, and a front that fails: the provider may have made the refund
        for answer in [Err("timed out"), Ok((502, "{}")), Ok((500, "{}"))] {
            ctl.client
                .execute("delete from refund_requests", vec![])
                .await
                .unwrap();
            let http = Scripted::answering(vec![answer]);
            let failed = ask_refund(
                &ctl,
                &stripe_provider(),
                &http,
                &the_checkout(),
                &the_ask(),
                false,
            )
            .await
            .expect_err("the outcome is unknown");
            let said = format!("{failed:#}");
            assert!(
                said.contains("unknown") && said.contains("--retry"),
                "{said}"
            );
            assert_eq!(out::kind_of(&failed), out::FAILED, "{said}");
            assert_eq!(
                requests(&ctl).await,
                1,
                "{answer:?}: the request stays on record"
            );
        }
    });
}

/// A refusal (a 4xx, a rate limit) surely did nothing: the note this run made is undone and the
/// operator may ask again.
#[test]
fn c6_5_a_refusal_undoes_the_request() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for status in [400, 402, 404, 429] {
            let http = Scripted::answering(vec![Ok((
                status,
                r#"{"error":{"code":"charge_already_refunded"}}"#,
            ))]);
            let refused = ask_refund(
                &ctl,
                &stripe_provider(),
                &http,
                &the_checkout(),
                &the_ask(),
                false,
            )
            .await
            .expect_err("refused");
            let said = format!("{refused:#}");
            assert!(said.contains("did not refund"), "{status}: {said}");
            assert_eq!(out::kind_of(&refused), out::REFUSED, "{status}: {said}");
            assert_eq!(requests(&ctl).await, 0, "{status}: the note is undone");
        }
    });
}

/// A note that is there already refuses a plain ask (its webhook books it); `--retry` asks again,
/// with the key the first ask had, and a done refund keeps its note.
#[test]
fn c6_5_a_retry_asks_again_with_the_same_key() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let http = Scripted::answering(vec![
            Err("connection reset"),
            Ok((200, r#"{"id":"re_1","object":"refund"}"#)),
        ]);
        let provider = stripe_provider();
        let (view, ask) = (the_checkout(), the_ask());
        ask_refund(&ctl, &provider, &http, &view, &ask, false)
            .await
            .expect_err("unknown");
        assert_eq!(requests(&ctl).await, 1);
        // asked again without --retry: refused, and the provider is not asked
        let twice = ask_refund(&ctl, &provider, &http, &view, &ask, false)
            .await
            .expect_err("asked before");
        let said = format!("{twice:#}");
        assert!(
            said.contains("asked for before") && said.contains("--retry"),
            "{said}"
        );
        assert_eq!(out::kind_of(&twice), out::REFUSED);
        assert_eq!(http.asked().len(), 1, "the provider was not asked again");
        // with --retry it is asked, and this time it answers
        ask_refund(&ctl, &provider, &http, &view, &ask, true)
            .await
            .expect("the retry is done");
        let asked = http.asked();
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[0].1, asked[1].1, "the same key: {asked:?}");
        assert_eq!(asked[0].1.as_deref(), Some("pr_1/refund/pi_123/499"));
        assert_eq!(requests(&ctl).await, 1, "a done refund keeps its note");
    });
}

/// A retry that is refused does not take the note of the earlier ask away: that ask may have
/// applied, and its webhook is still to come.
#[test]
fn c6_5_a_refused_retry_keeps_the_note_of_the_earlier_ask() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let http = Scripted::answering(vec![
            Err("timed out"),
            Ok((400, r#"{"error":{"code":"charge_already_refunded"}}"#)),
        ]);
        let provider = stripe_provider();
        let (view, ask) = (the_checkout(), the_ask());
        ask_refund(&ctl, &provider, &http, &view, &ask, false)
            .await
            .expect_err("unknown");
        let refused = ask_refund(&ctl, &provider, &http, &view, &ask, true)
            .await
            .expect_err("refused");
        let said = format!("{refused:#}");
        assert!(
            said.contains("did not refund") && said.contains("earlier ask"),
            "{said}"
        );
        assert_eq!(requests(&ctl).await, 1, "the earlier ask's note stays");
    });
}

/// The first ask that is done: one request on record, the provider asked once.
#[test]
fn c6_5_a_done_refund_is_noted_once() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let http = Scripted::answering(vec![Ok((200, r#"{"id":"re_1"}"#))]);
        ask_refund(
            &ctl,
            &stripe_provider(),
            &http,
            &the_checkout(),
            &the_ask(),
            false,
        )
        .await
        .expect("done");
        assert_eq!(requests(&ctl).await, 1);
        assert_eq!(http.asked().len(), 1);
        assert_eq!(http.asked()[0].0, "https://api.stripe.test/v1/refunds");
    });
}

// ---- a retry is bound to the request it retries (REVIEW28-delta MONEY-APPS-4) --------------------

/// The first ask of `ask` (the provider does not answer: the outcome is unknown and its note stays),
/// then a provider that answers once for the retries. The provider that was asked.
async fn asked_into_the_void(ctl: &Ctl, ask: &Ask<'_>) -> Scripted {
    let http = Scripted::answering(vec![Err("timed out"), Ok((200, r#"{"id":"re_1"}"#))]);
    let failed = ask_refund(ctl, &stripe_provider(), &http, &the_checkout(), ask, false)
        .await
        .expect_err("the outcome is unknown");
    assert_eq!(out::kind_of(&failed), out::FAILED, "{failed:#}");
    http
}

/// A retry as `payments refund --retry` makes it, the answer reduced to what a test reads.
async fn retried(ctl: &Ctl, http: &Scripted, ask: &Ask<'_>) -> Result<(), (&'static str, String)> {
    ask_refund(ctl, &stripe_provider(), http, &the_checkout(), ask, true)
        .await
        .map_err(|e| (out::kind_of(&e), format!("{e:#}")))
}

/// MONEY-APPS-4, scenario 1: `payments refund 7 --amount 4.99` of a EUR 59.99 payment is cut off
/// (unknown, the note stays). The operator types the command the message printed, which had no
/// `--amount`: the amount defaults to the whole payment, `insert or ignore` finds the note, the
/// retry flag lets it through and the provider got key `.../5999` - if the first call had not
/// applied, 59.99 was refunded instead of 4.99. A retry asks the amount that was asked.
#[test]
fn x_delta_money_apps_4_a_retry_for_another_amount_is_refused_and_the_provider_is_not_asked() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let first = the_ask();
        let http = asked_into_the_void(&ctl, &first).await;
        let whole = Ask {
            cents: 5999,
            ..first
        };
        let (kind, said) = retried(&ctl, &http, &whole)
            .await
            .expect_err("another amount");
        assert_eq!(kind, out::REFUSED, "{said}");
        assert!(
            said.contains("EUR 4.99") && said.contains("--amount 4.99 --retry"),
            "the message names the amount that was asked and the command: {said}"
        );
        assert_eq!(
            http.asked().len(),
            1,
            "the provider was not asked under the key of another amount: {:?}",
            http.asked()
        );
        assert_eq!(requests(&ctl).await, 1, "the note of the first ask stays");
        // the retry the message names goes through, under the first ask's key
        retried(&ctl, &http, &first).await.expect("the retry");
        let asked = http.asked();
        assert_eq!(asked.len(), 2);
        assert_eq!(
            asked[1].1.as_deref(),
            Some("pr_1/refund/pi_123/499"),
            "{asked:?}"
        );
    });
}

/// MONEY-APPS-4, scenario 2: the first call applied and the operator retries after the provider's
/// key window: the same amount under a key the provider no longer knows is a second refund. The
/// note holds the day it was made on, so a retry is made on that day only; a note of a later day
/// than today (a clock that went back) is no fresher.
#[test]
fn x_delta_money_apps_4_a_retry_on_another_day_is_refused_because_the_key_may_be_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let first = the_ask();
        let http = asked_into_the_void(&ctl, &first).await;
        let day = first.today;
        for today in [day + 1, day + 30, day - 1] {
            let later = Ask { today, ..first };
            let (kind, said) = retried(&ctl, &http, &later)
                .await
                .expect_err("not on the day of the ask");
            assert_eq!(kind, out::REFUSED, "{today}: {said}");
            assert!(
                said.contains("no longer remembers its key")
                    && said.contains(
                        "delete from refund_requests where checkout_id = 'ck_1' and payment = 'pi_123'"
                    ),
                "{today}: the message says why and how to go on: {said}"
            );
            assert_eq!(http.asked().len(), 1, "{today}: the provider was not asked");
        }
        assert_eq!(requests(&ctl).await, 1, "the note stays");
        // the day of the ask: the key is surely remembered
        retried(&ctl, &http, &first).await.expect("the same day");
        assert_eq!(http.asked().len(), 2);
    });
}

/// MONEY-APPS-4: a refund of the amount that was asked, booked on the checkout since the ask, says
/// the ask applied (its webhook came); asking again would refund twice. A refund of another amount,
/// or one booked before the ask, does not decide it.
#[test]
fn x_delta_money_apps_4_a_retry_of_a_refund_that_was_booked_since_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let first = the_ask();
        let day = first.today;
        let book = |at: i64, cents: i64| {
            let ctl = &ctl;
            async move {
                let sql = "insert into payment_events(at, checkout_id, kind, amount_cents) values(?, 'ck_1', 'refund', ?)";
                ctl.client.execute(sql, args![at, cents]).await.unwrap();
            }
        };
        // a refund before the ask and one of another amount since: neither is this ask's
        book((day - 3) * 86_400, 499).await;
        book(day * 86_400 + 60, 100).await;
        let http = asked_into_the_void(&ctl, &first).await;
        retried(&ctl, &http, &first)
            .await
            .expect("nothing booked is this ask's");
        // another payment, asked and cut off the same way: now its refund is booked
        let other = Ask {
            payment: "pi_456",
            ..first
        };
        let http = asked_into_the_void(&ctl, &other).await;
        book(day * 86_400 + 120, 499).await;
        let (kind, said) = retried(&ctl, &http, &other).await.expect_err("it applied");
        assert_eq!(kind, out::REFUSED, "{said}");
        assert!(
            said.contains("was booked on checkout ck_1") && said.contains("would refund twice"),
            "{said}"
        );
        assert_eq!(http.asked().len(), 1, "the provider was not asked again");
    });
}

/// MONEY-APPS-4: the two messages that send the operator to `--retry` print the command that is
/// right - the event, the payment and the amount that was asked - not `refund <event> --retry`,
/// which asks for the whole payment.
#[test]
fn x_delta_money_apps_4_the_messages_print_the_exact_retry_command() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let command = "azctl payments refund 7 --payment pi_123 --amount 4.99 --retry";
        let http = Scripted::answering(vec![Err("timed out")]);
        let provider = stripe_provider();
        let first = the_ask();
        let failed = ask_refund(&ctl, &provider, &http, &the_checkout(), &first, false)
            .await
            .expect_err("unknown");
        let said = format!("{failed:#}");
        assert!(said.contains(command), "an unknown outcome: {said}");
        // the plain ask again is refused with the amount on record and the same command
        let whole = Ask {
            cents: 5999,
            ..first
        };
        let twice = ask_refund(&ctl, &provider, &http, &the_checkout(), &whole, false)
            .await
            .expect_err("asked before");
        let said = format!("{twice:#}");
        assert!(
            said.contains("asked for before")
                && said.contains("EUR 4.99")
                && said.contains(command),
            "an ask before: {said}"
        );
    });
}

/// MONEY-APPS-4, the plan: `payments refund --retry` reads the note and judges the retry before it
/// plans or prompts (`recorded` and `judge_retry`, which `refund` calls first), so a dry run shows
/// the refusal the real run would give. A note that cannot be read is an error, never "no note".
#[test]
fn x_delta_money_apps_4_the_plan_of_a_retry_is_judged_before_anything_is_asked() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let first = the_ask();
        assert_eq!(recorded(&ctl, &first).await.unwrap(), None, "no ask yet");
        let http = asked_into_the_void(&ctl, &first).await;
        let note = recorded(&ctl, &first)
            .await
            .unwrap()
            .expect("the ask is on record");
        assert_eq!(
            note,
            Noted {
                cents: 499,
                day: first.today
            }
        );
        judge_retry(&ctl, &first, "EUR", &note)
            .await
            .expect("the same refund on the same day");
        let whole = Ask {
            cents: 5999,
            ..first
        };
        let refused = judge_retry(&ctl, &whole, "EUR", &note)
            .await
            .expect_err("another amount");
        assert_eq!(out::kind_of(&refused), out::REFUSED, "{refused:#}");
        assert_eq!(http.asked().len(), 1, "judging asks no provider");
        // a table that cannot be read is not "no note"
        ctl.client
            .execute("drop table refund_requests", vec![])
            .await
            .unwrap();
        assert!(
            recorded(&ctl, &first).await.is_err(),
            "a read that failed is not an absent note"
        );
    });
}

/// MONEY3-4 (b): a refund that failed at the provider and was restored did not apply. The retry of
/// its ask was refused for "a refund of that amount booked since the ask - it applied, asking again
/// would refund twice": the booked refund was the failed one. A standing booked refund still refuses
/// it (the control); once a correction answers it, the ask is made again with the same key.
#[test]
fn x_delta_money3_4_a_retry_is_not_refused_for_a_refund_that_was_restored() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let first = the_ask();
        let http = asked_into_the_void(&ctl, &first).await;
        // the webhook booked the refund of 4.99 since the ask
        let day = first.today * 86_400;
        ctl.client
            .execute(
                "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values(50, ?, 'ck_1', 'refund', 499, 're_1')",
                args![day],
            )
            .await
            .unwrap();
        let (kind, said) = retried(&ctl, &http, &first)
            .await
            .expect_err("a refund of that amount stands: it applied");
        assert_eq!(kind, out::REFUSED, "{said}");
        assert!(said.contains("was booked"), "{said}");
        assert_eq!(http.asked().len(), 1, "the provider was not asked");
        // the refund failed at the provider and was restored: it did not apply
        ctl.client
            .execute(
                "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action) values(?, 'ck_1', 'paid', 499, ?, ?)",
                args![day, azlin_token::payments::restore_ref(50), azlin_token::payments::RESTORED_REFUND],
            )
            .await
            .unwrap();
        retried(&ctl, &http, &first)
            .await
            .expect("the refund did not stand: asked again");
        assert_eq!(http.asked().len(), 2, "asked again with the same key");
    });
}

// ---- payments refund itself, up to the provider (REVIEW28 C6-TS4) --------------------------------

/// `payments refund` reads the event and its checkout and refuses, before it asks a provider for
/// anything, what is no payment, was not paid through a provider, or asks for an amount that is
/// nothing or more than was paid.
#[test]
fn c6_ts4_refund_refuses_what_it_must_before_it_asks_a_provider() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for (id, provider) in [
            ("ck_card", Some("stripe")),
            ("ck_cash", Some("cash")),
            ("ck_old", None),
        ] {
            let sql = "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency, provider) \
                       values(?, '100GB', 'card', 1, 499, 'approved', 0, 'EUR', ?)";
            ctl.client.execute(sql, args![id, provider]).await.unwrap();
        }
        for (id, checkout, kind) in [
            (1i64, "ck_card", "paid"),
            (2, "ck_cash", "paid"),
            (3, "ck_card", "refund"),
            (4, "ck_old", "paid"),
        ] {
            let sql = "insert into payment_events(id, at, checkout_id, kind, amount_cents) values(?, 86400, ?, ?, 499)";
            ctl.client
                .execute(sql, args![id, checkout, kind])
                .await
                .unwrap();
        }
        let cfg = config::CtlConfig::default();
        let refused = |id: i64, amount: Option<&'static str>| {
            let (cfg, ctl) = (&cfg, &ctl);
            async move {
                refund(
                    cfg,
                    ctl,
                    "trial",
                    id,
                    None,
                    amount,
                    Said::Nothing,
                    false,
                    true,
                    true,
                )
                .await
                .err()
                .map(|e| (out::kind_of(&e), format!("{e:#}")))
            }
        };
        let (kind, said) = refused(99, None).await.expect("no such event");
        assert_eq!(kind, out::NOT_FOUND, "{said}");
        let (kind, said) = refused(3, None).await.expect("a refund is no payment");
        assert!(
            kind == out::REFUSED && said.contains("only a payment is refunded"),
            "{said}"
        );
        for id in [2, 4] {
            let (kind, said) = refused(id, None).await.expect("not through a provider");
            assert!(
                kind == out::REFUSED && said.contains("not paid through a provider"),
                "{id}: {said}"
            );
        }
        // the bank took it back already
        for sql in [
            "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency, provider) values('ck_back', '100GB', 'card', 1, 499, 'reversed', 0, 'EUR', 'stripe')",
            "insert into payment_events(id, at, checkout_id, kind, amount_cents) values(5, 86400, 'ck_back', 'paid', 499)",
            "insert into payment_events(id, at, checkout_id, kind, amount_cents) values(6, 86400, 'ck_back', 'chargeback', 499)",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        assert!(taken_by_the_bank(&ctl, "ck_back").await.unwrap());
        assert!(!taken_by_the_bank(&ctl, "ck_card").await.unwrap());
        for amount in [None, Some("1.00")] {
            let (kind, said) = refused(5, amount).await.expect("the money is back");
            assert!(
                kind == out::REFUSED && said.contains("went back already"),
                "{said}"
            );
        }
        // asked for once and lost, then charged back: asking again would be the same money
        let ask = Ask {
            event: 5,
            provider: "stripe",
            checkout: "ck_back",
            payment: "pi_1",
            cents: 499,
            today: 2,
        };
        ctl.client
            .execute("insert into refund_requests(checkout_id, payment, cents, day) values('ck_back', 'pi_1', 499, 2)", vec![])
            .await
            .unwrap();
        assert!(still_here(&ctl, &ask, "EUR", 499).await.is_err());
        ctl.client
            .execute("delete from payment_events where id = 6", vec![])
            .await
            .unwrap();
        still_here(&ctl, &ask, "EUR", 499)
            .await
            .expect("the request on record is this one");
        assert!(still_here(&ctl, &ask, "EUR", 0).await.is_err());
        for (amount, part) in [
            ("0", "more than nothing"),
            ("9.99", "at most EUR 4.99"),
            ("abc", "not an amount in EUR"),
        ] {
            let (kind, said) = refused(1, Some(amount)).await.expect("an amount off");
            assert!(
                kind == out::REFUSED && said.contains(part),
                "{amount}: {said}"
            );
        }
    });
}

// ---- a refund whose answer is lost, through every cut (REVIEW28 C6-5; RF16) ---------------------

use super::super::testing::cuts::{every_cut, in_world, Rig};

/// A control database, a provider that never answers and one that does, and the ask both are
/// asked (one reading of the day: a retry across midnight would be a retry of another day).
struct Asks {
    ctl: Ctl,
    lossy: Scripted,
    healthy: Scripted,
    ask: Ask<'static>,
}

async fn refund_world(rig: &Rig) -> Asks {
    let ctl = Ctl::with_token(&rig.url, None, "trial");
    ctl.apply_schema().await.unwrap();
    let answers = |one: Result<(u16, &'static str), &'static str>| vec![one; 6];
    Asks {
        ctl,
        lossy: Scripted::answering(answers(Err("timed out"))),
        healthy: Scripted::answering(answers(Ok((200, r#"{"id":"re_1"}"#)))),
        ask: the_ask(),
    }
}

/// The first ask: the provider does not answer, and "the outcome is unknown" is how the run ends.
async fn ask_into_the_void(_: &Rig, w: &Asks) -> Result<(), String> {
    match ask_refund(
        &w.ctl,
        &stripe_provider(),
        &w.lossy,
        &the_checkout(),
        &w.ask,
        false,
    )
    .await
    {
        Err(e) if format!("{e:#}").contains("outcome of the refund is unknown") => Ok(()),
        Err(e) => Err(format!("{e:#}")),
        Ok(()) => Err("a provider that never answers answered".into()),
    }
}

/// What the operator does with "the outcome is unknown ... `--retry`": looks at the provider, finds
/// the refund is not there, and asks again; the provider answers this time.
async fn ask_again_with_retry(_: &Rig, w: &Asks) -> Result<(), String> {
    ask_refund(
        &w.ctl,
        &stripe_provider(),
        &w.healthy,
        &the_checkout(),
        &w.ask,
        true,
    )
    .await
    .map_err(|e| format!("{e:#}"))
}

/// A refund the provider may have made has its request on record: the webhook finds it and books
/// the refund as the operator's own.
async fn asked_means_noted(_: &Rig, w: &Asks) -> Result<(), String> {
    let asked = w.lossy.asked().len() + w.healthy.asked().len();
    let noted = requests(&w.ctl).await;
    if asked > 0 && noted != 1 {
        return Err(format!(
            "the provider was asked {asked} time(s) and {noted} request(s) are on record"
        ));
    }
    Ok(())
}

async fn requests_on_record(_: &Rig, w: &Asks) -> String {
    format!("{} request(s) on record", requests(&w.ctl).await)
}

/// C6-5 through every request: whatever is cut, once the provider has been asked the request is on
/// record, and the operator's retry ends with the one request.
#[test]
fn c6_5_a_refund_asked_has_its_request_after_every_cut() {
    in_world(|| async {
        let ran = every_cut(
            "payments_refund_ask",
            refund_world,
            ask_into_the_void,
            ask_again_with_retry,
            asked_means_noted,
            requests_on_record,
        )
        .await;
        assert!(ran.runs >= 6, "{ran:?}");
    });
}

/// X-DELTA-OPS-CMD-32: the plan of `payments stop-mandate` names the mandate it stops (the old
/// code set `destructive` by hand and listed no target).
#[test]
fn x_delta_ops_cmd_32_the_stop_mandate_plan_names_the_mandate() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        seed_mandate(&ctl, &[(1, "paid", None), (2, "sepa_return", None)]).await;
        let plan = stop_mandate(&ctl, 2, true, true).await.unwrap();
        assert!(plan.is_destructive() && plan.dry_run, "{plan:?}");
        assert_eq!(plan.targets().len(), 1, "{:?}", plan.targets());
        assert_eq!(plan.targets()[0].kind, TargetKind::Database);
        assert!(
            plan.targets()[0].words.contains("mandate"),
            "{:?}",
            plan.targets()
        );
    });
}

/// A payment event's `reason`, as the table holds it.
async fn reason_of(ctl: &Ctl, id: i64) -> Option<String> {
    let rows = ctl
        .client
        .query("select reason from payment_events where id = ?", args![id])
        .await
        .unwrap();
    rows.first().and_then(|r| r.opt_str("reason"))
}

/// X-DELTA-NODE6-9: a late payment the operator served by hand had no decision that ended its page (`accept` takes a
/// reversal, `stop-mandate` a mandate; the one remedy of a late payment was the refund). `payments keep` records it on
/// the event - the word is none of the late words, so the watcher's count drops it - with the note, and an audit row.
/// Only a late `paid` event that still waits takes it: a payment nobody flagged, one decided already and a reversal
/// are refused and changed in nothing. The plan changes nothing; `show` offers the action for a late event only.
/// X-DELTA-NODE9-2: a SECOND payment takes it too, beside its word - the `action` column keeps the word the books
/// read, the `reason` holds the decision, and every reading of the event (`show`, the checkout's other events) says
/// the decision in the word's place.
#[test]
fn x_delta_node6_9_payments_keep_decides_one_late_payment_and_only_a_late_one() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let late = Late::Payment.as_str();
        let second = Late::SecondPayment.as_str();
        let kept_before = azlin_proto::payment_events::keep_action(Some("the first"));
        seed_mandate(
            &ctl,
            &[
                // booked before the late money: another money's, it answers nothing of it
                (1, "sepa_return", None),
                (2, "paid", Some(late)),
                (3, "paid", None),
                (4, "paid", Some(kept_before.as_str())),
                (5, "paid", Some(second)),
            ],
        )
        .await;
        let offers = |id: i64| {
            let ctl = &ctl;
            async move { show_doc(ctl, id).await.unwrap().actions }
        };
        for id in [2, 5] {
            assert!(offers(id).await.contains(&"keep".to_string()), "event {id}");
        }
        for id in [1, 3, 4] {
            assert!(
                !offers(id).await.contains(&"keep".to_string()),
                "event {id}"
            );
        }
        // the plan
        let plan = keep(&ctl, 2, Some("served by hand"), true, true)
            .await
            .unwrap();
        assert!(
            plan.dry_run && plan.steps.iter().any(|s| s.contains("kept")),
            "{plan:?}"
        );
        assert_eq!(
            action_of(&ctl, 2).await.as_deref(),
            Some(late),
            "a plan changes nothing"
        );
        // the decision
        let done = keep(&ctl, 2, Some("served by hand"), true, false)
            .await
            .unwrap();
        let said = azlin_proto::payment_events::keep_action(Some("served by hand"));
        assert_eq!(action_of(&ctl, 2).await.as_deref(), Some(said.as_str()));
        assert_eq!(done.result["action"], said.as_str());
        assert!(!offers(2).await.contains(&"keep".to_string()), "decided");
        let audit = ctl
            .client
            .query(
                "select detail from rollout_log where action = 'payments-keep'",
                vec![],
            )
            .await
            .unwrap();
        assert_eq!(audit.len(), 1, "one audit row");
        // refused, and nothing changes: not a late payment (a reversal, a payment nobody flagged) or decided already
        for id in [1, 2, 3, 4] {
            let before = action_of(&ctl, id).await;
            let refused = keep(&ctl, id, None, true, false)
                .await
                .expect_err("refused");
            assert!(
                format!("{refused:#}").contains(&format!("payment event {id}")),
                "{refused:#}"
            );
            assert_eq!(action_of(&ctl, id).await, before, "event {id}");
        }
        // X-DELTA-NODE9-2: the second payment: the plan says where the decision goes, and a plan changes nothing
        let plan = keep(&ctl, 5, Some("paid back by bank transfer"), true, true)
            .await
            .unwrap();
        assert!(
            plan.steps.iter().any(|s| s.contains("beside its word")),
            "{plan:?}"
        );
        assert_eq!(reason_of(&ctl, 5).await, None, "a plan changes nothing");
        // the decision is in its reason; the word the books read stays in its action
        let done = keep(&ctl, 5, Some("paid back by bank transfer"), true, false)
            .await
            .unwrap();
        let said = azlin_proto::payment_events::keep_action(Some("paid back by bank transfer"));
        assert_eq!(
            action_of(&ctl, 5).await.as_deref(),
            Some(second),
            "the word the books read stays"
        );
        assert_eq!(reason_of(&ctl, 5).await.as_deref(), Some(said.as_str()));
        assert_eq!(done.result["action"], said.as_str());
        // every reading says the decision in the word's place; the event is no late payment and no keep is offered
        let shown = show_doc(&ctl, 5).await.unwrap();
        assert_eq!(shown.event.action.as_deref(), Some(said.as_str()));
        assert!(!shown.actions.contains(&"keep".to_string()), "decided");
        assert!(
            show_text(&shown).contains(&format!("action: {said}")),
            "{}",
            show_text(&shown)
        );
        assert!(
            shown
                .checkout_events
                .iter()
                .any(|e| e.id == 5 && e.action.as_deref() == Some(said.as_str())),
            "the checkout's other events say it too: {:?}",
            shown.checkout_events
        );
        let refused = keep(&ctl, 5, None, true, false)
            .await
            .expect_err("decided already");
        assert!(
            format!("{refused:#}").contains("carries a decision already"),
            "{refused:#}"
        );
        assert_eq!(action_of(&ctl, 5).await.as_deref(), Some(second));
        // the shared statement, run against a decided event, changes no row (the race of two operators)
        for id in [2, 5] {
            let stmt = azlin_proto::payment_events::keep_stmt(id, None);
            assert_eq!(ctl.client.execute(&stmt.sql, stmt.args).await.unwrap(), 0);
        }
    });
}

/// X-DELTA-NODE9-1: `payments keep` and `payments show` took a late payment that a refund booked after it already
/// answers. Two late months, the refund of one payment's worth booked after both: it answers the FIRST (a refund
/// answers one payment's worth, in the order the payments were booked) and the page counts the second. Keeping the
/// answered first month changed one row, left the second as the only late event, and the same refund then covered
/// it: the page closed over a month that was neither refunded nor kept. `keep` and `show` read the page's own
/// reading now: the answered month is refused, in the plan as in the run, and the refusal names the one that waits.
#[test]
fn x_delta_node9_1_payments_keep_refuses_a_payment_a_refund_answers_and_names_the_one_that_waits() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let month = Late::Period.as_str();
        seed_mandate(
            &ctl,
            &[
                (1, "paid", Some(month)),
                (2, "paid", Some(month)),
                (3, "refund", None),
            ],
        )
        .await;
        assert_eq!(
            waiting_late(&ctl, "ck_1").await.unwrap(),
            vec![2],
            "the refund answers the first month, the second waits"
        );
        // `show` offers the decision for the month that waits only, and says which one waits for the other
        let answered = show_doc(&ctl, 1).await.unwrap();
        assert!(
            !answered.actions.contains(&"keep".to_string()),
            "{:?}",
            answered.actions
        );
        assert!(
            answered
                .notes
                .iter()
                .any(|n| n.contains("answered already") && n.contains("#2")),
            "{:?}",
            answered.notes
        );
        assert!(show_doc(&ctl, 2)
            .await
            .unwrap()
            .actions
            .contains(&"keep".to_string()));
        // the plan and the run both refuse the answered month, and change nothing
        for dry_run in [true, false] {
            let refused = keep(&ctl, 1, Some("served by hand"), true, dry_run)
                .await
                .expect_err("an answered payment takes no decision");
            let said = format!("{refused:#}");
            assert!(
                said.contains("answered already")
                    && said.contains("#2 is the one that still waits"),
                "{said}"
            );
            assert_eq!(action_of(&ctl, 1).await.as_deref(), Some(month));
        }
        // the statement itself, run on the answered month (the race of two operators), changes no row
        let stmt = azlin_proto::payment_events::keep_stmt(1, None);
        assert_eq!(ctl.client.execute(&stmt.sql, stmt.args).await.unwrap(), 0);
        // the one that waits takes the decision, and then none waits
        keep(&ctl, 2, Some("served by hand"), true, false)
            .await
            .unwrap();
        assert_eq!(waiting_late(&ctl, "ck_1").await.unwrap(), Vec::<i64>::new());
        // the answered month again: refused, and there is no payment left to name
        let refused = keep(&ctl, 1, None, true, false)
            .await
            .expect_err("answered");
        assert!(
            format!("{refused:#}").contains("no late payment of checkout ck_1 waits"),
            "{refused:#}"
        );
    });
}

/// X-DELTA-NODE9-2: the decision on a second payment is a prefix of its `reason`, and Rust (`is_late`, which `show` and
/// `keep` judge by) and SQL (the page's count and `keep`'s statement) read it alike: the same six texts, one late second
/// payment each, no refund anywhere - the Rust reading and the page's reading agree on every one of them.
#[test]
fn x_delta_node9_2_the_decision_in_a_reason_is_read_the_same_in_rust_and_in_sql() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let second = Late::SecondPayment.as_str();
        let kept = azlin_proto::payment_events::LATE_KEPT;
        seed_mandate(
            &ctl,
            &[
                (1, "paid", Some(second)),
                (2, "paid", Some(second)),
                (3, "paid", Some(second)),
                (4, "paid", Some(second)),
                (5, "paid", Some(second)),
                (6, "paid", Some(second)),
            ],
        )
        .await;
        let texts: [Option<String>; 6] = [
            None,
            Some(String::new()),
            Some(kept.to_string()),
            Some(azlin_proto::payment_events::keep_action(Some("a note"))),
            Some(format!("not {kept}")),
            Some(kept[..kept.len() - 1].to_string()),
        ];
        for (i, text) in texts.iter().enumerate() {
            ctl.client
                .execute(
                    "update payment_events set reason = ? where id = ?",
                    args![text.clone(), (i + 1) as i64],
                )
                .await
                .unwrap();
        }
        let waiting = waiting_late(&ctl, "ck_1").await.unwrap();
        assert_eq!(waiting, vec![1, 2, 5, 6], "the SQL reading");
        for (i, text) in texts.iter().enumerate() {
            let id = (i + 1) as i64;
            let event = show_doc(&ctl, id).await.unwrap().event;
            assert_eq!(
                is_late(&event),
                waiting.contains(&id),
                "event {id}, reason {text:?}: Rust and SQL disagree"
            );
            assert_eq!(
                is_late(&event),
                !azlin_proto::payment_events::kept_in(text.as_deref()),
                "event {id}, reason {text:?}"
            );
        }
    });
}
