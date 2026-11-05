//! Go-live > Payments: the payment providers the token server sells through, required before
//! going live. For each provider: whether it is offered and in which mode (test or live), its keys
//! and webhook secret (typed hidden, stored straight into the secrets store, never shown again),
//! Stripe's publishable key, the webhook address to enter at the provider (with a copy button),
//! and a test of that address. A change takes effect when the token server is deployed again
//! (Cloud services).

use azctl::api::{PayMode, PaymentsDoc, ProviderSetup, WebhookTest, WebhookVerdict, PAY_PROVIDERS};
use azul::prelude::*;

use crate::golive::{self, field, secret_field, Call, GAct, GField, Reply, Screen, StepStatus};
use crate::l10n::{t, t_args, tr, Arg};
use crate::ui::{badge, card_help, form_row, hrow, info, note, quiet, vcol, Tone};
use crate::AzCtl;

/// A provider's name as the window writes it.
#[must_use]
pub fn provider_name(id: &str) -> String {
    match id {
        "stripe" => "Stripe".to_string(),
        "gocardless" => "GoCardless".to_string(),
        "dlocal" => "dLocal".to_string(),
        "ebanx" => "EBANX".to_string(),
        "komoju" => "KOMOJU".to_string(),
        other => other.to_string(),
    }
}

/// What a provider's secret is called (`secret_key`, `webhook_secret`, ...): a key of the
/// resources.
#[must_use]
pub fn secret_label(what: &str) -> &'static str {
    match what {
        "secret_key" => "azctl-golive-pay-secret-key",
        "webhook_secret" => "azctl-golive-pay-webhook-secret",
        "login" => "azctl-golive-pay-login",
        "trans_key" => "azctl-golive-pay-trans-key",
        _ => "azctl-golive-pay-other-secret",
    }
}

/// The (i) of a provider's secret: where the provider shows it.
#[must_use]
pub fn secret_tip(what: &str) -> &'static str {
    match what {
        "secret_key" => "azctl-golive-pay-secret-key-tip",
        "webhook_secret" => "azctl-golive-pay-webhook-secret-tip",
        "login" => "azctl-golive-pay-login-tip",
        "trans_key" => "azctl-golive-pay-trans-key-tip",
        _ => "azctl-golive-pay-other-secret-tip",
    }
}

/// The payments' status: at least one provider offered with every key stored, live keys on the
/// live environment.
#[must_use]
pub fn status(doc: Option<&PaymentsDoc>, live: bool) -> StepStatus {
    let Some(d) = doc else {
        return golive::unread();
    };
    // the local environment sells through its own payment sandbox: set up as it starts
    if d.local {
        return StepStatus::done(t("azctl-golive-pay-status-local"));
    }
    let offered: Vec<&ProviderSetup> = d.offered().collect();
    if offered.is_empty() {
        return StepStatus::to_do(t("azctl-golive-pay-status-none"));
    }
    if let Some(p) = offered.iter().find(|p| !p.complete()) {
        return StepStatus::to_do(t_args("azctl-golive-pay-status-keys", &[("provider", Arg::from(provider_name(&p.id)))]));
    }
    // on live, every offered provider is in live mode: "test", "sandbox", "TEST" or any other
    // word is not
    if live {
        if let Some(p) = offered.iter().find(|p| p.mode.as_deref().and_then(PayMode::parse) != Some(PayMode::Live)) {
            return StepStatus::to_do(t_args("azctl-golive-pay-status-test", &[("provider", Arg::from(provider_name(&p.id)))]));
        }
    }
    let names: Vec<String> = offered.iter().map(|p| provider_name(&p.id)).collect();
    StepStatus::done(t_args("azctl-golive-pay-status-done", &[("providers", Arg::from(names.join(", ")))]))
}

/// A key typed for `id`'s secret `what` checked against the provider's mode `mode`: a key whose
/// prefix says the other mode is refused (the token server would refuse it at its start).
///
/// # Errors
/// An empty key, or one of the other mode.
pub fn key_input(id: &str, what: &str, mode: Option<&str>, typed: &str) -> Result<(), String> {
    let key = typed.trim();
    if key.is_empty() {
        return Err(t("azctl-golive-err-secret-empty"));
    }
    if what == "secret_key" {
        if let (Some(want), Some(is)) = (mode, azctl::api::payment_key_mode(id, key)) {
            if want != is {
                return Err(t_args(
                    "azctl-golive-pay-err-mode",
                    &[("provider", Arg::from(provider_name(id))), ("is", Arg::from(mode_words(is))), ("want", Arg::from(mode_words(want)))],
                ));
            }
        }
    }
    Ok(())
}

