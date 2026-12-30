//! `azctl payments cash`'s documents and rules, in memory (no Turso, no network).

use super::*;

const T: i64 = 1_791_255_600;
const KEY: &[u8] = b"cash-key-for-tests";

fn checkout_id() -> String {
    azlin_proto::random_id("ck_")
}

fn facts(id: &str, status: &str) -> CheckoutFacts {
    CheckoutFacts {
        id: id.to_string(),
        status: status.to_string(),
        method: tcash::METHOD.into(),
        tier: "100GB".into(),
        months: 12,
        amount_cents: 1188,
        created_at: azlin_proto::time::day_start(T),
        vat_country: Some("DE".into()),
    }
}

fn code(id: &str, amount: u32) -> String {
    tcash::activation_code(KEY, id, amount, "EUR").expect("a code")
}

#[test]
fn a_code_that_reads_is_shown_with_its_checkout_and_can_be_activated() {
    let id = checkout_id();
    let d = cash_doc(
        &code(&id, 1188),
        Some(KEY),
        Some(facts(&id, tcash::AWAITING)),
        T,
    );
    assert!(d.reads, "{d:?}");
    assert_eq!(d.checkout_id.as_deref(), Some(id.as_str()));
    assert_eq!(d.amount_cents, Some(1188));
    assert_eq!(d.currency.as_deref(), Some("EUR"));
    assert_eq!(d.mac, "ok");
    assert_eq!(d.amount_matches, Some(true));
    assert_eq!(d.status.as_deref(), Some(tcash::AWAITING));
    let expires = azlin_proto::time::day_start(T) + tcash::EXPIRES_SECS.to_i64();
    let want = azlin_proto::time::rfc3339(expires);
    assert_eq!(d.expires_at.as_deref(), Some(want.as_str()));
    assert!(d.can_activate, "{d:?}");
    assert!(d.problems.is_empty(), "{d:?}");
    // typed by hand, it is the same code
    let typed = code(&id, 1188).to_ascii_lowercase().replace('-', " ");
    let d2 = cash_doc(&typed, Some(KEY), Some(facts(&id, tcash::AWAITING)), T);
    assert_eq!(d2.checkout_id, d.checkout_id);
    assert!(d2.can_activate);
}

#[test]
fn a_typo_a_wrong_mac_an_unknown_checkout_or_another_amount_is_named() {
    let id = checkout_id();
    let good = code(&id, 1188);
    // a block left out
    let short = &good[..good.len() - 5];
    let d = cash_doc(short, Some(KEY), None, T);
    assert!(!d.reads && !d.can_activate, "{d:?}");
    assert!(d.error.is_some(), "{d:?}");
    // another server's key: the code reads but its MAC is wrong
    let d = cash_doc(
        &good,
        Some(b"another key"),
        Some(facts(&id, tcash::AWAITING)),
        T,
    );
    assert!(d.reads, "{d:?}");
    assert_eq!(d.mac, "wrong");
    assert!(!d.can_activate && !d.problems.is_empty(), "{d:?}");
    // no such checkout
    let d = cash_doc(&good, Some(KEY), None, T);
    assert!(!d.can_activate, "{d:?}");
    assert!(d.problems.iter().any(|p| p.contains("checkout")), "{d:?}");
    // a code for another amount than the checkout's price
    let other = code(&id, 500);
    let d = cash_doc(&other, Some(KEY), Some(facts(&id, tcash::AWAITING)), T);
    assert_eq!(d.amount_matches, Some(false));
    assert!(!d.can_activate, "{d:?}");
    // approved already, rejected, or past its 60 days
    for (status, at) in [
        ("approved", T),
        (tcash::REJECTED, T),
        (tcash::AWAITING, T + 61 * 86_400),
    ] {
        let d = cash_doc(&good, Some(KEY), Some(facts(&id, status)), at);
        assert!(!d.can_activate, "{status}: {d:?}");
        assert!(!d.problems.is_empty(), "{status}: {d:?}");
    }
    let late = cash_doc(
        &good,
        Some(KEY),
        Some(facts(&id, tcash::AWAITING)),
        T + 61 * 86_400,
    );
    assert_eq!(late.status.as_deref(), Some(tcash::EXPIRED));
}

#[test]
fn without_the_cash_key_the_mac_is_unchecked_and_nothing_is_activated() {
    let id = checkout_id();
    let d = cash_doc(&code(&id, 1188), None, Some(facts(&id, tcash::AWAITING)), T);
    assert!(d.reads, "{d:?}");
    assert_eq!(d.mac, "unchecked");
    assert!(!d.can_activate, "{d:?}");
    assert!(d.problems.iter().any(|p| p.contains("key")), "{d:?}");
}

#[test]
fn less_cash_than_the_price_is_activated_only_when_accepted() {
    let id = checkout_id();
    let d = cash_doc(
        &code(&id, 1188),
        Some(KEY),
        Some(facts(&id, tcash::AWAITING)),
        T,
    );
    assert_eq!(activation_refusal(&d, 1188, false), None);
    assert_eq!(activation_refusal(&d, 2000, false), None, "more is fine");
    assert!(activation_refusal(&d, 1000, false).is_some());
    assert_eq!(activation_refusal(&d, 1000, true), None, "--accept-short");
    assert!(activation_refusal(&d, 0, true).is_some(), "nothing arrived");
    assert!(activation_refusal(&d, -5, true).is_some());
    let wrong = cash_doc(
        &code(&id, 1188),
        Some(b"x"),
        Some(facts(&id, tcash::AWAITING)),
        T,
    );
    assert!(
        activation_refusal(&wrong, 1188, true).is_some(),
        "a code that does not check out"
    );
}

