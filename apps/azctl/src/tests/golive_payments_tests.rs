//! Payments: the step's status, a key typed for a provider's mode, Stripe's publishable key, and
//! what a webhook test's verdict says.

use super::*;
use crate::golive::StepState;
use azctl::api::PaymentSecret;

fn provider(id: &str, mode: Option<&str>, complete: bool) -> ProviderSetup {
    ProviderSetup {
        id: id.into(),
        mode: mode.map(str::to_string),
        secrets: vec![
            PaymentSecret {
                key: format!("provider_{id}_secret_key"),
                what: "secret_key".into(),
                stored: true,
            },
            PaymentSecret {
                key: format!("provider_{id}_webhook_secret"),
                what: "webhook_secret".into(),
                stored: complete,
            },
        ],
        ..ProviderSetup::default()
    }
}

#[test]
fn payments_need_a_provider_with_its_keys_and_live_mode_on_live() {
    let _words = crate::l10n::in_english();
    assert_eq!(status(None, false).state, StepState::Unknown);
    let local = PaymentsDoc {
        local: true,
        ..PaymentsDoc::default()
    };
    assert_eq!(status(Some(&local), false).state, StepState::Done, "its sandbox is set up as it starts");
    let mut d = PaymentsDoc {
        env: "trial".into(),
        providers: vec![provider("stripe", None, true), provider("gocardless", None, true)],
        ..PaymentsDoc::default()
    };
    assert_eq!(status(Some(&d), false).state, StepState::ToDo, "none offered");
    d.providers[0] = provider("stripe", Some("test"), false);
    let st = status(Some(&d), false);
    assert_eq!(st.state, StepState::ToDo);
    assert!(st.detail.contains("Stripe"), "{}", st.detail);
    d.providers[0] = provider("stripe", Some("test"), true);
    assert_eq!(status(Some(&d), false).state, StepState::Done);
    assert_eq!(status(Some(&d), true).state, StepState::ToDo, "test mode on live");
    d.providers[0] = provider("stripe", Some("live"), true);
    let st = status(Some(&d), true);
    assert_eq!(st.state, StepState::Done);
    assert!(st.detail.contains("Stripe"), "{}", st.detail);
}

/// TESTREVIEW27 golive_payments_tests.rs:29: on live, only a provider in `live` mode is done; a
/// mode of `sandbox`, `TEST` or anything else than `live` read as done before (only `test` was
/// caught). Off live, any mode is done.
#[test]
fn a_mode_other_than_live_is_not_done_on_live() {
    let _words = crate::l10n::in_english();
    for mode in ["test", "sandbox", "TEST", "Live", "live ", ""] {
        let d = PaymentsDoc {
            env: "live".into(),
            providers: vec![provider("stripe", Some("live"), true), provider("gocardless", Some(mode), true)],
            ..PaymentsDoc::default()
        };
        let st = status(Some(&d), true);
        assert_eq!(st.state, StepState::ToDo, "{mode:?} on live");
        assert!(st.detail.contains("GoCardless"), "{mode:?}: {}", st.detail);
        assert_eq!(status(Some(&d), false).state, StepState::Done, "{mode:?} off live");
    }
    let d = PaymentsDoc {
        env: "live".into(),
        providers: vec![provider("stripe", Some("live"), true), provider("gocardless", Some("live"), true)],
        ..PaymentsDoc::default()
    };
    assert_eq!(status(Some(&d), true).state, StepState::Done);
}

#[test]
fn a_key_of_the_other_mode_is_refused_before_it_is_stored() {
    let _words = crate::l10n::in_english();
    assert!(key_input("stripe", "secret_key", Some("test"), "rk_test_1").is_ok());
    let why = key_input("stripe", "secret_key", Some("test"), "rk_live_1").unwrap_err();
    assert!(why.contains("Stripe") && !why.starts_with("azctl-"), "{why}");
    assert!(key_input("gocardless", "secret_key", Some("live"), "sandbox_1").is_err());
    // a webhook secret has no mode in its prefix; a provider not offered yet takes any key
    assert!(key_input("stripe", "webhook_secret", Some("live"), "whsec_1").is_ok());
    assert!(key_input("stripe", "secret_key", None, "rk_live_1").is_ok());
    assert!(key_input("stripe", "secret_key", Some("test"), "  ").is_err());
}

#[test]
fn stripes_publishable_key_starts_with_pk_or_is_blank() {
    let _words = crate::l10n::in_english();
    assert_eq!(public_input(" pk_test_1 "), Ok("pk_test_1".to_string()));
    assert_eq!(public_input(""), Ok(String::new()));
    assert!(public_input("sk_test_1").is_err());
}

#[test]
fn a_webhook_tests_verdict_says_what_it_found_in_words() {
    let _words = crate::l10n::in_english();
    let test = |verdict, status| WebhookTest {
        provider: "stripe".into(),
        url: "https://token.example.net/v1/webhook/stripe".into(),
        signed: true,
        status,
        verdict,
    };
    let (ok, tone) = verdict_words(&test(WebhookVerdict::SecretMatches, Some(400)));
    assert!(!ok.starts_with("azctl-") && matches!(tone, Tone::Ok), "{ok}");
    let (bad, tone) = verdict_words(&test(WebhookVerdict::SecretDiffers, Some(401)));
    assert!(matches!(tone, Tone::Bad) && bad != ok, "{bad}");
    let (none, _) = verdict_words(&test(WebhookVerdict::Unreachable, None));
    assert!(!none.starts_with("azctl-"), "{none}");
}

#[test]
fn every_provider_has_a_name_and_each_secret_its_words() {
    let _words = crate::l10n::in_english();
    for p in PAY_PROVIDERS {
        assert_ne!(provider_name(p.id), "");
        for w in p.secrets {
            assert!(!t(secret_label(w)).starts_with("azctl-"), "{w}");
            assert!(!t(secret_tip(w)).starts_with("azctl-"), "{w}");
        }
    }
}
