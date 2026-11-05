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

/// A control database that answers nothing: the webhook test's answers come before any read.
struct NoDb;

impl azlin_proto::hrana::HttpPost for NoDb {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        _body: Vec<u8>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        Box::pin(async { Err("no database in this test".to_string()) })
    }
}

/// Keys the token server takes for provider `id` in test mode, with `hook` as its webhook
/// secret.
fn token_server_keys(id: &str, hook: &str) -> azlin_token::providers::Secrets {
    use azlin_token::providers::{Mode, Secrets};
    let (secret, public, methods, login, trans): (&str, Option<&str>, Vec<&str>, _, _) = match id {
        "stripe" => (
            "sk_test_paysetup",
            Some("pk_test_paysetup"),
            vec![],
            None,
            None,
        ),
        "gocardless" => ("sandbox_paysetup", None, vec![], None, None),
        "dlocal" => (
            "dlocal-secret",
            None,
            vec!["pix"],
            Some("dlocal-login"),
            Some("dlocal-trans"),
        ),
        "ebanx" => ("ebanx-integration-key", None, vec!["pix"], None, None),
        "komoju" => ("komoju-secret", None, vec!["konbini"], None, None),
        other => panic!("no keys for {other}"),
    };
    Secrets {
        id: id.into(),
        mode: Mode::Test,
        secret_key: secret.into(),
        webhook_secrets: vec![hook.into()],
        public: public.map(str::to_string),
        api_base: None,
        fields_page: None,
        test_clocks: false,
        methods: methods.into_iter().map(str::to_string).collect(),
        login: login.map(|l: &str| l.into()),
        trans_key: trans.map(|t: &str| t.into()),
        timeout_secs: None,
        page_hosts: Vec::new(),
        jws_key: None,
        jws_kid: None,
        notify_key: None,
        notify_fingerprint: None,
    }
}

/// TESTREVIEW27 paysetup_tests.rs:109: the webhook test's verdicts read the token server's own
/// answers, not a hand-kept copy of them. Per provider, the refusal status azctl expects is the
/// one its adapter refuses with; and a test webhook sent through the token server's router (the
/// route `/v1/webhook/<id>` and the adapter's signature check) signed with the server's secret
/// reads as SecretMatches, signed with another as SecretDiffers, unsigned as Reachable. Before,
/// a drift of either told the operator "secret matches" for webhooks that would all be refused.
#[tokio::test]
async fn the_webhook_test_verdict_matches_the_token_servers_answer() {
    use azlin_token::providers::Providers;
    let now = 1_790_000_000;
    let hook_of = |id: &str| match id {
        "stripe" => "whsec_paysetup_server".to_string(),
        "ebanx" => "ebanx-hook-token-0123456789".to_string(),
        other => format!("{other}-paysetup-server"),
    };
    let other_of = |id: &str| match id {
        "stripe" => "whsec_paysetup_another".to_string(),
        other => format!("{other}-paysetup-another"),
    };
    for p in PROVIDERS {
        let keys = token_server_keys(p.id, &hook_of(p.id));
        let list = Providers::build(vec![keys], false, "https://pay.example.com")
            .unwrap_or_else(|e| panic!("{}: {e}", p.id));
        assert_eq!(list.list.len(), 1, "{}", p.id);
        assert_eq!(
            list.list[0].adapter.refusal_status(),
            p.refusal,
            "{}: azctl's refusal is not the adapter's",
            p.id
        );
        let cfg = azlin_token::Config {
            token_master: [7u8; 32].into(),
            token_masters: Vec::new(),
            dev: false,
            long_lived: false,
            issuer_keys: Default::default(),
            base_url: String::new(),
            state_dir: None,
            year: 0,
            webhook_secret: None,
            cash: None,
        };
        let db = azlin_proto::hrana::Client::new(NoDb, "http://db.invalid", None);
        let svc = azlin_token::Service::new(db, cfg).with_providers(list, None);
        let send = |secret: Option<String>| {
            let svc = &svc;
            async move {
                let (body, headers, signed) = test_request(&p, secret.as_deref(), now);
                let req = azlin_token::Request {
                    method: "POST".into(),
                    path: format!("/v1/webhook/{}", p.id),
                    query: None,
                    headers,
                    body,
                    client_ip: Some("192.0.2.1".into()),
                };
                let status = svc.handle(req, now).await.status;
                (signed, verdict(&p, signed, Some(status)), status)
            }
        };
        let (signed, v, status) = send(None).await;
        assert!(!signed);
        assert_eq!(v, Verdict::Reachable, "{} unsigned: {status}", p.id);
        let (signed, v, status) = send(Some(hook_of(p.id))).await;
        if signed {
            assert_eq!(
                v,
                Verdict::SecretMatches,
                "{} with its secret: {status}",
                p.id
            );
            let (_, v, status) = send(Some(other_of(p.id))).await;
            assert_eq!(v, Verdict::SecretDiffers, "{} with another: {status}", p.id);
        } else {
            // a scheme of the provider's own keys: the test cannot sign it
            assert_eq!(v, Verdict::Reachable, "{}: {status}", p.id);
        }
    }
    // the two the test signs are signed
    for id in ["stripe", "gocardless"] {
        assert!(
            test_request(&provider(id).unwrap(), Some("x"), now).2,
            "{id}"
        );
    }
}

