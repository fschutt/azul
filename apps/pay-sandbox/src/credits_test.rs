use azlin_credits::testlist::{self, World};
use serde_json::Value;

use super::*;

const NOW: i64 = 1_797_638_400; // 2026-12-19 00:00 UTC
const BASE: &str = "http://127.0.0.1:8784";

fn send(fake: &mut FakeCredits, method: &str, path: &str, body: Value, signed_by: Option<&str>) -> (u16, Value) {
    let (path, query) = match path.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path, None),
    };
    let mut headers = vec![("host".to_string(), "127.0.0.1:8784".to_string())];
    if let Some(device) = signed_by {
        headers.push((DEVICE_HEADER.to_string(), device.to_string()));
        headers.push((SIGNATURE_HEADER.to_string(), "00ff".to_string()));
    }
    let bytes = if body.is_null() { Vec::new() } else { serde_json::to_vec(&body).expect("json") };
    let req = Request { method, path, query, headers: &headers, body: &bytes };
    let r = fake.handle(&req, path, BASE, NOW);
    let v = serde_json::from_slice(&r.body).unwrap_or(Value::String(String::from_utf8_lossy(&r.body).into_owned()));
    (r.status, v)
}

/// Tops up and redeems; the code.
fn top_up(fake: &mut FakeCredits, amount: u64) -> String {
    let (code, t) = send(fake, "POST", "/v1/credits/topup", json!({"account": "net1", "amount_micros": amount}), Some("d1"));
    assert_eq!(code, 200, "{t}");
    let id = t["id"].as_str().expect("id").to_string();
    assert_eq!(t["state"], "open");
    assert_eq!(t["url"], format!("{BASE}/credits/pay/{id}"));
    let (code, _) = send(fake, "POST", &format!("/pay/{id}"), Value::Null, None);
    assert_eq!(code, 200);
    let (_, t) = send(fake, "GET", &format!("/v1/credits/topup/{id}"), Value::Null, Some("d1"));
    assert_eq!(t["state"], "paid");
    let code_text = t["code"].as_str().expect("code").to_string();
    let (code, s) = send(fake, "POST", "/v1/credits/redeem", json!({"account": "net1", "code": code_text}), Some("d1"));
    assert_eq!(code, 200, "{s}");
    code_text
}

/// Sec-audit L18: whoever counts ids learns no code, and guessing one ends after twenty tries.
#[test]
fn a_code_is_not_told_by_its_id_and_not_guessed() {
    let mut fake = FakeCredits::default();
    let codes = [top_up(&mut fake, 5_000_000), top_up(&mut fake, 5_000_000)];
    assert_ne!(codes[0][..13], codes[1][..13], "they share the prefix alone");
    let ids: Vec<String> = fake.topups.keys().cloned().collect();
    for id in &ids {
        assert!(codes.iter().all(|c| !c.contains(id.as_str())));
        for who in [None, Some("d2")] {
            let (_, t) = send(&mut fake, "GET", &format!("/v1/credits/topup/{id}"), Value::Null, who);
            assert!(t.get("code").is_none_or(Value::is_null) && !t.to_string().contains("AZKT"), "{who:?}: {t}");
        }
    }
    let mut redeem = |code: &str| send(&mut fake, "POST", "/v1/credits/redeem", json!({"account": "net1", "code": code}), Some("d2")).0;
    for id in &ids {
        assert_eq!(redeem(&format!("AZKT-{id}")), 400);
    }
    for _ in 0..18 {
        assert_eq!(redeem("AZKT-guess"), 400);
    }
    assert_eq!(redeem("AZKT-guess"), 429);
    assert_eq!(redeem(&codes[0]), 429, "a good one waits too");
}

#[test]
fn a_new_account_has_a_zero_balance_and_the_default_limit() {
    let mut fake = FakeCredits::default();
    let (code, s) = send(&mut fake, "GET", "/v1/credits/status?account=net1", Value::Null, None);
    assert_eq!(code, 200);
    let s: CreditsStatus = serde_json::from_value(s).expect("status");
    assert_eq!((s.balance_micros, s.account.monthly_micros, s.account.on), (0, 5_000_000, true));
    assert_eq!((s.currency.as_str(), s.month.as_str()), ("USD", "2026-12"));
}

#[test]
fn a_paid_top_up_redeems_once_into_the_balance() {
    let mut fake = FakeCredits::default();
    let paid = top_up(&mut fake, 20_000_000);
    let (_, s) = send(&mut fake, "GET", "/v1/credits/status?account=net1", Value::Null, None);
    assert_eq!(s["balance_micros"], 20_000_000);
    // the same code again keeps the balance as it was
    let (_, s) = send(&mut fake, "POST", "/v1/credits/redeem", json!({"account": "net1", "code": paid}), Some("d1"));
    assert_eq!(s["balance_micros"], 20_000_000);
    // another account cannot take it
    let (code, _) = send(&mut fake, "POST", "/v1/credits/redeem", json!({"account": "net2", "code": paid}), Some("d1"));
    assert_eq!(code, 400);
}

/// The stand-in as the shared list sees it.
struct Stand(FakeCredits);

impl World for Stand {
    fn call(&mut self, method: &str, path: &str, headers: &[(String, String)], body: &[u8], now_s: u64) -> (u16, Vec<u8>) {
        let (path, query) = path.split_once('?').map_or((path, None), |(p, q)| (p, Some(q)));
        let req = Request { method, path, query, headers, body };
        let r = self.0.handle(&req, path, BASE, now_s as i64);
        (r.status, r.body)
    }
    fn payment(&mut self, topup: &TopupAnswer, what: Payment, _now_s: u64) {
        self.0.provider_says(&topup.id, what);
    }
    fn charges_succeed(&mut self, yes: bool) {
        self.0.charges_succeed(yes);
    }
    fn refunds_go(&mut self, yes: bool) {
        self.0.refunds_go(yes);
    }
    fn tick(&mut self, now_s: u64) {
        self.0.tick(now_s);
    }
    fn ticket_key(&self) -> (u16, String) {
        self.0.ticket_public()
    }
}