#[test]
fn the_paid_event_is_the_provider_s_and_says_what_arrived() {
    let id = checkout_id();
    let e = paid_event(&id, 1000, T, "n1");
    assert_eq!(e["event"], "paid");
    assert_eq!(e["checkout_id"], id.as_str());
    assert_eq!(e["amount_cents"], 1000);
    assert_eq!(e["created_at"], T);
    assert_eq!(e["provider_ref"], tcash::METHOD);
    assert_eq!(e["method"], tcash::METHOD);
    let event_id = e["event_id"].as_str().unwrap_or("");
    assert!(
        event_id.starts_with("cash-") && event_id.ends_with("n1"),
        "{e}"
    );
    assert_ne!(e["event_id"], paid_event(&id, 1000, T, "n2")["event_id"]);
    // the token server takes it signed with the webhook secret
    let body = e.to_string();
    let sig = azlin_token::payments::webhook_signature("whsec", body.as_bytes());
    let taken =
        azlin_token::payments::webhook_signature_ok(Some("whsec"), body.as_bytes(), Some(&sig));
    assert!(taken);
    assert_eq!(azlin_token::payments::webhook_event_time(&e), Some(T));
}

#[test]
fn a_rejection_reason_is_plain_and_short() {
    let ok = reason_ok("  the envelope held EUR 5, not EUR 11.88  ");
    assert_eq!(ok.as_deref(), Ok("the envelope held EUR 5, not EUR 11.88"));
    assert!(reason_ok("   ").is_err());
    assert!(reason_ok(&"x".repeat(301)).is_err());
    assert!(reason_ok(&"x".repeat(300)).is_ok());
    assert!(reason_ok("line one\nline two").is_err());
}

/// REVIEW28 C6-12: `cash list` ordered by age and cut at 500 kept the OLDEST - the checkouts that
/// had expired - and hid the newest waiting ones and their sum. It keeps the newest, says so, and
/// adds the sum of every checkout that can still arrive.
#[test]
fn c6_12_the_cash_list_keeps_the_newest_and_the_whole_sum() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let t = now();
        // 400 that can still arrive, 101 that waited past their 60 days
        let insert = "with recursive n(i) as (select 1 union all select i + 1 from n where i < 501) \
                      insert into checkouts(id, tier, method, months, amount_cents, status, created_at) \
                      select 'ck_' || i, '100GB', 'cash', 12, 1188, 'awaiting_cash', \
                      case when i <= 400 then ? - i * 100 else ? - 7776000 - i end from n";
        ctl.client.execute(insert, args![t, t]).await.unwrap();
        let doc = list(&ctl).await.unwrap();
        assert!(doc.truncated);
        assert_eq!(doc.total, 501);
        assert_eq!(
            doc.waiting.len(),
            400,
            "every checkout that can still arrive is shown"
        );
        assert_eq!(
            doc.expired.len(),
            100,
            "the oldest expired one is the one left out"
        );
        assert_eq!(doc.waiting_cents, 400 * 1188);
        assert!(
            doc.waiting
                .first()
                .is_some_and(|w| w.created_at < doc.waiting.last().unwrap().created_at),
            "shown the oldest first, as before"
        );
        let text = list_text(&doc);
        assert!(text.contains("showing the newest 500 of 501"), "{text}");
        // not cut: nothing said, and the sum is the shown rows'
        ctl.client
            .execute("delete from checkouts where id = 'ck_501'", vec![])
            .await
            .unwrap();
        let whole = list(&ctl).await.unwrap();
        assert!(!whole.truncated);
        assert_eq!(whole.total, 500);
        assert_eq!(whole.waiting_cents, 400 * 1188);
    });
}

// ---- through the database: reject is one transaction (REVIEW28 C6-8, C6-TS4) -------------------

/// A dev state folder whose cash key is [`KEY`], as the local stack makes it.
fn dev_state_with_the_cash_key(dir: &std::path::Path) {
    std::fs::write(dir.join(dev::CASH_KEY_FILE), "cash-key-for-tests\n").unwrap();
}

async fn seed_cash_checkout(ctl: &Ctl, id: &str) {
    ctl.apply_schema().await.unwrap();
    let sql = "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency) \
               values(?, '100GB', 'cash', 12, 1188, 'awaiting_cash', ?, 'EUR')";
    ctl.client.execute(sql, args![id, now()]).await.unwrap();
}

async fn status_in_db(ctl: &Ctl, id: &str) -> String {
    let rows = ctl
        .client
        .query("select status from checkouts where id = ?", args![id])
        .await
        .unwrap();
    rows.first().map(|r| r.str("status")).unwrap_or_default()
}

