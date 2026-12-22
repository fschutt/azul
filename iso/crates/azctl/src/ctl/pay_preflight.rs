//! `azctl golive payments`: may this environment take money? Every line is one thing that is right, or what is wrong and the
//! command or the place that mends it. Then the steps only a person with the Stripe account can do, in order, each with one
//! command.
//!
//! The checks ask Stripe with the stored restricted key and change nothing there: a read of a list (one row), or a write
//! without its fields, which Stripe refuses for the missing fields when the key may do it and for the key when it may
//! not. In the local environment the same questions go to the payment sandbox.

use azlin_token::providers::{Http, HttpRequest};
use serde::Serialize;

use super::config::CtlConfig;
use super::paysetup::{self, EndpointEvents};
use super::{payments, workers};

/// What the token server's code needs of the key (docs/PRICES.md §13.4): name on Stripe's page, method, path.
const NEEDS: [(&str, &str, &str); 10] = [
    ("Checkout Sessions: Write", "POST", "/v1/checkout/sessions"),
    ("Refunds: Write", "POST", "/v1/refunds"),
    (
        "Subscriptions: Write",
        "DELETE",
        "/v1/subscriptions/sub_azctl_asks_whether_it_may",
    ),
    ("PaymentIntents: Read", "GET", "/v1/payment_intents?limit=1"),
    ("Invoices: Read", "GET", "/v1/invoices?limit=1"),
    ("Disputes: Read", "GET", "/v1/disputes?limit=1"),
    ("Customers: Read", "GET", "/v1/customers?limit=1"),
    ("Events: Read", "GET", "/v1/events?limit=1"),
    (
        "Webhook Endpoints: Read",
        "GET",
        "/v1/webhook_endpoints?limit=1",
    ),
    (
        "Checkout Sessions: Read",
        "GET",
        "/v1/checkout/sessions?limit=1",
    ),
];

/// What a key that leaks must not be able to do.
const TOO_MUCH: [(&str, &str, &str); 2] = [
    ("Payouts: Write", "POST", "/v1/payouts"),
    ("Balance: Read", "GET", "/v1/balance"),
];

/// Every event the token server reads (docs/PRICES.md §13.4).
pub const EVENTS: [&str; 18] = [
    "checkout.session.completed",
    "checkout.session.async_payment_succeeded",
    "checkout.session.async_payment_failed",
    "checkout.session.expired",
    "payment_intent.processing",
    "payment_intent.succeeded",
    "payment_intent.payment_failed",
    "payment_intent.requires_action",
    "charge.succeeded",
    "charge.dispute.created",
    "charge.dispute.closed",
    "refund.created",
    "refund.updated",
    "refund.failed",
    "invoice.paid",
    "invoice.payment_failed",
    "invoice.payment_action_required",
    "customer.subscription.deleted",
];

/// Those without which nothing is booked wrongly: the app asks the provider itself (§13.4.1).
const EVENTS_OF_THE_BANK_STEP: [&str; 2] = [
    "payment_intent.requires_action",
    "invoice.payment_action_required",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Ok,
    /// It works without it, and something is worse.
    Better,
    /// No money until this is mended.
    Fix,
}

/// One thing that was looked at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub what: String,
    pub state: State,
    pub say: String,
}

/// A step of the owner's: only the account's holder can do it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    pub say: String,
    pub command: String,
}

/// `golive payments --json`.
#[derive(Debug, Clone, Serialize)]
pub struct Doc {
    pub env: String,
    pub ready: bool,
    pub lines: Vec<Line>,
    pub steps: Vec<Step>,
}

/// What the checks go by.
pub struct Setup {
    pub live: bool,
    /// `https://api.stripe.com`, or the sandbox's stand-in.
    pub api: String,
    pub key: String,
    pub public: Option<String>,
    pub webhook_secret: bool,
}

fn line(what: &str, state: State, say: impl Into<String>) -> Line {
    Line {
        what: what.into(),
        state,
        say: say.into(),
    }
}

