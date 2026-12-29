//! Redeeming a period token: the spend and the month it buys are one change, the month is
//! made from the row as it was read and written against its version (the row is MAC'd, WO-1), a
//! banned drive spends nothing, and the
//! same token presented again by the same drive gets the same answer. The repeats and the
//! failures that must leave a token or a voucher unspent run on Turso's SQL in
//! `tests/repeats_sqlite_tests.rs`.

use super::*;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, rows, sign_buckets, steps, T};
use crate::tests::{ready, scripted_failing, Row};

/// One issuer key for every test here: generating an RSA key is slow.
fn issuer() -> &'static Issuer {
    static ISSUER: std::sync::OnceLock<Issuer> = std::sync::OnceLock::new();
    ISSUER.get_or_init(|| Issuer::generate_dev().expect("an issuer key"))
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
        .any(|q| q.starts_with(STEP))
}

/// The start of the drive's entitlement update (`DriveRow::step`).
const STEP: &str = "update drives set tier = ?, quota_bytes = ?, status = ?, period_until = ?";

#[test]
fn a_redeemed_token_extends_the_period_and_is_spent_in_the_same_change() {
    // the drive is paid until T + 30 days: the month is added to that
    let until = T + 60 * 86_400;
    let (svc, _, _, committed) = scripted_failing(answers(until), vec![]);
    let r = ready(svc.handle(redeem(&token()), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        body_of(&r)["period_until"],
        json!(azlin_proto::time::rfc3339(until))
    );
    assert!(spent(&committed) && extended(&committed));
}

/// Two tokens redeemed at once both count: the new end is made from the row as it was read and
/// written as a compare-and-set on its version (the row is MAC'd, WO-1), in the same transaction
/// as the spend. The other redemption moved the version, so this one reads the row again; neither
/// month is lost (the race itself runs on SQLite, `repeats_sqlite_tests.rs`).
#[test]
fn the_month_is_added_to_the_row_as_read_and_written_against_its_version() {
    let (svc, _, sent, _) = scripted_failing(answers(T), vec![]);
    let r = ready(svc.handle(redeem(&token()), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let moved = steps(&sent);
    assert_eq!(moved.len(), 1, "{moved:?}");
    let tomorrow = azlin_proto::time::day_start(T) + 86_400;
    // from the later of tomorrow and the period end (T + 30 days here), a month of 30 days
    let from = (T + 30 * 86_400).max(tomorrow);
    assert_eq!(
        (
            moved[0].period_until,
            moved[0].status.as_str(),
            moved[0].was,
            moved[0].version
        ),
        (Some(from + 2_592_000), "active", 0, 1),
        "{moved:?}"
    );
    // the spend first, then the drive, in one transaction: the version compared by the update
    let sent = sent.lock().unwrap();
    let order: Vec<&str> = sent
        .iter()
        .filter_map(|s| s["sql"].as_str())
        .filter(|q| q.starts_with("insert into period_tokens") || q.starts_with(STEP))
        .collect();
    assert_eq!(order.len(), 2, "{order:?}");
    assert!(
        order[0].starts_with("insert into period_tokens"),
        "{order:?}"
    );
    assert!(
        order[1].ends_with("where id = ? and version = ?"),
        "{order:?}"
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
    // paid until T + 30 days, a month more
    let until = T + 60 * 86_400;
    let mut a = answers(until);
    a.push(("from vouchers where code_hash", vec![voucher]));
    let (svc, _, sent, _) = scripted_failing(a, vec![]);
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        body_of(&r)["period_until"],
        json!(azlin_proto::time::rfc3339(until))
    );
    let moved = steps(&sent);
    assert_eq!(moved.len(), 1, "the extension: {moved:?}");
    assert_eq!((moved[0].period_until, moved[0].was), (Some(until), 0));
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
            !sql.iter().any(|q| q.starts_with(STEP)),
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
        let mut script = answers(T + 75 * 86_400);
        script.push(crate::control_tests::generations());
        let db = crate::tests::Scripted::new(script);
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
            .any(|q| q.starts_with(STEP));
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
    sign_buckets(&mut a);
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
