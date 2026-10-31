//! Redeeming a period token: the spend and the month it buys are one change, the month is
//! counted by the database from the row as it stands, a banned drive spends nothing, and the
//! same token presented again by the same drive gets the same answer.

use super::*;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, rows, T};
use crate::tests::{ready, scripted_failing, Row};

/// One issuer key for every test here: generating an RSA key is slow.
fn issuer() -> &'static Issuer {
    static ISSUER: std::sync::OnceLock<Issuer> = std::sync::OnceLock::new();
    ISSUER.get_or_init(|| Issuer::generate().expect("an issuer key"))
}

/// A valid 100GB/2026 token, as AzDrive presents it: the redeem body.
fn token() -> J {
    let pem = issuer().public_pem().unwrap();
    let (tok, blinded) = client_blind(&pem, "100GB", 2026).unwrap();
    let raw = azlin_proto::b64_decode(&blinded).unwrap();
    let blind_sig = issuer().sk.blind_sign(&raw).unwrap();
    let (sig, randomizer) =
        client_finalize(&pem, "100GB", 2026, &tok, &azlin_proto::b64(&blind_sig)).unwrap();
    json!({"tier": "100GB", "year": 2026, "nonce": tok.nonce_hex, "signature": sig, "randomizer": randomizer})
}

/// Drive `d_x` with its owner's family, the issuer's public key, and the new period end.
fn answers(until: i64) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = rows("m_owner", false);
    let pem = issuer().public_pem().unwrap();
    a.push((
        "from issuer_keys where",
        vec![vec![("pubkey_pem", json!(pem))]],
    ));
    a.push((
        "select period_until from drives where id",
        vec![vec![("period_until", json!(until))]],
    ));
    a
}

fn redeem(body: &J) -> Request {
    call("POST", "/v1/drives/d_x/redeem", &body.to_string())
}

fn spent(committed: &std::sync::Mutex<Vec<String>>) -> bool {
    committed
        .lock()
        .unwrap()
        .iter()
        .any(|q| q.contains("into period_tokens"))
}

fn extended(committed: &std::sync::Mutex<Vec<String>>) -> bool {
    committed
        .lock()
        .unwrap()
        .iter()
        .any(|q| q.starts_with("update drives set period_until"))
}

