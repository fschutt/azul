#![no_main]
//! The payment providers' webhook checks and the parsers behind them (Stripe, GoCardless, KOMOJU,
//! dLocal, EBANX's notification): any body, signed as the provider would sign it or not, is
//! answered with events or a refusal, never a panic. Signing the fuzzer's bytes gets past the
//! HMAC, so the JSON and form parsers behind it see every input - and a body that was NOT signed is
//! asserted to be refused, so an adapter that stops checking its signature is found, not only one that panics.
use std::sync::OnceLock;

use azlin_token::providers::{dlocal, gocardless, keys_from_env, komoju, stripe, Providers};
use azlin_token::Request;
use libfuzzer_sys::fuzz_target;

const NOW: i64 = 1_791_255_600;
const DLOCAL_LOGIN: &str = "dlocal-login";

fn providers() -> &'static Providers {
    static LIST: OnceLock<Providers> = OnceLock::new();
    LIST.get_or_init(|| {
        let env = |k: &str| -> Option<String> {
            let v = match k {
                "PROVIDERS" => "stripe:test,gocardless:test,komoju:test,dlocal:test,ebanx:test",
                "PROVIDER_STRIPE_SECRET_KEY" => "sk_test_fuzz",
                "PROVIDER_STRIPE_WEBHOOK_SECRET" => "whsec_fuzz",
                "PROVIDER_STRIPE_PUBLIC" => "pk_test_fuzz",
                "PROVIDER_GOCARDLESS_SECRET_KEY" => "sandbox_fuzz",
                "PROVIDER_GOCARDLESS_WEBHOOK_SECRET" => "gc-fuzz",
                "PROVIDER_KOMOJU_SECRET_KEY" => "komoju-fuzz",
                "PROVIDER_KOMOJU_WEBHOOK_SECRET" => "komoju-whsec",
                "PROVIDER_DLOCAL_SECRET_KEY" => "dlocal-secret",
                "PROVIDER_DLOCAL_WEBHOOK_SECRET" => "dlocal-secret",
                "PROVIDER_DLOCAL_LOGIN" => DLOCAL_LOGIN,
                "PROVIDER_DLOCAL_TRANS_KEY" => "dlocal-trans",
                "PROVIDER_EBANX_SECRET_KEY" => "ebanx-fuzz",
                "PROVIDER_EBANX_WEBHOOK_SECRET" => "ebanx-notify-token-0001",
                _ => return None,
            };
            Some(v.to_string())
        };
        let keys = keys_from_env(&env).expect("the fuzz providers' settings");
        Providers::build(keys, false, "https://pay.example.invalid").expect("the fuzz providers")
    })
}

fuzz_target!(|input: (u8, bool, String, Vec<u8>)| {
    let (which, signed, date, body) = input;
    let list = providers();
    let p = &list.list[usize::from(which) % list.list.len()];
    let secret = p.keys.webhook_secrets[0].expose().as_str();
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut query = None;
    if signed {
        let mut h = |k: &str, v: String| headers.push((k.to_string(), v));
        match p.keys.id.as_str() {
            "stripe" => h("stripe-signature", stripe::sign(secret, NOW, &body)),
            "gocardless" => h("webhook-signature", gocardless::sign(secret, &body)),
            "komoju" => h("x-komoju-signature", komoju::signature(secret, &body)),
            "dlocal" => {
                let sig = dlocal::signature(secret, DLOCAL_LOGIN, &date, &body);
                h("x-date", date.clone());
                h("authorization", format!("V2-HMAC-SHA256, Signature: {sig}"));
            }
            "ebanx" => query = Some(format!("token={secret}")),
            _ => {}
        }
    }
    let req = Request {
        method: "POST".into(),
        path: format!("/v1/webhook/{}", p.keys.id),
        query,
        headers,
        body,
        client_ip: None,
    };
    let verdict = p.adapter.verify_webhook(&req, &p.keys, NOW);
    // A fuzzer cannot make an HMAC: a body sent without its signature that came back as a payment event
    // is a hole in the check (REVIEW28 T2-TS8; the sibling creds.rs asserts the same of tokens).
    if !signed {
        assert!(
            verdict.is_err(),
            "an unsigned body was accepted as a payment event"
        );
    }
});