/// Stripe's publishable key as typed: blank (none) or `pk_...`.
///
/// # Errors
/// Anything else.
pub fn public_input(typed: &str) -> Result<String, String> {
    let k = typed.trim();
    if k.is_empty() || k.starts_with("pk_") {
        Ok(k.to_string())
    } else {
        Err(t("azctl-golive-pay-err-public"))
    }
}

/// A mode in words.
#[must_use]
pub fn mode_words(mode: &str) -> String {
    t(match PayMode::parse(mode) {
        Some(PayMode::Live) => "azctl-golive-pay-mode-live",
        _ => "azctl-golive-pay-mode-test",
    })
}

/// What a webhook test found, in a sentence and a tone.
#[must_use]
pub fn verdict_words(test: &WebhookTest) -> (String, Tone) {
    let (key, tone) = match test.verdict {
        WebhookVerdict::SecretMatches => ("azctl-golive-pay-test-matches", Tone::Ok),
        WebhookVerdict::SecretDiffers => ("azctl-golive-pay-test-differs", Tone::Bad),
        WebhookVerdict::Reachable => ("azctl-golive-pay-test-reachable", Tone::Ok),
        WebhookVerdict::NotOffered => ("azctl-golive-pay-test-not-offered", Tone::Warn),
        WebhookVerdict::ServerError => ("azctl-golive-pay-test-server-error", Tone::Bad),
        WebhookVerdict::Unreachable => ("azctl-golive-pay-test-unreachable", Tone::Bad),
        WebhookVerdict::Unexpected => ("azctl-golive-pay-test-unexpected", Tone::Warn),
    };
    let status = test.status.map_or_else(|| "-".to_string(), |s| s.to_string());
    (t_args(key, &[("status", Arg::from(status))]), tone)
}

fn setup<'a>(s: &'a AzCtl, id: &str) -> Option<&'a ProviderSetup> {
    golive::payments_doc(s)?.providers.iter().find(|p| p.id == id)
}

pub(crate) fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &GAct) {
    match a {
        GAct::PaymentsMode { id, mode } => {
            let call = Call::PaymentsMode {
                id: (*id).to_string(),
                mode: mode.map(str::to_string),
            };
            golive::submit(app, s, info, &call, Vec::new());
        }
        GAct::PaymentsSecret { id, what } => {
            let mode = setup(s, id).and_then(|p| p.mode.clone());
            let f = GField::PaySecret(id, what);
            match key_input(id, what, mode.as_deref(), s.golive.get(f)) {
                Ok(()) => {
                    let key = format!("token-server.provider_{id}_{what}");
                    golive::store_secret(app, s, info, &key, f);
                }
                Err(why) => golive::refuse(s, &why),
            }
        }
        GAct::PaymentsPublic => match public_input(s.golive.get(GField::PayPublic)) {
            Ok(key) => {
                golive::submit(app, s, info, &Call::PaymentsPublic { key }, Vec::new());
            }
            Err(why) => golive::refuse(s, &why),
        },
        GAct::WebhookTest(id) => {
            let call = Call::WebhookTest { id: (*id).to_string() };
            golive::read(app, s, info, &golive::webhook_key(id), &call, false);
        }
        _ => {}
    }
}