#[test]
fn a_redeemed_token_extends_the_period_and_is_spent_in_the_same_change() {
    let until = T + 61 * 86_400;
    let (svc, _, _, committed) = scripted_failing(answers(until), vec![]);
    let r = ready(svc.handle(redeem(&token()), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        body_of(&r)["period_until"],
        json!(azlin_proto::time::rfc3339(until))
    );
    assert!(spent(&committed) && extended(&committed));
}

/// The customer's retry presents the same token: a failure after the spend must not leave it
/// spent with no month granted.
#[test]
fn a_failure_while_the_month_is_granted_leaves_the_token_unspent() {
    let (svc, _, _, committed) =
        scripted_failing(answers(T), vec!["update drives set period_until"]);
    let r = ready(svc.handle(redeem(&token()), T));
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert!(!spent(&committed), "{:#?}", committed.lock().unwrap());
    assert!(!extended(&committed));
}

/// Two tokens redeemed at once both count: the new end is computed by the database from the
/// row as it is when the statement runs, never written as a value read before.
#[test]
fn the_month_is_added_by_the_database_not_written_as_a_value_read_earlier() {
    let (svc, _, sent, _) = scripted_failing(answers(T), vec![]);
    let r = ready(svc.handle(redeem(&token()), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let sent = sent.lock().unwrap();
    let update = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .is_some_and(|q| q.starts_with("update drives set period_until"))
        })
        .expect("the extension");
    let sql = update["sql"].as_str().unwrap();
    // computed from the row as it stands: from tomorrow for a lapsed drive, from its old period
    // end for a locked one (whose time kept unpaid is paid first)
    assert!(
        sql.contains("else max(coalesce(period_until, 0), ?) end + ?"),
        "{sql}"
    );
    assert!(
        sql.contains(
            "when status in ('archived', 'restore_pending') then coalesce(period_until, 0)"
        ),
        "{sql}"
    );
    let tomorrow = azlin_proto::time::day_start(T) + 86_400;
    assert_eq!(update["args"][0]["value"], json!(tomorrow.to_string()));
    assert_eq!(
        update["args"][1]["value"],
        json!("2592000"),
        "a month of 30 days"
    );
}

#[test]
fn a_banned_drive_spends_no_token() {
    let mut a = answers(T);
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let reason = "reported";
    let ban_until = T + 86_400;
    let mac = azlin_proto::rowsig::row_mac(
        &master,
        &azlin_proto::rowsig::ban_msg("d_x", reason, ban_until),
    );
    a.insert(
        0,
        (
            "from drives d",
            vec![vec![
                ("id", json!("d_x")),
                ("bucket", json!("d-x")),
                ("block_id", json!(1)),
                ("tier", json!("100GB")),
                ("quota_bytes", json!(1)),
                ("status", json!("active")),
                ("period_until", json!(T + 30 * 86_400)),
                ("lockdown_pending_until", json!(null)),
                ("ban_reason", json!(reason)),
                ("ban_until", json!(ban_until)),
                ("ban_mac", json!(mac)),
            ]],
        ),
    );
    let (svc, _, _, committed) = scripted_failing(a, vec![]);
    let r = ready(svc.handle(redeem(&token()), T));
    assert_eq!(r.status, 403, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "drive_banned");
    assert!(!spent(&committed) && !extended(&committed));
}

/// A lost answer is retried with the same token: the drive that redeemed it gets the same 200,
/// naming the period as it stands (no time is kept per token), and nothing is added twice; any
/// other drive is refused.
#[test]
fn the_same_token_again_from_the_same_drive_answers_the_same_200() {
    let until = T + 45 * 86_400;
    let earlier = |drive: &str| -> Row { vec![("drive", json!(drive))] };
    let body = token();
    // the nonce is already spent: the insert meets its primary key
    let mut a = answers(until);
    a.insert(
        0,
        ("from period_tokens where nonce_hash", vec![earlier("d_x")]),
    );
    let (svc, _, _, committed) = scripted_failing(a, vec!["into period_tokens"]);
    let r = ready(svc.handle(redeem(&body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        body_of(&r)["period_until"],
        json!(azlin_proto::time::rfc3339(until))
    );
    assert!(!extended(&committed), "the month is not added twice");

    let mut a = answers(T);
    a.insert(
        0,
        (
            "from period_tokens where nonce_hash",
            vec![earlier("d_other")],
        ),
    );
    let (svc, _, _, _) = scripted_failing(a, vec!["into period_tokens"]);
    let r = ready(svc.handle(redeem(&body), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "token_used");
}

/// A voucher redeemed beside a token adds its days to the row as it stands too: the two never
/// overwrite each other.
#[test]
fn a_voucher_s_days_are_added_by_the_database_too() {
    let voucher: Row = vec![
        ("tier", json!(null)),
        ("months", json!(1)),
        ("value_cents", json!(0)),
        ("redeemed", json!(0)),
        ("voided", json!(0)),
    ];
    let body = json!({"code": azlin_proto::voucher::generate(), "drive_id": "d_x"}).to_string();
    let until = T + 75 * 86_400;
    let mut a = answers(until);
    a.push(("from vouchers where code_hash", vec![voucher]));
    let (svc, _, sent, _) = scripted_failing(a, vec![]);
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        body_of(&r)["period_until"],
        json!(azlin_proto::time::rfc3339(until))
    );
    let sent = sent.lock().unwrap();
    let update = sent
        .iter()
        .filter_map(|s| s["sql"].as_str())
        .find(|q| q.starts_with("update drives set period_until"))
        .expect("the extension");
    assert!(
        update.contains("else max(coalesce(period_until, 0), ?) end + ?"),
        "{update}"
    );
}

/// K10: the well-known test vouchers (`AZLIN-TEST-1M`, `AZLIN-TEST-EUR10`) redeem only on a dev
/// server; on any other they are codes like the rest, looked up and unknown: 400 voucher_invalid
/// and no day added.
#[test]
fn k10_the_test_vouchers_are_invalid_on_a_server_that_is_no_dev_server() {
    for code in [
        azlin_proto::voucher::TEST_ONE_MONTH,
        azlin_proto::voucher::TEST_EUR10,
        "azlin-test-1m",
    ] {
        let body = json!({"code": code, "drive_id": "d_x"}).to_string();
        let (svc, _, sent, _) = scripted_failing(answers(T + 75 * 86_400), vec![]);
        assert!(!svc.config().dev, "the scripted server is no dev server");
        let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
        assert_eq!(r.status, 400, "{code}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "voucher_invalid", "{code}");
        let sent = sent.lock().unwrap();
        let sql: Vec<&str> = sent.iter().filter_map(|s| s["sql"].as_str()).collect();
        assert!(
            !sql.iter()
                .any(|q| q.starts_with("update drives set period_until")),
            "{code}: no day added: {sql:?}"
        );
    }
}

/// K10 (TESTREVIEW27): a token server started with its dev switch on (`DEV=1`) whose clients
/// reach it at a public address gets no dev switch from `Service::new`: the test vouchers are
/// unknown codes there, 400 and no day added. At a loopback address the same server redeems
/// them (the positive control).
#[test]
fn k10_a_server_with_dev_on_a_public_base_url_refuses_the_test_vouchers() {
    let body = json!({"code": azlin_proto::voucher::TEST_ONE_MONTH, "drive_id": "d_x"}).to_string();
    for (base, dev_left_on) in [
        ("https://token.azlin.io", false),
        ("http://127.0.0.1:8081", true),
    ] {
        let db = crate::tests::Scripted::new(answers(T + 75 * 86_400));
        let sent = db.sent.clone();
        let mut cfg = crate::tests::service(false).config();
        cfg.dev = true;
        cfg.base_url = base.into();
        assert_eq!(
            crate::dev_refusal(cfg.dev, &cfg.base_url).is_some(),
            !dev_left_on,
            "a Worker or a native server with this config does not start: {base}"
        );
        let svc = Service::new(
            azlin_proto::hrana::Client::new(db, "http://127.0.0.1:1", None),
            cfg,
        );
        assert_eq!(svc.config().dev, dev_left_on, "{base}");
        let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
        let added = sent
            .lock()
            .unwrap()
            .iter()
            .filter_map(|s| s["sql"].as_str())
            .any(|q| q.starts_with("update drives set period_until"));
        if dev_left_on {
            assert_eq!(r.status, 200, "{base}: {}", body_of(&r));
            assert!(added, "{base}: the month is added");
        } else {
            assert_eq!(r.status, 400, "{base}: {}", body_of(&r));
            assert_eq!(body_of(&r)["error"], "voucher_invalid");
            assert!(!added, "{base}: no day added");
        }
    }
}

/// A real voucher code on `d_x`, not redeemed yet, and what the database answers for it.
fn voucher_answers(until: i64) -> (String, Vec<(&'static str, Vec<Row>)>) {
    let code = azlin_proto::voucher::generate();
    let voucher: Row = vec![
        ("tier", json!(null)),
        ("months", json!(1)),
        ("value_cents", json!(0)),
        ("redeemed", json!(0)),
        ("voided", json!(0)),
    ];
    let mut a = answers(until);
    a.push(("from vouchers where code_hash", vec![voucher]));
    (code, a)
}

fn voucher_on_drive(code: &str, key: Option<&str>) -> Request {
    let body = json!({"code": code, "drive_id": "d_x"}).to_string();
    let r = call("POST", "/v1/vouchers/redeem", &body);
    match key {
        Some(key) => crate::grant_tests::keyed(r, key),
        None => r,
    }
}

/// The voucher is spent in the same change that adds its days: a failure in between leaves it
/// unspent, nothing to give back afterwards (a give-back that fails too would lose it).
#[test]
fn a_voucher_whose_days_cannot_be_added_stays_unspent() {
    let (code, a) = voucher_answers(T);
    let (svc, _, _, committed) = scripted_failing(a, vec!["update drives set period_until"]);
    let r = ready(svc.handle(voucher_on_drive(&code, None), T));
    assert_eq!(r.status, 503, "{}", body_of(&r));
    let committed = committed.lock().unwrap();
    assert!(
        !committed
            .iter()
            .any(|q| q.contains("update vouchers set redeemed = 1")),
        "{committed:#?}"
    );
}

/// A voucher whose answer was lost is asked again with the same key: the same days, the period as
/// it stands, nothing spent or added twice - not "this voucher is not valid".
#[test]
fn a_voucher_asked_again_with_its_key_gets_its_first_answer() {
    use crate::grant_tests::{kept_row, run, wrote, KEY};
    let until = T + 60 * 86_400;
    let (code, a) = voucher_answers(until);
    let (r, first) = run(a, None, voucher_on_drive(&code, Some(KEY)), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["days_added"], 30);
    assert!(
        wrote(&first, "insert into idempotent_answers"),
        "the answer is kept with the spend"
    );
    // the voucher is spent now: its lookup finds it redeemed
    let (_, mut a) = voucher_answers(until + 86_400);
    a.retain(|(needle, _)| *needle != "from vouchers where code_hash");
    a.insert(0, ("from idempotent_answers where", vec![kept_row(&first)]));
    let (r, again) = run(a, None, voucher_on_drive(&code, Some(KEY)), T + 60);
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert_eq!(body["days_added"], 30, "{body}");
    assert_eq!(
        body["period_until"],
        json!(azlin_proto::time::rfc3339(until + 86_400)),
        "{body}"
    );
    assert!(!wrote(&again, "update vouchers"), "nothing spent twice");
    assert!(
        !wrote(&again, "update drives set period_until"),
        "nothing added twice"
    );
}

/// A voucher that makes a new drive, its answer lost: the same request again (the same key) gets
/// the same drive - its first family rotated once more, a new claim ticket - and nothing is
/// spent or taken twice. Without it the voucher was spent on a drive nobody could open.
#[test]
fn a_new_drive_s_voucher_asked_again_with_its_key_gets_the_same_drive() {
    use crate::grant_tests::{after_first, family_in, generation_in, kept_row, wrote, KEY};
    use crate::price_tests::{decided, priced_answers, prices_cfg, sold, with_price};
    use crate::tests::{service_on, Scripted};
    const FIRST: &str = "dt_f_first.0.the-first-token-of-the-pool-drive";
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let code = azlin_proto::voucher::generate();
    let voucher: Row = vec![
        ("tier", json!("100GB")),
        ("months", json!(1)),
        ("value_cents", json!(0)),
        ("redeemed", json!(0)),
        ("voided", json!(0)),
    ];
    let sealed = crate::pool::seal_slot(&crate::pool::pool_key(&master), "p_1", "d_x", FIRST);
    let slot: Row = vec![
        ("slot", json!("p_1")),
        ("gen", json!(0)),
        ("sealed", json!(sealed)),
    ];
    let script = |spent: bool| {
        let ladder = with_price(decided(1, 0), "100GB", 299, 2_990);
        let mut a = priced_answers(&[(ladder, true)]);
        a.extend(rows("owner", false));
        a.push(sold("100GB", 0, 0));
        if !spent {
            a.push(("from vouchers where code_hash", vec![voucher.clone()]));
            a.push(("from drive_pool where tier", vec![slot.clone()]));
        }
        a
    };
    let run = |a: Vec<(&'static str, Vec<Row>)>, now: i64| {
        let db = Scripted::new(a);
        let probe = db.probe();
        let svc = service_on(db);
        {
            let mut cfg = svc.cfg.lock().unwrap();
            let year = cfg.year;
            for id in crate::tiers::known_tier_ids() {
                cfg.issuer_keys
                    .insert(format!("{id}/{year}"), "a key".into());
            }
        }
        let svc = svc.with_prices(prices_cfg());
        let body = json!({ "code": code }).to_string();
        let req = crate::grant_tests::keyed(call("POST", "/v1/vouchers/redeem", &body), KEY);
        (ready(svc.handle(req, now)), probe)
    };
    let (r, first) = run(script(false), T);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert!(
        wrote(&first, "update vouchers set redeemed = 1"),
        "{:#?}",
        first.applied()
    );
    assert!(
        wrote(&first, "insert into idempotent_answers"),
        "the answer is kept with the spend: {:#?}",
        first.applied()
    );
    // the answer never arrived; the voucher is spent and the pool slot gone by now
    let granted = azlin_proto::rowsig::FamilyRow {
        family: "f_first".into(),
        drive: "d_x".into(),
        member: "owner".into(),
        current_hash: crate::token_hash(FIRST),
        generation: 0,
        used_hashes: String::new(),
        created_at: T - 86_400,
        last_used_at: Some(T - 86_400),
        revoked_at: None,
        current_used: false,
    };
    let a = after_first(script(true), kept_row(&first), &granted);
    let (r, again) = run(a, T + 60);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    let token = body["drive_token"].as_str().unwrap_or_default();
    assert_eq!(
        family_in(token),
        "f_first",
        "the drive of the first try: {body}"
    );
    assert_eq!(
        generation_in(token),
        1,
        "its family rotated once more: {body}"
    );
    assert_eq!(
        body["claim"]["ticket"],
        json!(crate::pool::claim_ticket(token)),
        "{body}"
    );
    assert!(
        wrote(&again, "update drive_claims set ticket_hash"),
        "the new ticket counts"
    );
    assert!(!wrote(&again, "update vouchers"), "nothing spent twice");
    // no pool slot taken (looked up by tier, then deleted); the sign-up's price view still
    // counts the pool's slots
    let taken: Vec<String> = again
        .seen()
        .into_iter()
        .filter(|s| {
            s.contains("from drive_pool where tier") || s.contains("delete from drive_pool")
        })
        .collect();
    assert!(taken.is_empty(), "no second drive: {taken:#?}");
}

/// ARCH27 K2-16: a new drive's voucher whose transaction went in but whose answer was lost
/// (the database applied it, the reply never came) gives no drive back to the pool: the drive
/// may be the customer's now, and back in the pool it would be handed out twice. Before, every
/// error gave it back.
#[test]
fn k2_16_a_voucher_whose_answer_was_lost_gives_no_drive_back_to_the_pool() {
    use crate::grant_tests::{wrote, KEY};
    use crate::price_tests::{decided, priced_answers, prices_cfg, sold, with_price};
    use crate::tests::{service_on, Fail, Scripted};
    const FIRST: &str = "dt_f_first.0.the-first-token-of-the-pool-drive";
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let code = azlin_proto::voucher::generate();
    let voucher: Row = vec![
        ("tier", json!("100GB")),
        ("months", json!(1)),
        ("value_cents", json!(0)),
        ("redeemed", json!(0)),
        ("voided", json!(0)),
    ];
    let sealed = crate::pool::seal_slot(&crate::pool::pool_key(&master), "p_1", "d_x", FIRST);
    let slot: Row = vec![
        ("slot", json!("p_1")),
        ("gen", json!(0)),
        ("sealed", json!(sealed)),
    ];
    let ladder = with_price(decided(1, 0), "100GB", 299, 2_990);
    let mut a = priced_answers(&[(ladder, true)]);
    a.extend(rows("owner", false));
    a.push(sold("100GB", 0, 0));
    a.push(("from vouchers where code_hash", vec![voucher]));
    a.push(("from drive_pool where tier", vec![slot]));
    // the voucher's transaction is applied, its answer lost
    let db = Scripted::new(a).fail_with("insert into idempotent_answers", 1, Fail::LostAnswer);
    let probe = db.probe();
    let svc = service_on(db);
    {
        let mut cfg = svc.cfg.lock().unwrap();
        let year = cfg.year;
        for id in crate::tiers::known_tier_ids() {
            cfg.issuer_keys
                .insert(format!("{id}/{year}"), "a key".into());
        }
    }
    let svc = svc.with_prices(prices_cfg());
    let body = json!({ "code": code }).to_string();
    let req = crate::grant_tests::keyed(call("POST", "/v1/vouchers/redeem", &body), KEY);
    let r = ready(svc.handle(req, T));
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert!(
        wrote(&probe, "update vouchers set redeemed = 1"),
        "the fault came after the voucher's transaction went in: {:#?}",
        probe.applied()
    );
    assert!(
        !wrote(&probe, "into drive_pool"),
        "the drive stays out of the pool: {:#?}",
        probe.applied()
    );
}

/// A banned drive spends no voucher either: it cannot use the days.
#[test]
fn a_banned_drive_spends_no_voucher() {
    let (code, mut a) = voucher_answers(T);
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let ban_until = T + 86_400;
    let mac = azlin_proto::rowsig::row_mac(
        &master,
        &azlin_proto::rowsig::ban_msg("d_x", "reported", ban_until),
    );
    a.insert(
        0,
        (
            "from drives d",
            vec![vec![
                ("id", json!("d_x")),
                ("bucket", json!("d-x")),
                ("block_id", json!(1)),
                ("tier", json!("100GB")),
                ("quota_bytes", json!(1)),
                ("status", json!("active")),
                ("period_until", json!(T + 30 * 86_400)),
                ("lockdown_pending_until", json!(null)),
                ("ban_reason", json!("reported")),
                ("ban_until", json!(ban_until)),
                ("ban_mac", json!(mac)),
            ]],
        ),
    );
    let (svc, _, _, committed) = scripted_failing(a, vec![]);
    let r = ready(svc.handle(voucher_on_drive(&code, None), T));
    assert_eq!(
        (r.status, body_of(&r)["error"].clone()),
        (403, json!("drive_banned"))
    );
    let committed = committed.lock().unwrap();
    assert!(
        !committed.iter().any(|q| q.contains("update vouchers")),
        "{committed:#?}"
    );
}

/// A valid 100GB token of issuer year `year` (the same key signs every year here).
fn token_of(year: i64) -> J {
    let pem = issuer().public_pem().unwrap();
    let (tok, blinded) = client_blind(&pem, "100GB", year).unwrap();
    let raw = azlin_proto::b64_decode(&blinded).unwrap();
    let blind_sig = issuer().sk.blind_sign(&raw).unwrap();
    let (sig, randomizer) =
        client_finalize(&pem, "100GB", year, &tok, &azlin_proto::b64(&blind_sig)).unwrap();
    json!({"tier": "100GB", "year": year, "nonce": tok.nonce_hex, "signature": sig, "randomizer": randomizer})
}

/// TESTREVIEW27 (redeem_tests.rs:64): a token is valid for its issuer year and the three after
/// it; older, or of a year to come, it is refused with nothing spent. The year is the issuer's
/// or the clock's, whichever is later, so across New Year a token of the new year is taken.
#[test]
fn a_token_is_redeemable_for_its_year_and_three_after() {
    let until = T + 61 * 86_400;
    let (svc, _, _, _) = scripted_failing(answers(until), vec![]);
    let year = svc
        .config()
        .issuer_year(T)
        .max(azlin_proto::time::parts(T).0);
    for (y, ok) in [
        (year, true),
        (year - TOKEN_VALID_YEARS, true),
        (year - TOKEN_VALID_YEARS - 1, false),
        (year + 1, false),
    ] {
        let (svc, _, _, committed) = scripted_failing(answers(until), vec![]);
        let r = ready(svc.handle(redeem(&token_of(y)), T));
        if ok {
            assert_eq!(r.status, 200, "{y}: {}", body_of(&r));
            assert!(spent(&committed) && extended(&committed), "{y}");
        } else {
            assert_eq!(
                (r.status, body_of(&r)["error"].as_str()),
                (400, Some("token_expired")),
                "{y}: {}",
                body_of(&r)
            );
            assert!(!spent(&committed) && !extended(&committed), "{y}");
        }
    }
    // the first second of the next year: a token of that year is taken, whatever year the
    // issuer still names; four years back from it is not
    let new_year = azlin_tax::Day::parse(&format!("{}-01-01", year + 1))
        .expect("a day")
        .unix();
    let (svc, _, _, committed) = scripted_failing(answers(new_year + 61 * 86_400), vec![]);
    let r = ready(svc.handle(redeem(&token_of(year + 1)), new_year));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(spent(&committed));
    let (svc, _, _, committed) = scripted_failing(answers(new_year + 61 * 86_400), vec![]);
    let r = ready(svc.handle(redeem(&token_of(year - 3)), new_year));
    assert_eq!(body_of(&r)["error"], "token_expired", "{}", body_of(&r));
    assert!(!spent(&committed));
}

/// ARCH27 K1-1, TESTREVIEW27 (unpaid_tests.rs:142): a month redeemed with a period token on a
/// drive the operator froze lifts the unpaid hold only: the bucket stays read-only under the
/// operator's reason, its holds without the unpaid one. Before, the paid path wrote the row
/// writable whatever else held it.
#[test]
fn k1_1_a_token_redeemed_on_a_drive_the_operator_froze_leaves_it_frozen() {
    let until = T + 61 * 86_400;
    let mut a = answers(until);
    for (needle, found) in a.iter_mut() {
        if *needle == "from buckets where name" {
            for (col, v) in found[0].iter_mut() {
                match *col {
                    "read_only" => *v = json!(1),
                    "read_only_reason" => *v = json!("operator"),
                    _ => {}
                }
            }
            found[0].push(("read_only_holds", json!("operator,unpaid")));
        }
    }
    let (svc, _, sent) = crate::tests::scripted_sent(a);
    let r = ready(svc.handle(redeem(&token()), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let update = sent
        .iter()
        .rev()
        .find(|s| {
            s["sql"]
                .as_str()
                .is_some_and(|q| q.starts_with("update buckets set"))
        })
        .cloned()
        .expect("the unpaid hold lifted on the bucket's row");
    assert_eq!(update["args"][2]["value"], "1", "still read-only: {update}");
    let args: Vec<String> = update["args"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v["value"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    assert!(args.iter().any(|v| v == "operator"), "{args:?}");
    assert!(!args.iter().any(|v| v.contains("unpaid")), "{args:?}");
}
