//! The payment providers' setup: the token server's `PROVIDERS` setting read and changed, which
//! secrets a provider has stored, a key's mode by its prefix, and what a test webhook's answer
//! means.

use std::collections::BTreeMap;

use super::*;

fn pair(id: &str, mode: &str) -> (String, String) {
    (id.to_string(), mode.to_string())
}

#[test]
fn providers_read_and_write_as_the_token_server_takes_them() {
    let on = parse_providers(" Stripe:test , gocardless:live,broken");
    assert_eq!(on, vec![pair("stripe", "test"), pair("gocardless", "live")]);
    assert_eq!(providers_value(&on), "stripe:test,gocardless:live");
    assert!(parse_providers("").is_empty());
}

#[test]
fn switching_a_provider_keeps_its_place_adds_a_new_one_last_and_drops_one_switched_off() {
    let on = vec![pair("stripe", "test"), pair("gocardless", "test")];
    assert_eq!(
        with_provider(&on, "stripe", Some("live")),
        vec![pair("stripe", "live"), pair("gocardless", "test")]
    );
    assert_eq!(
        with_provider(&on, "komoju", Some("test")),
        vec![
            pair("stripe", "test"),
            pair("gocardless", "test"),
            pair("komoju", "test")
        ]
    );
    assert_eq!(
        with_provider(&on, "stripe", None),
        vec![pair("gocardless", "test")]
    );
    assert_eq!(with_provider(&on, "dlocal", None), on);
}

#[test]
fn a_keys_mode_shows_in_its_prefix_where_the_provider_marks_it() {
    assert_eq!(key_mode("stripe", "rk_test_abc"), Some("test"));
    assert_eq!(key_mode("stripe", "sk_live_abc"), Some("live"));
    assert_eq!(key_mode("stripe", "pk_test_abc"), Some("test"));
    assert_eq!(key_mode("stripe", "whsec_abc"), None);
    assert_eq!(key_mode("gocardless", "sandbox_abc"), Some("test"));
    assert_eq!(key_mode("gocardless", "live_abc"), Some("live"));
    assert_eq!(key_mode("dlocal", "anything"), None);
}

#[test]
fn each_provider_says_which_secrets_are_stored_its_mode_and_its_webhook_address() {
    let stored =
        "provider_stripe_secret_key: \"rk_test_1\"\nprovider_stripe_webhook_secret: \"\"\n";
    let mut vars = BTreeMap::new();
    vars.insert("PROVIDERS".to_string(), "stripe:test".to_string());
    vars.insert(
        "PROVIDER_STRIPE_PUBLIC".to_string(),
        "pk_test_1".to_string(),
    );
    let all = setups(Some(stored), &vars, Some("https://token.example.net"));
    assert_eq!(all.len(), PROVIDERS.len());
    let stripe = &all[0];
    assert_eq!(stripe.mode.as_deref(), Some("test"));
    assert_eq!(stripe.public.as_deref(), Some("pk_test_1"));
    assert_eq!(
        stripe.webhook_url.as_deref(),
        Some("https://token.example.net/v1/webhook/stripe")
    );
    let key = |what: &str| {
        stripe
            .secrets
            .iter()
            .find(|s| s.what == what)
            .unwrap()
            .stored
    };
    assert!(key("secret_key"));
    assert!(!key("webhook_secret"), "an empty value is not stored");
    assert!(!stripe.complete());
    let dlocal = all.iter().find(|p| p.id == "dlocal").unwrap();
    assert!(dlocal.contract && dlocal.mode.is_none() && dlocal.public.is_none());
    assert!(dlocal
        .secrets
        .iter()
        .any(|s| s.key == "provider_dlocal_trans_key"));
}

/// Every secret a provider asks for is one the token server's push sends.
#[test]
fn every_providers_secret_is_one_the_token_server_is_sent() {
    for p in PROVIDERS {
        for what in p.secrets {
            let key = secret_key(p.id, what);
            assert!(
                super::super::secrets::TOKEN_SERVER_SECRETS
                    .iter()
                    .any(|(k, _)| *k == key),
                "{key}"
            );
        }
    }
}

#[test]
fn a_test_answer_tells_a_matching_secret_from_another_and_a_live_address_from_none() {
    let stripe = provider("stripe").unwrap();
    let gc = provider("gocardless").unwrap();
    assert_eq!(verdict(&stripe, true, Some(400)), Verdict::SecretMatches);
    assert_eq!(verdict(&stripe, true, Some(401)), Verdict::SecretDiffers);
    assert_eq!(verdict(&gc, true, Some(498)), Verdict::SecretDiffers);
    assert_eq!(verdict(&gc, true, Some(204)), Verdict::SecretMatches);
    assert_eq!(verdict(&stripe, false, Some(401)), Verdict::Reachable);
    assert_eq!(verdict(&stripe, false, Some(404)), Verdict::NotOffered);
    assert_eq!(verdict(&stripe, false, Some(503)), Verdict::ServerError);
    assert_eq!(verdict(&stripe, false, None), Verdict::Unreachable);
}

#[test]
fn a_test_webhook_is_signed_the_providers_way_and_carries_no_event() {
    let stripe = provider("stripe").unwrap();
    let (body, headers, signed) = test_request(&stripe, Some("whsec_a,whsec_b"), 1_790_000_000);
    assert!(signed);
    assert!(!String::from_utf8_lossy(&body).contains("\"id\""));
    let sig = headers
        .iter()
        .find(|(k, _)| k == "stripe-signature")
        .unwrap();
    let mut payload = b"1790000000.".to_vec();
    payload.extend_from_slice(&body);
    let want = azlin_proto::hex(&azlin_proto::hmac_sha256(b"whsec_a", &payload));
    assert_eq!(sig.1, format!("t=1790000000,v1={want}"));
    let gc = provider("gocardless").unwrap();
    let (body, headers, _) = test_request(&gc, Some("gc_secret"), 0);
    let sig = headers
        .iter()
        .find(|(k, _)| k == "webhook-signature")
        .unwrap();
    assert_eq!(
        sig.1,
        azlin_proto::hex(&azlin_proto::hmac_sha256(b"gc_secret", &body))
    );
    // no stored secret, or a scheme of the provider's own keys: unsigned
    assert!(!test_request(&stripe, None, 0).2);
    assert!(!test_request(&provider("komoju").unwrap(), Some("x"), 0).2);
}