async fn reasons_of(ctl: &Ctl, id: &str) -> Vec<String> {
    let sql = "select reason from payment_events where checkout_id = ? and kind = ?";
    let rows = ctl
        .client
        .query(sql, args![id, tcash::REJECTED_EVENT])
        .await
        .unwrap();
    rows.iter().map(|r| r.str("reason")).collect()
}

/// REVIEW28 C6-8: `reject` flipped the checkout to `rejected` and then wrote the event that holds
/// the reason, as two statements. A failure of the second left a rejected checkout with no reason
/// on record, and a re-run was refused ("changed meanwhile"). One transaction: both or neither.
#[test]
fn c6_8_a_failed_reason_leaves_the_checkout_waiting() {
    let dir = tempfile::tempdir().unwrap();
    dev_state_with_the_cash_key(dir.path());
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let id = checkout_id();
        seed_cash_checkout(&ctl, &id).await;
        let letter = code(&id, 1188);
        let refuse = format!(
            "create trigger refuse_reason before insert on payment_events \
             when new.kind = '{}' begin select raise(abort, 'the reason is refused'); end",
            tcash::REJECTED_EVENT
        );
        ctl.client.execute(&refuse, vec![]).await.unwrap();
        let cfg = CtlConfig::default();
        let failed = reject(
            &ctl,
            &cfg,
            "dev",
            &letter,
            "the envelope was empty",
            true,
            false,
        )
        .await
        .expect_err("the event is refused");
        assert!(format!("{failed:#}").contains("refused"), "{failed:#}");
        assert_eq!(
            status_in_db(&ctl, &id).await,
            tcash::AWAITING,
            "the checkout was not flipped"
        );
        assert!(reasons_of(&ctl, &id).await.is_empty());
        // the same command, run again, finishes
        ctl.client
            .execute("drop trigger refuse_reason", vec![])
            .await
            .unwrap();
        let done = reject(
            &ctl,
            &cfg,
            "dev",
            &letter,
            "the envelope was empty",
            true,
            false,
        )
        .await
        .expect("a run again rejects it");
        assert!(done.done, "{done:?}");
        assert_eq!(status_in_db(&ctl, &id).await, tcash::REJECTED);
        assert_eq!(
            reasons_of(&ctl, &id).await,
            vec!["the envelope was empty".to_string()]
        );
        // rejected once: a second reject is refused and writes nothing
        let again = reject(&ctl, &cfg, "dev", &letter, "again", true, false)
            .await
            .expect_err("rejected already");
        assert!(
            format!("{again:#}").contains("rejected already"),
            "{again:#}"
        );
        assert_eq!(reasons_of(&ctl, &id).await.len(), 1);
    });
}

/// The plan reads and writes nothing; a code that does not check out is refused before anything is
/// written.
#[test]
fn c6_8_a_plan_and_a_refused_reject_write_nothing() {
    let dir = tempfile::tempdir().unwrap();
    dev_state_with_the_cash_key(dir.path());
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let id = checkout_id();
        seed_cash_checkout(&ctl, &id).await;
        let cfg = CtlConfig::default();
        let plan = reject(
            &ctl,
            &cfg,
            "dev",
            &code(&id, 1188),
            "not enough",
            true,
            true,
        )
        .await
        .expect("a plan");
        assert!(!plan.done && plan.dry_run, "{plan:?}");
        // a code of another server's key: its MAC does not check out
        let other = tcash::activation_code(b"another key", &id, 1188, "EUR").unwrap();
        let refused = reject(&ctl, &cfg, "dev", &other, "not enough", true, false)
            .await
            .expect_err("the MAC is wrong");
        assert!(format!("{refused:#}").contains("MAC"), "{refused:#}");
        assert_eq!(status_in_db(&ctl, &id).await, tcash::AWAITING);
        assert!(reasons_of(&ctl, &id).await.is_empty());
    });
}

// ---- cash activate, through the token server's webhook (REVIEW28 C6-TS4) -----------------------

use super::super::stub_http::{closed_port, Reply, StubServer};