/// One provider: its mode buttons; once offered, its keys, its webhook address and the test.
fn provider_card(s: &AzCtl, app: &RefAny, id: &'static str, what: &'static [&'static str], p: Option<&ProviderSetup>) -> Dom {
    let stem = format!("golive-pay-{id}");
    let mode = p.and_then(|p| p.mode.as_deref());
    let mut body = vcol("gap: 8px; min-width: 0px;", Vec::new());
    let mode_badge = match mode {
        Some(m) => badge(mode_words(m), if PayMode::parse(m) == Some(PayMode::Live) { Tone::Ok } else { Tone::Warn }),
        None => badge(t("azctl-golive-pay-off"), Tone::Muted),
    };
    body.add_child(form_row(vec![
        mode_badge,
        golive::button(
            "azctl-golive-pay-offer-test",
            &format!("{stem}-test"),
            app,
            GAct::PaymentsMode { id, mode: Some("test") },
        ),
        golive::button(
            "azctl-golive-pay-offer-live",
            &format!("{stem}-live"),
            app,
            GAct::PaymentsMode { id, mode: Some("live") },
        ),
        golive::button("azctl-golive-pay-offer-off", &format!("{stem}-off"), app, GAct::PaymentsMode { id, mode: None }),
    ]));
    let any_stored = p.is_some_and(|p| p.secrets.iter().any(|x| x.stored));
    if mode.is_some() || any_stored {
        for w in what {
            let stored = p.and_then(|p| p.secrets.iter().find(|x| x.what == *w)).is_some_and(|x| x.stored);
            body.add_child(form_row(vec![
                secret_field(secret_label(w), GField::PaySecret(id, w), s, app, &format!("{stem}-{w}"), 280.0),
                golive::button(
                    "azctl-golive-save-secret",
                    &format!("{stem}-{w}-save"),
                    app,
                    GAct::PaymentsSecret { id, what: w },
                ),
                if stored {
                    badge(t("azctl-golive-stored"), Tone::Ok)
                } else {
                    badge(t("azctl-golive-not-stored"), Tone::Warn)
                },
                info(secret_tip(w)),
            ]));
        }
        if id == "stripe" {
            let current = p.and_then(|p| p.public.clone()).unwrap_or_default();
            body.add_child(form_row(vec![
                field("azctl-golive-pay-public", GField::PayPublic, s, app, &format!("{stem}-public"), &current, 280.0),
                golive::button("azctl-golive-pay-public-save", &format!("{stem}-public-save"), app, GAct::PaymentsPublic),
                info("azctl-golive-pay-public-tip"),
            ]));
        }
        if let Some(url) = p.and_then(|p| p.webhook_url.clone()) {
            body.add_child(hrow(
                "gap: 6px; min-width: 0px;",
                vec![
                    quiet(t("azctl-golive-pay-webhook-url")),
                    crate::ui::para(url.clone(), crate::look::MONO),
                    golive::copy_button("azctl-golive-pay-webhook-url", &url, app, &format!("{stem}-url-copy")),
                    info("azctl-golive-pay-webhook-url-tip"),
                ],
            ));
        }
        body.add_child(form_row(vec![golive::button(
            "azctl-golive-pay-test",
            &format!("{stem}-webhook-test"),
            app,
            GAct::WebhookTest(id),
        )]));
        let key = golive::webhook_key(id);
        let _ = golive::slot(s, app, &key, "azctl-golive-pay-test", &mut body);
        if let Some(Reply::Webhook(test)) = golive::reply(s, &key) {
            let (words, tone) = verdict_words(test);
            body.add_child(note(words, tone));
        }
    }
    let help = if PAY_PROVIDERS.iter().any(|x| x.id == id && x.contract) {
        "azctl-golive-pay-contract-tip"
    } else {
        "azctl-golive-pay-signup-tip"
    };
    card_help(&provider_name(id), help, Vec::new(), body)
}

/// The screen: every provider, and where a change takes effect.
pub fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let _ = golive::slot(s, app, golive::PAYMENTS_KEY, "azctl-golive-section-payments", col);
    let doc = golive::payments_doc(s);
    if doc.is_some_and(|d| d.local) {
        col.add_child(note(tr("azctl-golive-pay-status-local"), Tone::Muted));
        return;
    }
    for p in PAY_PROVIDERS {
        col.add_child(provider_card(s, app, p.id, p.secrets, doc.and_then(|d| d.providers.iter().find(|x| x.id == p.id))));
    }
    col.add_child(form_row(vec![
        quiet(tr("azctl-golive-pay-takes-effect")),
        golive::button("azctl-golive-open-cloud", "golive-pay-open-cloud", app, GAct::Screen(Screen::Cloud)),
    ]));
}

#[cfg(test)]
#[path = "tests/golive_payments_tests.rs"]
mod tests;