/// REVIEW28 C6-20: `workers::stored_file` read `None` for a secrets store that did not open, a
/// file that was not there and a file that did not decrypt alike, and `cash_key` took `None` for
/// "no cash key stored": it made a new one and stored it. When the first decryption failed (a
/// cancelled keychain prompt) and the second, inside `secrets::set`, worked, the stored key was
/// written over, and every activation code issued under it stopped verifying.
#[test]
fn c6_20_a_cash_key_is_not_made_when_the_stored_file_cannot_be_read() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    use super::super::secrets;
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    let mut cfg = CtlConfig::default();
    secrets::init(&mut cfg, true).expect("secrets init");
    let path = "trial/token-server.cash_key";
    secrets::set(&cfg, path, "the-key-of-the-open-codes").expect("secrets set");

    // one prompt cancelled: the first decryption fails, the second would work
    store.fail_next_reads(1);
    let e = cash_key(&cfg, "trial")
        .expect_err("C6-20: a stored file that did not open was taken for no cash key");
    let said = format!("{e:#}");
    assert!(
        said.contains(LOCKED),
        "the keychain's reason is the error's: {said}"
    );
    assert_eq!(super::super::out::kind_of(&e), out::FAILED, "{said}");
    assert_eq!(
        secrets::get(&cfg, path).unwrap(),
        "the-key-of-the-open-codes",
        "C6-20: the stored cash key was written over"
    );

    // it opens: a key that is stored stays (the refusal), and none stored makes one
    let e = cash_key(&cfg, "trial").expect_err("a cash key is stored");
    assert_eq!(super::super::out::kind_of(&e), out::REFUSED);
    secrets::set(&cfg, path, "").unwrap();
    cash_key(&cfg, "trial").expect("no key stored: one is made");
    assert_ne!(secrets::get(&cfg, path).unwrap(), "");
}

/// C6-20: the payments setup says its secrets show as not stored because the stored file could not
/// be read, not because they are missing.
#[test]
fn c6_20_the_payments_doc_says_when_the_stored_file_could_not_be_read() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    use super::super::secrets;
    let dir = tempfile::tempdir().unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    let mut cfg = CtlConfig::default();
    secrets::init(&mut cfg, true).expect("secrets init");
    secrets::set(
        &cfg,
        "trial/token-server.provider_stripe_webhook_secret",
        "whsec_1",
    )
    .unwrap();
    secrets::set(&cfg, "trial/token-server.cash_key", "k").unwrap();
    let d = doc(&cfg, "trial");
    assert_eq!(d.problem, None);
    assert!(d.cash_key);
    let stripe = d.providers.iter().find(|p| p.id == "stripe").unwrap();
    assert!(stripe
        .secrets
        .iter()
        .any(|s| s.what == "webhook_secret" && s.stored));

    store.lock_up(true);
    let d = doc(&cfg, "trial");
    let why = d.problem.clone().expect("the doc says why");
    assert!(why.contains(LOCKED), "{why}");
    assert!(!d.cash_key, "nothing was read");
    // the JSON of a doc without a problem has none (the field is added, not always there)
    store.lock_up(false);
    let json = serde_json::to_value(doc(&cfg, "trial")).unwrap();
    assert!(json.get("problem").is_none(), "{json}");
    let json = serde_json::to_value(&d).unwrap();
    assert!(json.get("problem").is_some(), "{json}");
}