/// `activate` posts ONE `paid` event of the checkout to the token server's provider webhook,
/// signed with the webhook secret, and only when the code checks out and the money arrived; the
/// plan posts nothing; a refusal of the server is an error; a checkout that is not approved
/// afterwards is said.
#[test]
fn c6_ts4_cash_activate_posts_the_signed_paid_event() {
    let dir = tempfile::tempdir().unwrap();
    dev_state_with_the_cash_key(dir.path());
    std::fs::write(
        dir.path().join(dev::WEBHOOK_SECRET_FILE),
        "whsec_cash_test_secret\n",
    )
    .unwrap();
    let refuse = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = refuse.clone();
    let server = StubServer::start(move |_| {
        if flag.load(std::sync::atomic::Ordering::SeqCst) {
            Reply::text(500, "the token server is down")
        } else {
            Reply::json(200, json!({ "ok": true }))
        }
    });
    let dev_json = dev::DevJson {
        token_url: server.base.clone(),
        ..dev::DevJson::default()
    };
    std::fs::write(
        dir.path().join("dev.json"),
        serde_json::to_vec(&dev_json).unwrap(),
    )
    .unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let id = checkout_id();
        seed_cash_checkout(&ctl, &id).await;
        let letter = code(&id, 1188);
        let cfg = CtlConfig::default();
        // less than the price, without --accept-short: refused, nothing posted
        let short = activate(&ctl, &cfg, "dev", &letter, 500, false, true, false)
            .await
            .expect_err("short");
        assert!(format!("{short:#}").contains("--accept-short"), "{short:#}");
        // the plan posts nothing either
        let plan = activate(&ctl, &cfg, "dev", &letter, 1188, false, true, true)
            .await
            .expect("a plan");
        assert!(plan.dry_run && !plan.done);
        assert!(server.seen().is_empty(), "{:?}", server.seen());
        // the token server refuses: an error that says what it answered
        refuse.store(true, std::sync::atomic::Ordering::SeqCst);
        let down = activate(&ctl, &cfg, "dev", &letter, 1188, false, true, false)
            .await
            .expect_err("the server answered 500");
        assert!(format!("{down:#}").contains("answered 500"), "{down:#}");
        assert_eq!(out::kind_of(&down), out::FAILED);
        refuse.store(false, std::sync::atomic::Ordering::SeqCst);
        // the run: one signed paid event for this checkout
        let before = server.seen().len();
        let done = activate(&ctl, &cfg, "dev", &letter, 1188, false, true, false)
            .await
            .expect("activated");
        assert!(done.done, "{done:?}");
        let seen = server.seen();
        assert_eq!(seen.len(), before + 1, "one more post");
        let post = seen.last().unwrap();
        assert_eq!(
            (post.method.as_str(), post.path.as_str()),
            ("POST", "/v1/webhook/provider")
        );
        let signature = post
            .header(&azlin_token::payments::SIGNATURE_HEADER.to_ascii_lowercase())
            .expect("signed");
        assert!(
            azlin_token::payments::webhook_signature_ok(
                Some("whsec_cash_test_secret"),
                &post.body,
                Some(signature)
            ),
            "the webhook secret signed it"
        );
        let event = post.json();
        assert_eq!(event["event"], "paid");
        assert_eq!(event["checkout_id"], id.as_str());
        assert_eq!(event["amount_cents"], 1188);
        assert_eq!(event["method"], tcash::METHOD);
        // the stand-in server approves nothing: the checkout is still waiting, and that is said
        assert!(
            done.warnings.iter().any(|w| w.contains("not approved")),
            "{:?}",
            done.warnings
        );
        assert_eq!(done.result["status"], tcash::AWAITING);
    });
}

// ---- cash reject through every cut (REVIEW28 C6-8; RF16) -----------------------------------------

use super::super::testing::cuts::{every_cut, in_world, Rig};

/// A cash checkout waiting for its money, and the code of its letter.
struct Letter {
    ctl: Ctl,
    id: String,
    code: String,
}

async fn letter_world(rig: &Rig) -> Letter {
    dev_state_with_the_cash_key(&dev::state_dir());
    let ctl = Ctl::with_token(&rig.url, None, "trial");
    let id = checkout_id();
    seed_cash_checkout(&ctl, &id).await;
    let code = code(&id, 1188);
    Letter { ctl, id, code }
}

async fn reject_the_letter(_: &Rig, w: &Letter) -> Result<(), String> {
    reject(
        &w.ctl,
        &CtlConfig::default(),
        "dev",
        &w.code,
        "the envelope was empty",
        true,
        false,
    )
    .await
    .map(|_| ())
    .map_err(|e| format!("{e:#}"))
}

/// The operator rejects it again after an answer that never came: a checkout rejected already is
/// refused, which is the end the first run reached.
async fn reject_the_letter_again(rig: &Rig, w: &Letter) -> Result<(), String> {
    match reject_the_letter(rig, w).await {
        Err(e) if e.contains("rejected already") => Ok(()),
        other => other,
    }
}

/// Rejected with its reason, or waiting with none: never one without the other.
async fn status_and_reason_agree(_: &Rig, w: &Letter) -> Result<(), String> {
    let status = status_in_db(&w.ctl, &w.id).await;
    let reasons = reasons_of(&w.ctl, &w.id).await.len();
    match (status.as_str(), reasons) {
        ("rejected", 1) | ("awaiting_cash", 0) => Ok(()),
        (s, n) => Err(format!(
            "the checkout is {s} and has {n} reason(s) on record"
        )),
    }
}

async fn status_and_reasons(_: &Rig, w: &Letter) -> String {
    format!(
        "{}, {} reason(s)",
        status_in_db(&w.ctl, &w.id).await,
        reasons_of(&w.ctl, &w.id).await.len()
    )
}

/// C6-8 through every request: the checkout and the reason that explains it are written together
/// or not at all, and a run again ends with both.
#[test]
fn c6_8_a_rejection_is_whole_after_every_cut() {
    in_world(|| async {
        let ran = every_cut(
            "cash_reject",
            letter_world,
            reject_the_letter,
            reject_the_letter_again,
            status_and_reason_agree,
            status_and_reasons,
        )
        .await;
        assert!(ran.runs >= 6, "{ran:?}");
    });
}

