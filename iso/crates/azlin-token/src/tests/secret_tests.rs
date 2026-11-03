//! ARCH27 RF10 (class K11): the token server's secrets never print - the cash key, the Turso
//! Platform token, a provider's keys and client secret, the config's masters and issuer keys -
//! and what token.json kept, it still keeps.

use crate::providers::{keys_from_env, Surface};

const NEVER: &str = "k11-never-in-a-log";

/// `CashConfig` and `TursoPlatform` derived `Debug` over their key and token (PATTERN
/// upkeep.rs:34-36): a logged configuration carried them. Neither shows now; the code made with
/// the cash key is still the one its key makes.
#[test]
fn k11_the_cash_key_and_the_platform_token_never_print() {
    let cash = crate::cash::CashConfig::from_parts(
        Some(format!("cash-{NEVER}")),
        Some(r#"{"name": "Operator", "lines": ["Box 1", "12345 Town"]}"#),
    )
    .unwrap()
    .expect("both given");
    let p = crate::upkeep::TursoPlatform {
        api_token: format!("platform-{NEVER}").into(),
        org: "acme".into(),
        database: "azlin-trial".into(),
        base: None,
    };
    let shown = format!("{cash:?} {p:?}");
    assert!(!shown.contains(NEVER), "{shown}");
    assert!(
        shown.contains("acme") && shown.contains("Operator"),
        "{shown}"
    );
    assert!(
        cash.code_for("ck_aaaaaaaaaaaaaaaaaaaaaaaaaa", 4990)
            .is_some(),
        "the key still works"
    );
    // a broken address is named without its text (serde quotes it)
    let e = crate::cash::CashConfig::from_parts(
        Some("k".into()),
        Some(r#"{"name": "Operator", "lines": "Hauptstr. 1 secret-address"}"#),
    )
    .expect_err("not an address");
    assert!(!e.contains("secret-address"), "{e}");
}

/// Every provider's credentials as the Worker reads them - the secret key, the webhook secrets,
/// the login (dLocal's X-Login), the trans key and the JWS key - and the client secret of a fields
/// surface: no `Debug` shows any of them (the derived one replaced the hand-written redaction, and
/// TESTREVIEW27 report 4 found the login in it).
#[test]
fn k11_every_providers_credentials_and_a_client_secret_never_print() {
    let ids = [
        "stripe",
        "gocardless",
        "dlocal",
        "ebanx",
        "komoju",
        "fake-stripe",
    ];
    let credentials = [
        "SECRET_KEY",
        "WEBHOOK_SECRET",
        "LOGIN",
        "TRANS_KEY",
        "JWS_KEY",
    ];
    let mut vars = std::collections::BTreeMap::new();
    let list: Vec<String> = ids.iter().map(|id| format!("{id}:test")).collect();
    vars.insert("PROVIDERS".to_string(), list.join(","));
    for id in ids {
        let name = crate::providers::env_name(id);
        for what in credentials {
            vars.insert(
                format!("PROVIDER_{name}_{what}"),
                format!("{}-{id}-{NEVER}", what.to_ascii_lowercase()),
            );
        }
    }
    let keys = keys_from_env(&|k: &str| vars.get(k).cloned()).expect("parsed");
    assert_eq!(keys.len(), ids.len());
    for k in &keys {
        // every credential was read, so its absence below is the Debug's doing
        assert!(k.secret_key.expose().contains(NEVER), "{}", k.id);
        assert!(k.webhook_secrets.iter().all(|w| w.expose().contains(NEVER)));
        for c in [&k.login, &k.trans_key, &k.jws_key] {
            assert!(
                c.as_ref().is_some_and(|v| v.expose().contains(NEVER)),
                "{}",
                k.id
            );
        }
    }
    let shown = format!("{keys:?} {keys:#?}");
    assert!(!shown.contains(NEVER), "{shown}");
    for id in ids {
        assert!(shown.contains(id), "{shown}");
    }
    let s = Surface::Fields {
        page: "https://pay.azlin.io/fields/stripe/v1".into(),
        publishable_key: "pk_test_1".into(),
        client_secret: format!("cs_{NEVER}").into(),
    };
    assert!(!format!("{s:?}").contains(NEVER));
    assert_eq!(
        s.to_json()["client_secret"],
        format!("cs_{NEVER}"),
        "the app gets it"
    );
}

/// The config's masters and issuer keys: `Debug` shows none of them, `token.json` keeps them as
/// before (the masters and the issuer keys, never the webhook secret).
#[test]
fn k11_the_configs_keys_never_print_and_token_json_keeps_them() {
    let mut cfg = crate::tests::service(false).config();
    cfg.token_masters = vec![azlin_proto::master::MasterKey::new(1, [9; 32])
        .entry()
        .into()];
    cfg.issuer_keys
        .insert("100GB/2026".into(), format!("pem-{NEVER}").into());
    cfg.webhook_secret = Some(format!("whsec-{NEVER}").into());
    let shown = format!("{cfg:?}");
    assert!(!shown.contains(NEVER), "{shown}");
    assert!(
        !shown.contains(&azlin_proto::b64(&[9u8; 32])),
        "a master's base64: {shown}"
    );
    let saved = serde_json::to_string(&cfg).unwrap();
    assert!(saved.contains(&format!("pem-{NEVER}")), "{saved}");
    assert!(!saved.contains(&format!("whsec-{NEVER}")), "{saved}");
    let back: crate::Config = serde_json::from_str(&saved).unwrap();
    assert_eq!(back.masters(), cfg.masters());
    assert_eq!(back.token_master, cfg.token_master);
}