#[test]
fn the_stand_in_answers_the_list_the_token_server_answers() {
    testlist::run(&|config| Box::new(Stand(FakeCredits::new(config.clone(), Trust::Signature))));
}

#[test]
fn a_code_redeemed_again_after_5000_ledger_events_answers_the_same_balance() {
    let mut fake = FakeCredits::default();
    let paid = top_up(&mut fake, 20_000_000);
    let redeem = json!({"account": "net1", "code": paid});
    // 2500 charged runs: a hold and a settle each, 1 micro-unit a run
    for i in 0..2500 {
        let (code, s) = send(&mut fake, "POST", "/_dev/charge", json!({"account": "net1", "project": "azul", "job": format!("j{i}"), "cost_micros": 1}), None);
        assert_eq!(code, 200, "{s}");
    }
    let (_, before) = send(&mut fake, "GET", "/v1/credits/status?account=net1", Value::Null, None);
    assert_eq!(before["balance_micros"], 20_000_000 - 2500);
    let (code, after) = send(&mut fake, "POST", "/v1/credits/redeem", redeem, Some("d1"));
    assert_eq!(code, 200, "{after}");
    assert_eq!(after, before);
}

#[test]
fn the_pay_page_is_marked_test() {
    let mut fake = FakeCredits::default();
    let (_, t) = send(&mut fake, "POST", "/v1/credits/topup", json!({"account": "net1", "amount_micros": 5_000_000}), Some("d1"));
    let id = t["id"].as_str().expect("id").to_string();
    let (code, page) = send(&mut fake, "GET", &format!("/pay/{id}"), Value::Null, None);
    assert_eq!(code, 200);
    assert!(page.as_str().is_some_and(|p| p.contains("TEST") && p.contains("5.00")));
}

#[test]
fn a_grant_lowers_a_limit_and_an_owner_raises_it() {
    let mut fake = FakeCredits::default();
    let raise = json!({"account": "net1", "monthly_micros": 20_000_000, "on": true});
    let (code, r) = send(&mut fake, "POST", "/v1/credits/limit", raise.clone(), Some("agent-dev"));
    assert_eq!(code, 403);
    assert_eq!(r["code"], "owner_only");
    let lower = json!({"account": "net1", "project": "azul", "monthly_micros": 2_000_000, "on": true});
    assert_eq!(send(&mut fake, "POST", "/v1/credits/limit", lower, Some("agent-dev")).0, 200);
    send(&mut fake, "POST", "/_dev/owner", json!({"device": "own1"}), None);
    let (code, s) = send(&mut fake, "POST", "/v1/credits/limit", raise, Some("own1"));
    assert_eq!(code, 200);
    assert_eq!(s["account"]["monthly_micros"], 20_000_000);
    assert_eq!(s["projects"][0]["monthly_micros"], 2_000_000);
}

#[test]
fn a_change_without_a_signature_is_refused() {
    let mut fake = FakeCredits::default();
    let (code, r) = send(&mut fake, "POST", "/v1/credits/limit", json!({"account": "net1", "monthly_micros": 1, "on": true}), None);
    assert_eq!((code, r["code"].as_str()), (401, Some("unsigned")));
}

#[test]
fn a_charged_run_shows_in_the_status_and_a_full_limit_refuses_with_402() {
    let mut fake = FakeCredits::default();
    top_up(&mut fake, 50_000_000);
    let (code, s) = send(&mut fake, "POST", "/_dev/charge", json!({"account": "net1", "project": "azul", "job": "abc-defg-hij", "cost_micros": 12_300}), None);
    assert_eq!(code, 200, "{s}");
    assert_eq!(s["last_runs"][0]["cost_micros"], 12_300);
    assert_eq!(s["balance_micros"], 50_000_000 - 12_300);
    let (code, r) = send(&mut fake, "POST", "/_dev/charge", json!({"account": "net1", "project": "azul", "job": "big", "cost_micros": 6_000_000}), None);
    // the hold shrinks to the limit and the settle takes at most the hold
    assert_eq!(code, 200, "{r}");
    assert_eq!(r["last_runs"][0]["cost_micros"], 5_000_000 - 12_300);
    let (code, r) = send(&mut fake, "POST", "/_dev/charge", json!({"account": "net1", "project": "azul", "job": "more", "cost_micros": 10_000}), None);
    assert_eq!(code, 402);
    assert_eq!(r["code"], "spend_limit");
    assert!(r["message"].as_str().is_some_and(|m| m.starts_with("Spend limit reached: 5.00 of 5.00 USD used in December")), "{r}");
}

#[test]
fn unknown_routes_and_bad_bodies_are_answered() {
    let mut fake = FakeCredits::default();
    assert_eq!(send(&mut fake, "GET", "/v1/credits/unknown", Value::Null, None).0, 404);
    assert_eq!(send(&mut fake, "GET", "/v1/credits/status", Value::Null, None).0, 400);
    assert_eq!(send(&mut fake, "POST", "/v1/credits/topup", json!({"x": 1}), Some("d1")).0, 400);
    assert_eq!(send(&mut fake, "POST", "/v1/credits/topup", json!({"account": "net1", "amount_micros": 10}), Some("d1")).0, 400);
}