/// X-DELTA-OPS-CMD-32: the plan of `payments cash reject` names the checkout it rejects (the old
/// code set `destructive` by hand and listed no target).
#[test]
fn x_delta_ops_cmd_32_the_reject_plan_names_the_checkout() {
    let dir = tempfile::tempdir().unwrap();
    dev_state_with_the_cash_key(dir.path());
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let id = checkout_id();
        seed_cash_checkout(&ctl, &id).await;
        let cfg = CtlConfig::default();
        let plan = reject(
            &ctl,
            &cfg,
            "dev",
            &code(&id, 1188),
            "not enough",
            true,
            true,
        )
        .await
        .expect("a plan");
        assert!(plan.is_destructive() && plan.dry_run, "{plan:?}");
        assert_eq!(plan.targets().len(), 1, "{:?}", plan.targets());
        assert_eq!(plan.targets()[0].kind, TargetKind::Database);
        assert!(
            plan.targets()[0].words.contains(&id),
            "{:?}",
            plan.targets()
        );
    });
}

// ---- cash refund: a consumer's withdrawal of a cash purchase is bookable (MONEY2-12) ----------------

/// MONEY2-12 (the old code: no azctl command booked a cash refund - "refund it by hand" - and the
/// sale stayed in the sales journal and the VAT return, the checkout stayed approved and went on
/// issuing months): `cash refund` posts ONE signed `refund` event of the cents that go back to the
/// token server's provider webhook, the mirror of `activate`'s `paid`, only for a code that checks
/// out and names a cash checkout whose cash was booked, never for more than is left; the plan posts
/// nothing; `--amount` defaults to everything not refunded yet.
#[test]
fn x_delta_money2_12_cash_refund_posts_the_signed_refund_event() {
    let dir = tempfile::tempdir().unwrap();
    dev_state_with_the_cash_key(dir.path());
    std::fs::write(
        dir.path().join(dev::WEBHOOK_SECRET_FILE),
        "whsec_cash_test_secret\n",
    )
    .unwrap();
    let server = StubServer::start(|_| Reply::json(200, json!({ "ok": true })));
    let dev_json = dev::DevJson {
        token_url: server.base.clone(),
        ..dev::DevJson::default()
    };
    std::fs::write(
        dir.path().join("dev.json"),
        serde_json::to_vec(&dev_json).unwrap(),
    )
    .unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let id = checkout_id();
        seed_cash_checkout(&ctl, &id).await;
        let letter = code(&id, 1188);
        let cfg = CtlConfig::default();
        // no cash booked yet (the checkout still waits): nothing to refund, nothing posted
        let none = refund(
            &ctl,
            &cfg,
            "dev",
            &letter,
            Some(500),
            Said::Nothing,
            true,
            false,
        )
        .await
        .expect_err("no cash was booked");
        assert!(
            format!("{none:#}").contains("nothing to refund"),
            "{none:#}"
        );
        // the cash was activated: approved, one `paid` event of the 1188 counted
        ctl.client
            .execute(
                "update checkouts set status = 'approved' where id = ?",
                args![id.clone()],
            )
            .await
            .unwrap();
        ctl.client
            .execute(
                "insert into payment_events(at, checkout_id, kind, amount_cents) values(?, ?, 'paid', 1188)",
                args![azlin_proto::time::day_start(now()), id.clone()],
            )
            .await
            .unwrap();
        // more than was paid: refused
        let over = refund(
            &ctl,
            &cfg,
            "dev",
            &letter,
            Some(2000),
            Said::Nothing,
            true,
            false,
        )
        .await
        .expect_err("more than is left");
        assert!(format!("{over:#}").contains("left to refund"), "{over:#}");
        // a code that does not check out: refused
        let other = tcash::activation_code(b"another key", &id, 1188, "EUR").unwrap();
        let wrong = refund(
            &ctl,
            &cfg,
            "dev",
            &other,
            Some(500),
            Said::Nothing,
            true,
            false,
        )
        .await
        .expect_err("the MAC is wrong");
        assert!(format!("{wrong:#}").contains("MAC"), "{wrong:#}");
        // a code that does not read names no checkout: refused, nothing asked of the database
        let garbage = refund(
            &ctl,
            &cfg,
            "dev",
            "AZC1-AAAA",
            Some(500),
            Said::Nothing,
            true,
            false,
        )
        .await
        .expect_err("does not read");
        assert!(
            format!("{garbage:#}").contains("does not read"),
            "{garbage:#}"
        );
        // the plan posts nothing
        let plan = refund(
            &ctl,
            &cfg,
            "dev",
            &letter,
            Some(500),
            Said::Nothing,
            true,
            true,
        )
        .await
        .expect("a plan");
        assert!(plan.dry_run && !plan.done, "{plan:?}");
        assert!(server.seen().is_empty(), "{:?}", server.seen());
        // the run: one signed refund event of the 500
        let done = refund(
            &ctl,
            &cfg,
            "dev",
            &letter,
            Some(500),
            Said::Nothing,
            true,
            false,
        )
        .await
        .expect("booked");
        assert!(done.done, "{done:?}");
        let seen = server.seen();
        assert_eq!(seen.len(), 1, "one post: {seen:?}");
        let post = &seen[0];
        assert_eq!(
            (post.method.as_str(), post.path.as_str()),
            ("POST", "/v1/webhook/provider")
        );
        let signature = post
            .header(&azlin_token::payments::SIGNATURE_HEADER.to_ascii_lowercase())
            .expect("signed");
        assert!(
            azlin_token::payments::webhook_signature_ok(
                Some("whsec_cash_test_secret"),
                &post.body,
                Some(signature)
            ),
            "the webhook secret signed it"
        );
        let event = post.json();
        assert_eq!(event["event"], "refund");
        assert_eq!(event["checkout_id"], id.as_str());
        assert_eq!(event["amount_cents"], 500);
        assert_eq!(event["method"], tcash::METHOD);
        // no --amount: the order ends, and it came with a drive that has a free month, so where is asked first
        let unsaid = refund(&ctl, &cfg, "dev", &letter, None, Said::Nothing, true, false)
            .await
            .expect_err("where does it end?");
        assert!(
            format!("{unsaid:#}").contains("--account none"),
            "{unsaid:#}"
        );
        // an order that gave nothing has nothing to end: everything not refunded yet (the stand-in books
        // nothing, so all 1188)
        gave_nothing(&ctl).await;
        refund(&ctl, &cfg, "dev", &letter, None, Said::Nothing, true, false)
            .await
            .expect("booked");
        let last = server.seen().pop().expect("a second post");
        assert_eq!(last.json()["amount_cents"], 1188);
    });
}

