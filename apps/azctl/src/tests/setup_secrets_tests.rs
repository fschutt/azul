//! The passwords and keys screen without a window: every secret it offers is one the setup
//! status reports, has words and a tooltip, and is checked before it is stored.

use super::*;
use crate::setup::refusal;

#[test]
fn every_secret_of_the_screen_is_one_the_status_reports() {
    for g in groups() {
        for x in g.secrets {
            assert!(azctl::api::KNOWN_SECRETS.contains(&x.key), "{} is not reported", x.key);
            assert!(azctl::api::secret_key_ok(x.key), "{}", x.key);
        }
    }
    assert_eq!(find("offsite.url").map(|x| x.shape), Some(Shape::Https));
    assert!(find("offsite.password").is_some_and(|x| x.hidden));
    assert!(find("watcher.discord_webhook").is_none(), "the alert channels have their own screen");
}

#[test]
fn every_secret_has_words_and_a_tooltip_in_a_full_sentence() {
    crate::l10n::in_english();
    for g in groups() {
        assert_ne!(crate::l10n::t(g.title), g.title);
        assert!(crate::l10n::t(g.tip).ends_with('.'), "{}", g.tip);
        for x in g.secrets {
            assert_ne!(crate::l10n::t(x.label), x.label);
            let tip = crate::l10n::t(x.tip);
            assert!(tip.ends_with('.'), "{}: {tip}", x.tip);
        }
    }
}

#[test]
fn a_value_is_checked_before_it_is_stored_and_never_becomes_a_word() {
    crate::l10n::in_english();
    let url = find("offsite.url").expect("known");
    assert!(refusal(&url, "").is_some());
    assert!(refusal(&url, "s3.example.com").is_some(), "an address over https");
    assert!(refusal(&url, "https://").is_some());
    assert_eq!(refusal(&url, " https://s3.example.com "), None);
    let token = find("cloudflare.token").expect("known");
    assert_eq!(refusal(&token, "abc"), None);
    let call = crate::setup::calls::SetupCall::SecretSet { key: "cloudflare.token".to_string() };
    assert_eq!(call.args(), ["setup", "secret-set", "--key", "cloudflare.token"]);
    let mut forms = crate::setup::SetupForms::default();
    forms.set(SECRET_VALUE, "the-token");
    assert_eq!(crate::setup::vars_for(&forms, call.command())[0].1, "the-token");
}