/// Asks Stripe one thing: the status of the answer.
async fn status(
    http: &dyn Http,
    setup: &Setup,
    method: &'static str,
    path: &str,
) -> Result<u16, String> {
    let url = format!("{}{path}", setup.api.trim_end_matches('/'));
    let req = HttpRequest {
        method,
        url: &url,
        body: None,
        content_type: None,
        accept: Some("application/json"),
        bearer: Some(&setup.key),
        headers: vec![("user-agent", format!("azctl/{}", azlin_proto::version()))],
        timeout: Some(std::time::Duration::from_secs(20)),
    };
    http.send(req).await.map(|reply| reply.status)
}

/// The key: its kind, its mode, what it may do and what it must not.
pub async fn key_lines(http: &dyn Http, setup: &Setup) -> Vec<Line> {
    let wanted = if setup.live { "live" } else { "test" };
    let mut out = Vec::new();
    match paysetup::key_mode("stripe", &setup.key) {
        Some(mode) if mode == wanted => {}
        Some(mode) => {
            out.push(line(
                "key",
                State::Fix,
                format!(
                    "the stored key is a {mode} key, and this environment takes a {wanted} key"
                ),
            ));
            return out;
        }
        None => {
            out.push(line(
                "key",
                State::Fix,
                format!("the stored key is none of Stripe's (rk_{wanted}_...)"),
            ));
            return out;
        }
    }
    if setup.key.trim().starts_with("rk_") {
        out.push(line("key", State::Ok, format!("a restricted {wanted} key")));
    } else {
        out.push(line(
            "key",
            State::Fix,
            "a secret key can do everything, also pay out: store a restricted key (rk_...)",
        ));
    }
    for (right, method, path) in NEEDS {
        match status(http, setup, method, path).await {
            Ok(401) => {
                out.push(line(
                    "key",
                    State::Fix,
                    "Stripe does not know this key: it was rolled or deleted",
                ));
                return out;
            }
            Ok(403) => out.push(line(
                right,
                State::Fix,
                "the key lacks this right: edit it in Workbench, API keys",
            )),
            // allowed: a list, or a write refused for its missing fields or its object that does not exist
            Ok(200..=299 | 400 | 404) => out.push(line(right, State::Ok, "allowed")),
            Ok(other) => out.push(line(
                right,
                State::Fix,
                format!("Stripe answered {other}: nothing is known, run this again"),
            )),
            Err(why) => {
                out.push(line(
                    right,
                    State::Fix,
                    format!("Stripe could not be asked: {why}"),
                ));
                return out;
            }
        }
    }
    for (right, method, path) in TOO_MUCH {
        match status(http, setup, method, path).await {
            Ok(403) => out.push(line(right, State::Ok, "not allowed, as it should be")),
            Ok(200..=299 | 400 | 404) => {
                out.push(line(
                    right,
                    State::Better,
                    "the key can do this and never needs it: take the right away",
                ));
            }
            _ => {}
        }
    }
    out
}

/// The address Stripe sends its events to, and which ones.
#[must_use]
pub fn event_lines(found: &EndpointEvents) -> Vec<Line> {
    if let Some(why) = &found.problem {
        return vec![line(
            "webhook",
            State::Fix,
            format!(
                "{}: {why}",
                if found.url.is_empty() {
                    "the address"
                } else {
                    &found.url
                }
            ),
        )];
    }
    let mut out = vec![line("webhook", State::Ok, found.url.clone())];
    let has = |event: &&str| found.enabled.iter().any(|e| e == "*" || e == *event);
    let missing: Vec<&str> = EVENTS.iter().copied().filter(|e| !has(e)).collect();
    let (soft, hard): (Vec<&str>, Vec<&str>) = missing
        .into_iter()
        .partition(|e| EVENTS_OF_THE_BANK_STEP.contains(e));
    if !hard.is_empty() {
        out.push(line(
            "events",
            State::Fix,
            format!("the endpoint does not send {}", hard.join(", ")),
        ));
    }
    if !soft.is_empty() {
        out.push(line(
            "events",
            State::Better,
            format!(
                "add {}: a renewal the bank wants confirmed is seen sooner",
                soft.join(", ")
            ),
        ));
    }
    if hard.is_empty() && soft.is_empty() {
        out.push(line("events", State::Ok, "all are sent"));
    }
    out
}