/// The event and the refusal are pure: a refund event is the provider's shape, its id the books'
/// (the same decision on the same books is the same event, another cents or other books another
/// one), and the refusal names what is left.
#[test]
fn a_refund_event_is_the_books_decision_and_the_refusal_names_what_is_left() {
    let id = checkout_id();
    let a = refund_event(&id, 0, 500, azlin_proto::units::UnixSecs::new(T));
    assert_eq!(
        (a["event"].as_str(), a["amount_cents"].as_i64()),
        (Some("refund"), Some(500))
    );
    // the same decision on the same books, a minute later: the same event (MONEY3-2)
    let again = refund_event(&id, 0, 500, azlin_proto::units::UnixSecs::new(T + 60));
    assert_eq!(a["event_id"], again["event_id"]);
    assert_eq!(a["provider_ref"], again["provider_ref"]);
    assert_eq!(
        a["event_id"], a["provider_ref"],
        "one id, as the books name it"
    );
    // other books (a refund booked in between), other cents: other events
    let on_top = refund_event(&id, 500, 500, azlin_proto::units::UnixSecs::new(T));
    assert_ne!(a["event_id"], on_top["event_id"]);
    let other_cents = refund_event(&id, 0, 501, azlin_proto::units::UnixSecs::new(T));
    assert_ne!(a["event_id"], other_cents["event_id"]);
    let doc = cash_doc(&code(&id, 1188), Some(KEY), Some(facts(&id, "approved")), T);
    assert_eq!(refund_refusal(&doc, 1188, 0, 1188), None);
    assert_eq!(refund_refusal(&doc, 1188, 600, 588), None, "the rest");
    let why = refund_refusal(&doc, 1188, 600, 600).expect("more than is left");
    assert!(why.contains("left to refund"), "{why}");
    assert!(
        refund_refusal(&doc, 1188, 0, 0).is_some(),
        "nothing goes back"
    );
    assert!(refund_refusal(&doc, 0, 0, 100).is_some(), "no cash booked");
}

// ---- MONEY3-2: a cash refund is judged by the books, once --------------------------------------------

/// A dev state folder for a cash command that posts to `token_url`: the cash key, the webhook
/// secret and the token server's address.
fn dev_state_posting_to(dir: &std::path::Path, token_url: &str) {
    dev_state_with_the_cash_key(dir);
    std::fs::write(
        dir.join(dev::WEBHOOK_SECRET_FILE),
        "whsec_cash_test_secret\n",
    )
    .unwrap();
    let dev_json = dev::DevJson {
        token_url: token_url.to_string(),
        ..dev::DevJson::default()
    };
    std::fs::write(dir.join("dev.json"), serde_json::to_vec(&dev_json).unwrap()).unwrap();
}

/// The cash checkout `id` activated for `paid` cents (its books: approved, one `paid` event).
async fn approved_cash(ctl: &Ctl, id: &str, paid: i64) {
    seed_cash_checkout(ctl, id).await;
    ctl.client
        .execute(
            "update checkouts set status = 'approved' where id = ?",
            args![id],
        )
        .await
        .unwrap();
    ctl.client
        .execute(
            "insert into payment_events(at, checkout_id, kind, amount_cents) values(?, ?, 'paid', ?)",
            args![azlin_proto::time::day_start(now()), id, paid],
        )
        .await
        .unwrap();
}

