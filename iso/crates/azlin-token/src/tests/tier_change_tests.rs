//! A tier change is a redemption of a token of another tier (decision 5): a bigger tier is taken
//! at once, the drive's remaining days credited at their worth in it; a smaller one only from a
//! week before the period ends and only when the drive's stored bytes fit - refused otherwise,
//! the token unspent. A token of another tier without a change (a month left from before a
//! change) buys its worth in the drive's tier.

use super::*;
use azlin_contract::{RedeemAnswer, RedeemRefusal, Rfc3339, StoredBytes};
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, rows, T};
use crate::tests::{ready, scripted_failing, Row};

const DAY: i64 = 86_400;
const GB: i64 = 1_000_000_000;

fn issuer() -> &'static Issuer {
    static ISSUER: std::sync::OnceLock<Issuer> = std::sync::OnceLock::new();
    ISSUER.get_or_init(|| Issuer::generate().expect("an issuer key"))
}

/// A valid `tier`/2026 token: the redeem body.
fn token(tier: &str) -> J {
    let pem = issuer().public_pem().unwrap();
    let (tok, blinded) = client_blind(&pem, tier, 2026).unwrap();
    let raw = azlin_proto::b64_decode(&blinded).unwrap();
    let blind_sig = issuer().sk.blind_sign(&raw).unwrap();
    let (sig, randomizer) =
        client_finalize(&pem, tier, 2026, &tok, &azlin_proto::b64(&blind_sig)).unwrap();
    json!({"tier": tier, "year": 2026, "nonce": tok.nonce_hex, "signature": sig, "randomizer": randomizer})
}

/// Drive `d_x` (100GB, paid until `T + 30 days`) and the drive as the change leaves it.
fn answers(after: Row) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = rows("m_owner", false);
    let pem = issuer().public_pem().unwrap();
    a.push(("from issuer_keys where", vec![vec![("pubkey_pem", json!(pem))]]));
    a.push(("select period_until, tier, quota_bytes from drives where id", vec![after]));
    a.push(("select period_until from drives where id", vec![vec![("period_until", json!(T + 60 * DAY))]]));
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

fn statement<'a>(sent: &'a [J], start: &str) -> Option<&'a J> {
    sent.iter()
        .find(|s| s["sql"].as_str().is_some_and(|q| q.starts_with(start)))
}

/// Without a price ladder the days are credited by the tiers' sizes: 100 GB's remaining days
/// are a tenth as many of 1 TB.
#[test]
fn a_bigger_tier_is_taken_at_once_with_the_remaining_days_credited() {
    let tomorrow = azlin_proto::time::day_start(T) + DAY;
    let left = T + 30 * DAY - tomorrow;
    let credited = left / 10;
    let until = tomorrow + credited + 30 * DAY;
    let after: Row = vec![
        ("period_until", json!(until)),
        ("tier", json!("1TB")),
        ("quota_bytes", json!(1000 * GB)),
    ];
    let (svc, _, sent, committed) = scripted_failing(answers(after), vec![]);
    let mut body = token("1TB");
    body["change_tier"] = json!(true);
    let r = ready(svc.handle(redeem(&body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let answer: RedeemAnswer = serde_json::from_value(body_of(&r)).expect("the contract's answer");
    assert_eq!(answer.period_until, Rfc3339::from_unix(until));
    assert_eq!(answer.tier.as_deref(), Some("1TB"));
    assert_eq!(answer.credited_days, Some(u32::try_from(credited / DAY).unwrap()));
    assert!(spent(&committed));
    let sent = sent.lock().unwrap().clone();
    let update = statement(&sent, "update drives set tier").expect("the change");
    let sql = update["sql"].as_str().unwrap();
    assert!(sql.contains("where id = ? and tier = ?"), "only from the tier it was: {sql}");
    assert_eq!(update["args"][0]["value"], json!("1TB"));
    assert_eq!(update["args"][2]["value"], json!(until.to_string()));
    // the bucket's quota follows, signed
    assert!(
        sent.iter().any(|s| s["sql"].as_str().is_some_and(|q| q.contains("update buckets"))),
        "{sent:#?}"
    );
}

#[test]
fn a_smaller_tier_waits_for_the_period_end_with_the_token_unspent() {
    let (svc, _, _, committed) = scripted_failing(answers(Vec::new()), vec![]);
    let mut body = token("50GB");
    body["change_tier"] = json!(true);
    body["stored_bytes"] = json!(10 * GB);
    let r = ready(svc.handle(redeem(&body), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    let refusal: RedeemRefusal = serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    assert_eq!(
        refusal,
        RedeemRefusal::ChangeNotDue {
            from: Rfc3339::from_unix(T + 30 * DAY - azlin_contract::CHANGE_AHEAD_SECS)
        }
    );
    assert!(!spent(&committed));
}

#[test]
fn a_smaller_tier_the_stored_bytes_do_not_fit_is_refused_with_the_token_unspent() {
    let near_end = T + 26 * DAY;
    let (svc, _, _, committed) = scripted_failing(answers(Vec::new()), vec![]);
    let mut body = token("50GB");
    body["change_tier"] = json!(true);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(r.status, 400, "the stored bytes are named: {}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "stored_bytes_required");
    body["stored_bytes"] = json!(80 * GB);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    let refusal: RedeemRefusal = serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    assert_eq!(
        refusal,
        RedeemRefusal::DoesNotFit {
            stored: StoredBytes(80_000_000_000),
            quota: StoredBytes(50_000_000_000),
        }
    );
    assert!(!spent(&committed));
}

#[test]
fn a_smaller_tier_that_fits_is_taken_at_the_period_end() {
    let near_end = T + 26 * DAY;
    let until = T + 60 * DAY;
    let after: Row = vec![
        ("period_until", json!(until)),
        ("tier", json!("50GB")),
        ("quota_bytes", json!(50 * GB)),
    ];
    let (svc, _, sent, committed) = scripted_failing(answers(after), vec![]);
    let mut body = token("50GB");
    body["change_tier"] = json!(true);
    body["stored_bytes"] = json!(10 * GB);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["tier"], "50GB");
    assert!(spent(&committed));
    let sent = sent.lock().unwrap().clone();
    let update = statement(&sent, "update drives set tier").expect("the change");
    let sql = update["sql"].as_str().unwrap();
    // the paid period's end, then the new tier's month, added by the database
    assert!(sql.contains("period_until = max(coalesce(period_until, 0), ?) + ?"), "{sql}");
}

/// A month of another tier without a change (left from a prepay bought before the drive moved)
/// buys its worth in the drive's tier: 1 TB's month on a 100 GB drive is ten months' days.
#[test]
fn a_token_of_another_tier_without_a_change_buys_its_worth() {
    let after: Row = vec![
        ("period_until", json!(T + 330 * DAY)),
        ("tier", json!("100GB")),
        ("quota_bytes", json!(100 * GB)),
    ];
    let (svc, _, sent, committed) = scripted_failing(answers(after), vec![]);
    let r = ready(svc.handle(redeem(&token("1TB")), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(spent(&committed));
    let sent = sent.lock().unwrap().clone();
    let update = statement(&sent, "update drives set period_until").expect("the credit");
    assert_eq!(update["args"][1]["value"], json!((300 * DAY).to_string()), "{update}");
}