/// The publishable key, the webhook's secret and the tax settings.
#[must_use]
pub fn setting_lines(setup: &Setup, tax: &std::collections::BTreeMap<String, String>) -> Vec<Line> {
    let wanted = if setup.live { "live" } else { "test" };
    let mut out = Vec::new();
    out.push(match setup.public.as_deref().map(str::trim) {
        Some(key)
            if key.starts_with("pk_") && paysetup::key_mode("stripe", key) == Some(wanted) =>
        {
            line("publishable key", State::Ok, format!("a {wanted} key"))
        }
        Some(key) if key.starts_with("pk_") => line(
            "publishable key",
            State::Fix,
            format!("it is no {wanted} key: the card page would not load"),
        ),
        _ => line(
            "publishable key",
            State::Fix,
            "none is set: the card page has no key",
        ),
    });
    out.push(if setup.webhook_secret {
        line("webhook secret", State::Ok, "stored")
    } else {
        line(
            "webhook secret",
            State::Fix,
            "none is stored: every event would be refused",
        )
    });
    out.push(match tax.get("taxation") {
        Some(kind) => line("tax", State::Ok, format!("VAT by {kind}")),
        None => line(
            "tax",
            State::Fix,
            "nothing says whether you pay VAT by ist or by soll: the books cannot be closed",
        ),
    });
    out
}

/// What only the holder of the account can do, in order. The numbers of the test cards are Stripe's documented ones.
#[must_use]
pub fn owner_steps(env: &str, live: bool) -> Vec<Step> {
    let mode = if live { "live" } else { "test" };
    let step = |say: &str, command: String| Step {
        say: say.into(),
        command,
    };
    let var = |name: &str, value: &str| {
        format!("azctl config set envs.{env}.worker_vars.token-server.{name} {value}")
    };
    let mut out = vec![
        step("Stripe, Workbench, API keys: make a restricted key with the rights above, and store it.",
            format!("azctl secrets set {env}/token-server.provider_stripe_secret_key -")),
        step("The publishable key stands on the same page.", var("PROVIDER_STRIPE_PUBLIC", &format!("pk_{mode}_..."))),
        step("Workbench, Webhooks: add the address and the events above, and store the signing secret.",
            format!("azctl secrets set {env}/token-server.provider_stripe_webhook_secret -")),
        step("Settings: name your bank account and switch on the payment methods you want. Then switch Stripe on here.",
            var("PROVIDERS", &format!("stripe:{mode}"))),
        step("Send the secrets to the token server, and deploy it with the settings (AzCtl, Go live).",
            format!("azctl secrets push token-server --env {env}")),
        step("Say how you pay VAT: when the money is there (ist) or with the invoice (soll).",
            format!("azctl finance settings --taxation ist --env {env}")),
        step("Look at all of it again.", format!("azctl golive payments --env {env}")),
    ];
    if live {
        out.push(step(
            "Buy the smallest drive with your own card, in AzDrive.",
            format!("azctl payments list --all --env {env}"),
        ));
        out.push(step(
            "Send the money back: copy the account key in AzDrive (Options, Drives) and take the order from the receipt.",
            format!("azctl payments case <account key> --order <order> --env {env}"),
        ));
        out.push(step(
            "Look at the entry in the books: the sale and its reversal.",
            format!("azctl finance journal --env {env}"),
        ));
    } else {
        out.push(step("In AzDrive, buy with 4000 0025 0000 3155 (the bank asks), then a monthly plan with 4000 0027 6000 3184; move its test clock on by a month in Workbench.",
            format!("azctl payments list --all --env {env}")));
        out.push(step("Buy with 4000 0000 0000 0259 (the bank takes the money back), and send the money of the first order back.",
            format!("azctl payments case <account key> --order <order> --env {env}")));
        out.push(step(
            "When all of that is on the list: the same with live keys.",
            "azctl golive payments --env live".into(),
        ));
    }
    out
}