/// MONEY3-2 (the old code: `event_id` and `provider_ref` came from a fresh nonce every run, so a run
/// whose answer was lost and that was run again was a second event): the token server booked the
/// refund and its answer was lost (a 502 of the front); the operator runs the same decision again
/// on the same books, and it is the same event - the server's `webhook_seen` makes it nothing -
/// so ONE refund is booked. The first run's words say the refund may be booked and where to look.
#[test]
fn x_delta_money3_2_a_cash_refund_run_again_after_a_lost_answer_is_the_same_event() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let dir = tempfile::tempdir().unwrap();
    // the token server: it books each event id once, and the answer of its first reply is lost
    let booked = Arc::new(Mutex::new(Vec::<String>::new()));
    let first = Arc::new(AtomicBool::new(true));
    let (book, lose) = (booked.clone(), first.clone());
    let server = StubServer::start(move |seen| {
        let id = seen.json()["event_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let mut taken = book.lock().unwrap();
        let duplicate = taken.contains(&id);
        if !duplicate {
            taken.push(id);
        }
        if lose.swap(false, Ordering::SeqCst) {
            Reply::text(502, "bad gateway")
        } else {
            Reply::json(200, json!({ "ok": true, "duplicate": duplicate }))
        }
    });
    dev_state_posting_to(dir.path(), &server.base);
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let id = checkout_id();
        approved_cash(&ctl, &id, 1188).await;
        let letter = code(&id, 1188);
        let cfg = CtlConfig::default();
        let lost = refund(
            &ctl,
            &cfg,
            "dev",
            &letter,
            Some(500),
            Said::Nothing,
            true,
            false,
        )
        .await
        .expect_err("the answer was lost");
        let said = format!("{lost:#}");
        assert!(said.contains("may be booked"), "{said}");
        assert!(said.contains("payments list"), "{said}");
        // the same decision on the same books
        refund(
            &ctl,
            &cfg,
            "dev",
            &letter,
            Some(500),
            Said::Nothing,
            true,
            false,
        )
        .await
        .expect("answered");
        let seen = server.seen();
        assert_eq!(seen.len(), 2, "two posts");
        assert_eq!(
            seen[0].json()["event_id"],
            seen[1].json()["event_id"],
            "a run is a new event every time"
        );
        assert_eq!(
            seen[0].json()["provider_ref"],
            seen[1].json()["provider_ref"]
        );
        assert_eq!(
            booked.lock().unwrap().len(),
            1,
            "the refund was booked twice"
        );
        assert_eq!(
            seen[0].json()["event_id"],
            refund_ref(&id, 0, 500).as_str(),
            "the books' id"
        );
    });
}

/// MONEY3-2: a failed post says whether the refund may be booked. A 5xx of the server or its front,
/// and a connection that went in and was cut (a timeout is the same kind of end), may be the answer to
/// an event the server wrote: the sentence says so and where to look. A server that refused (409),
/// and a connection that never opened (nothing listens), booked nothing, and say nothing of the sort.
#[test]
fn x_delta_money3_2_a_failed_post_says_whether_the_refund_may_be_booked() {
    use std::io::Read;
    let dir = tempfile::tempdir().unwrap();
    let answer = std::sync::Arc::new(std::sync::Mutex::new((502u16, "bad gateway".to_string())));
    let said = answer.clone();
    let server = StubServer::start(move |_| {
        let (status, text) = said.lock().unwrap().clone();
        Reply::text(status, &text)
    });
    // a server that takes the request and hangs up without a word
    let hangs_up = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let hung = format!("http://{}", hangs_up.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in hangs_up.incoming().flatten() {
            let mut buf = [0u8; 8192];
            let _ = stream.read(&mut buf);
        }
    });
    // an address nothing listens on (not a port a listener just let go of: a program another test
    // starts meanwhile inherits that socket and the port keeps listening in it, X-C5B-1)
    let closed = format!("http://127.0.0.1:{}", closed_port());
    let state = dir.path().to_path_buf();
    dev_state_posting_to(dir.path(), &server.base);
    let base = server.base.clone();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let id = checkout_id();
        approved_cash(&ctl, &id, 1188).await;
        let letter = code(&id, 1188);
        let cfg = CtlConfig::default();
        let run = |url: String| {
            let (state, ctl, letter, cfg) = (state.clone(), &ctl, letter.clone(), &cfg);
            async move {
                dev_state_posting_to(&state, &url);
                let e = refund(
                    ctl,
                    cfg,
                    "dev",
                    &letter,
                    Some(500),
                    Said::Nothing,
                    true,
                    false,
                )
                .await
                .expect_err("the post failed");
                (out::kind_of(&e), format!("{e:#}"))
            }
        };
        let (kind, text) = run(base.clone()).await;
        assert_eq!(kind, out::FAILED, "{text}");
        assert!(
            text.contains("answered 502") && text.contains("may be booked"),
            "{text}"
        );
        *answer.lock().unwrap() = (409, "{\"error\":\"refund_over_paid\"}".to_string());
        let (kind, text) = run(base).await;
        assert_eq!(kind, out::FAILED, "{text}");
        assert!(text.contains("refund_over_paid"), "{text}");
        assert!(
            !text.contains("may be booked"),
            "a refusal booked nothing: {text}"
        );
        let (kind, text) = run(hung).await;
        assert_eq!(kind, out::UNREACHABLE, "{text}");
        assert!(text.contains("may be booked"), "a cut connection: {text}");
        let (kind, text) = run(closed).await;
        assert_eq!(kind, out::UNREACHABLE, "{text}");
        assert!(!text.contains("may be booked"), "nothing was sent: {text}");
    });
}