/// Whether nothing is left to mend.
#[must_use]
pub fn ready(lines: &[Line]) -> bool {
    !lines.is_empty() && lines.iter().all(|l| l.state != State::Fix)
}

/// `golive payments` for `env`.
pub async fn doc(cfg: &CtlConfig, env: &str, http: &dyn Http) -> anyhow::Result<Doc> {
    let which = super::env::Env::of(env);
    let looked = paysetup::doc_looked_at(cfg, env, http).await;
    let mut lines = Vec::new();
    if let Some(why) = &looked.problem {
        lines.push(line("secrets", State::Fix, why.clone()));
    }
    let setup = if which.is_dev() {
        let sandbox = super::dev::load_dev()
            .ok()
            .and_then(|d| d.pay_sandbox)
            .unwrap_or_else(super::dev::sandbox_url);
        super::dev::sandbox_provider_keys(&sandbox)
            .into_iter()
            .find(|s| s.id == "fake-stripe")
            .map(|s| Setup {
                live: false,
                api: s.api_base.clone().unwrap_or_default(),
                key: s.secret_key.expose().clone(),
                public: s.public.clone(),
                webhook_secret: !s.webhook_secrets.is_empty(),
            })
    } else {
        let read = workers::stored_file(cfg, env, "token-server");
        let get = |what: &str| {
            let text = workers::stored_text(&read)?;
            super::secrets::yaml_get(text, &paysetup::secret_key("stripe", what))
                .filter(|v| !v.trim().is_empty())
        };
        payments::secrets_of(env, "stripe", get)
            .ok()
            .map(|s| Setup {
                live: which.is_live(),
                api: "https://api.stripe.com".into(),
                key: s.secret_key.expose().trim().to_string(),
                public: looked
                    .providers
                    .iter()
                    .find(|p| p.id == "stripe")
                    .and_then(|p| p.public.clone()),
                webhook_secret: !s.webhook_secrets.is_empty(),
            })
    };
    match setup {
        None => lines.push(line("key", State::Fix, "no Stripe key is stored")),
        Some(setup) => {
            lines.extend(key_lines(http, &setup).await);
            let found = match looked.stripe_events {
                Some(found) => found,
                // the local stack: the sandbox's own endpoint
                None => paysetup::endpoint_events_at(http, &setup.api, &setup.key, None).await,
            };
            lines.extend(event_lines(&found));
            let tax = match super::ctl_for(cfg, env).await {
                Ok(ctl) => super::finance::load_settings(&ctl)
                    .await
                    // policy: a list for the operator's eyes; settings that do not read show as not set
                    .unwrap_or_default(),
                Err(_) => std::collections::BTreeMap::new(),
            };
            lines.extend(setting_lines(&setup, &tax));
        }
    }
    Ok(Doc {
        env: env.into(),
        ready: ready(&lines),
        lines,
        steps: owner_steps(env, which.is_live()),
    })
}

/// The answer as text.
#[must_use]
pub fn text(doc: &Doc) -> String {
    let mut out = String::new();
    for l in &doc.lines {
        let mark = match l.state {
            State::Ok => "ok    ",
            State::Better => "better",
            State::Fix => "FIX   ",
        };
        out.push_str(&format!("{mark}  {}: {}\n", l.what, l.say));
    }
    out.push_str(if doc.ready {
        "\nStripe can take money here.\n\nYours to do, in this order:\n"
    } else {
        "\nNo money yet: mend the lines marked FIX.\n\nYours to do, in this order:\n"
    });
    for (n, step) in doc.steps.iter().enumerate() {
        out.push_str(&format!(
            "{:>2}. {}\n    {}\n",
            n + 1,
            step.say,
            step.command
        ));
    }
    out
}

#[cfg(test)]
#[path = "pay_preflight_tests.rs"]
mod tests;