/// MONEY3-2: after a run whose answer was lost and that DID book, the books hold a refund of the same
/// cents on top of exactly the books this one would sit on - a second refund of those cents and a
/// repeat of that run are the same command line, and only the operator knows which. The plan says so
/// (a warning) and names the refund; `--yes` never books it (refused, nothing posted); another
/// cents books as before, its id on top of what is refunded.
#[test]
fn x_delta_money3_2_a_refund_that_looks_like_the_run_before_it_is_not_booked_on_yes() {
    let dir = tempfile::tempdir().unwrap();
    let server = StubServer::start(|_| Reply::json(200, json!({ "ok": true })));
    dev_state_posting_to(dir.path(), &server.base);
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let id = checkout_id();
        approved_cash(&ctl, &id, 1188).await;
        // the earlier run booked its refund of 500 (its answer was lost)
        ctl.client
            .execute(
                "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values(50, ?, ?, 'refund', 500, ?)",
                args![azlin_proto::time::day_start(now()), id.clone(), refund_ref(&id, 0, 500)],
            )
            .await
            .unwrap();
        let letter = code(&id, 1188);
        let cfg = CtlConfig::default();
        let plan = refund(
            &ctl,
            &cfg,
            "dev",
            &letter,
            Some(500),
            Said::Nothing,
            true,
            true,
        )
        .await
        .expect("a plan");
        assert!(
            plan.warnings
                .iter()
                .any(|w| w.contains("payment event #50") && w.contains("IS the refund")),
            "{:?}",
            plan.warnings
        );
        let refused = refund(
            &ctl,
            &cfg,
            "dev",
            &letter,
            Some(500),
            Said::Nothing,
            true,
            false,
        )
        .await
        .expect_err("the same cents on top of the run before");
        assert_eq!(out::kind_of(&refused), out::REFUSED);
        let said = format!("{refused:#}");
        assert!(
            said.contains("#50") && said.contains("without --yes"),
            "{said}"
        );
        assert!(server.seen().is_empty(), "{:?}", server.seen());
        // other cents are another decision: booked, on top of the 500
        refund(
            &ctl,
            &cfg,
            "dev",
            &letter,
            Some(300),
            Said::Nothing,
            true,
            false,
        )
        .await
        .expect("booked");
        let seen = server.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].json()["event_id"],
            refund_ref(&id, 500, 300).as_str()
        );
        assert_eq!(seen[0].json()["amount_cents"], 300);
    });
}

/// The orders came without a drive and gave no month yet: a refund of them ends nothing.
async fn gave_nothing(ctl: &Ctl) {
    ctl.client
        .execute("update checkouts set tokens_only = 1", vec![])
        .await
        .unwrap();
}

/// MONEY3-2 (c), K24: the plan's sentence is the server's rule, read from the books by the same
/// expressions. An activation accepted short (500 of 1188) is reversed by a refund of the 500 that
/// were paid; and the correction of a chargeback that did not stand is no cash that can go back (the
/// old sums took it for 1188 more, so the default refund was 2376 of 1188 paid).
#[test]
fn x_delta_money3_2_the_plan_reverses_by_the_servers_rule_and_counts_cash_paid_once() {
    let dir = tempfile::tempdir().unwrap();
    let server = StubServer::start(|_| Reply::json(200, json!({ "ok": true })));
    dev_state_posting_to(dir.path(), &server.base);
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        let cfg = CtlConfig::default();
        // accepted short: 500 of 1188
        let short = checkout_id();
        approved_cash(&ctl, &short, 500).await;
        gave_nothing(&ctl).await;
        let plan = refund(
            &ctl,
            &cfg,
            "dev",
            &code(&short, 1188),
            None,
            Said::Nothing,
            true,
            true,
        )
        .await
        .expect("a plan");
        assert_eq!(plan.details["refund_cents"], 500, "{:?}", plan.details);
        assert_eq!(plan.details["paid_cents"], 500);
        assert!(
            plan.steps.iter().any(|s| s.contains("end order")),
            "{:?}",
            plan.steps
        );
        let part = refund(
            &ctl,
            &cfg,
            "dev",
            &code(&short, 1188),
            Some(200),
            Said::Nothing,
            true,
            true,
        )
        .await
        .expect("a plan");
        assert!(
            part.steps.iter().any(|s| s.contains("stays paid")),
            "{:?}",
            part.steps
        );
        // a chargeback booked and restored: its correction is a `paid` event, not more cash
        let restored = checkout_id();
        approved_cash(&ctl, &restored, 1188).await;
        gave_nothing(&ctl).await;
        ctl.client
            .execute(
                "insert into payment_events(id, at, checkout_id, kind, amount_cents, provider_ref) values(100, ?, ?, 'chargeback', 1188, 'cb-1')",
                args![azlin_proto::time::day_start(now()), restored.clone()],
            )
            .await
            .unwrap();
        ctl.client
            .execute(
                "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref, action) values(?, ?, 'paid', 1188, 'restore:100', ?)",
                args![azlin_proto::time::day_start(now()), restored.clone(), azlin_token::payments::RESTORED_RETURN],
            )
            .await
            .unwrap();
        let plan = refund(
            &ctl,
            &cfg,
            "dev",
            &code(&restored, 1188),
            None,
            Said::Nothing,
            true,
            true,
        )
        .await
        .expect("a plan");
        assert_eq!(
            plan.details["refund_cents"], 1188,
            "the correction of a chargeback was refundable cash: {:?}",
            plan.details
        );
        assert!(server.seen().is_empty(), "plans post nothing");
    });
}
