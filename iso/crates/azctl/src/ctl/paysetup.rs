//! The payment providers of the token server, set up from a window (iso/docs's payments setup
//! guide, sections 4 to 7): which providers it offers and in which mode (its `PROVIDERS` setting),
//! each one's keys and webhook secret in the secrets store (the token server's file, sent to the
//! Worker by the cloud services' Push), Stripe's publishable key, the webhook address to give each
//! provider, and a test of that address.
//!
//! The test sends the token server a webhook with no event in it. Signed with the stored webhook
//! secret (Stripe, GoCardless), the token server's answer tells whether its secret is the same: a
//! body it does not understand after a signature that verified, or a refused signature. Unsigned
//! (the providers whose scheme needs their own keys), the answer tells that the address is live
//! and checks signatures. No event is ever recorded.

use serde::{Deserialize, Serialize};

use super::config::CtlConfig;
use super::keychain::Read;
use super::out::{self, Action};
use super::workers::{self, Worker};

/// A payment provider the token server has an adapter for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    /// Its id in `PROVIDERS` and the secrets' names (`stripe`).
    pub id: &'static str,
    /// Sold by contract (a sales team, a business review), not by signing up.
    pub contract: bool,
    /// The secrets store's keys it needs, after `provider_<id>_` (`secret_key`).
    pub secrets: &'static [&'static str],
    /// The status the token server refuses a webhook with that does not verify.
    pub refusal: u16,
}

/// Every provider the token server can offer, in the order a window lists them.
pub const PROVIDERS: [Provider; 5] = [
    Provider {
        id: "stripe",
        contract: false,
        secrets: &["secret_key", "webhook_secret"],
        refusal: 401,
    },
    Provider {
        id: "gocardless",
        contract: false,
        secrets: &["secret_key", "webhook_secret"],
        refusal: 498,
    },
    Provider {
        id: "dlocal",
        contract: true,
        secrets: &["secret_key", "webhook_secret", "login", "trans_key"],
        refusal: 401,
    },
    Provider {
        id: "ebanx",
        contract: true,
        secrets: &["secret_key", "webhook_secret"],
        refusal: 401,
    },
    Provider {
        id: "komoju",
        contract: true,
        secrets: &["secret_key", "webhook_secret"],
        refusal: 401,
    },
];

/// The provider `id`.
#[must_use]
pub fn provider(id: &str) -> Option<Provider> {
    PROVIDERS.into_iter().find(|p| p.id == id.trim())
}

/// The secrets store's key of a provider's secret (`provider_stripe_secret_key`).
#[must_use]
pub fn secret_key(id: &str, what: &str) -> String {
    format!("provider_{id}_{what}")
}

/// `PROVIDERS` (`stripe:test,gocardless:live`) as `(id, mode)` pairs, in its order.
#[must_use]
pub fn parse_providers(v: &str) -> Vec<(String, String)> {
    v.split(',')
        .filter_map(|item| {
            let (id, mode) = item.trim().split_once(':')?;
            Some((
                id.trim().to_ascii_lowercase(),
                mode.trim().to_ascii_lowercase(),
            ))
        })
        .collect()
}

/// `on` as `PROVIDERS`.
#[must_use]
pub fn providers_value(on: &[(String, String)]) -> String {
    on.iter()
        .map(|(id, mode)| format!("{id}:{mode}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// `on` with `id` switched to `mode` (kept in its place, else added last), or off (`None`).
#[must_use]
pub fn with_provider(
    on: &[(String, String)],
    id: &str,
    mode: Option<&str>,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut placed = false;
    for (i, m) in on {
        if i == id {
            if let Some(mode) = mode {
                out.push((i.clone(), mode.to_string()));
            }
            placed = true;
        } else {
            out.push((i.clone(), m.clone()));
        }
    }
    if let (false, Some(mode)) = (placed, mode) {
        out.push((id.to_string(), mode.to_string()));
    }
    out
}

/// The mode a key is for by its prefix, where the provider marks it (`rk_test_`, `sandbox_`);
/// none where it does not.
#[must_use]
pub fn key_mode(id: &str, key: &str) -> Option<&'static str> {
    let k = key.trim();
    match id {
        "stripe" => {
            let rest = ["sk_", "rk_", "pk_"]
                .iter()
                .find_map(|p| k.strip_prefix(p))?;
            if rest.starts_with("test_") {
                Some("test")
            } else if rest.starts_with("live_") {
                Some("live")
            } else {
                None
            }
        }
        "gocardless" => {
            if k.starts_with("sandbox_") {
                Some("test")
            } else if k.starts_with("live_") {
                Some("live")
            } else {
                None
            }
        }
        _ => None,
    }
}

/// One secret of a provider as a window shows it: its key and whether it has a value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecretState {
    /// The secrets store's key in the token server's file (`provider_stripe_secret_key`).
    pub key: String,
    /// What it is (`secret_key`, `webhook_secret`, ...).
    pub what: String,
    pub stored: bool,
}

/// One provider's setup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSetup {
    pub id: String,
    pub contract: bool,
    /// `test` or `live` while the token server offers it; none when it does not.
    pub mode: Option<String>,
    pub secrets: Vec<SecretState>,
    /// Stripe's publishable key (public), when set.
    pub public: Option<String>,
    /// The address to give the provider for its webhooks.
    pub webhook_url: Option<String>,
}

impl ProviderSetup {
    /// Every secret it needs is stored.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.secrets.iter().all(|s| s.stored)
    }
}

/// The payment providers of an environment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaymentsDoc {
    pub env: String,
    /// The local environment pays through its sandbox: nothing to set up.
    pub local: bool,
    /// Where the token server answers.
    pub base_url: Option<String>,
    pub providers: Vec<ProviderSetup>,
    /// Cash by post: the activation codes' key and the postal address are stored.
    pub cash_key: bool,
    pub cash_mail_to: bool,
    /// Why the token server's stored file could not be read, when it could not: its secrets show
    /// as not stored then because nothing was read, not because they are missing (C6-20).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

impl PaymentsDoc {
    /// The providers the token server offers.
    pub fn offered(&self) -> impl Iterator<Item = &ProviderSetup> {
        self.providers.iter().filter(|p| p.mode.is_some())
    }
}

/// The token server's address in `env`: the configuration's, else its Worker's `BASE_URL`.
fn base_url(
    cfg: &CtlConfig,
    env: &str,
    vars: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    cfg.env_config(env)
        .token_server
        .or_else(|| vars.get("BASE_URL").cloned())
        .map(|u| u.trim().trim_end_matches('/').to_string())
        .filter(|u| !u.is_empty())
}

/// The setup of each provider as the stored token server's file `stored` and its settings
/// `vars` say.
#[must_use]
pub fn setups(
    stored: Option<&str>,
    vars: &std::collections::BTreeMap<String, String>,
    base: Option<&str>,
) -> Vec<ProviderSetup> {
    let on = parse_providers(vars.get("PROVIDERS").map_or("", String::as_str));
    PROVIDERS
        .iter()
        .map(|p| ProviderSetup {
            id: p.id.to_string(),
            contract: p.contract,
            mode: on.iter().find(|(id, _)| id == p.id).map(|(_, m)| m.clone()),
            secrets: p
                .secrets
                .iter()
                .map(|what| {
                    let key = secret_key(p.id, what);
                    SecretState {
                        stored: stored
                            .and_then(|t| super::secrets::yaml_get(t, &key))
                            .is_some_and(|v| !v.trim().is_empty()),
                        key,
                        what: (*what).to_string(),
                    }
                })
                .collect(),
            public: (p.id == "stripe")
                .then(|| vars.get("PROVIDER_STRIPE_PUBLIC").cloned())
                .flatten()
                .filter(|v| !v.trim().is_empty()),
            webhook_url: base.map(|b| format!("{b}/v1/webhook/{}", p.id)),
        })
        .collect()
}

/// The payment providers' setup of `env`. Changes nothing.
#[must_use]
pub fn doc(cfg: &CtlConfig, env: &str) -> PaymentsDoc {
    let local = super::env::Env::of(env).is_dev();
    let vars = workers::config_of(cfg, env, Worker::TokenServer)
        .map(|c| c.vars)
        .unwrap_or_default();
    let read = workers::stored_file(cfg, env, "token-server");
    let problem = read
        .failure()
        .map(|why| format!("the stored secrets of {env} could not be read: {why}"));
    let stored = workers::stored_text(&read);
    let base = base_url(cfg, env, &vars);
    let has = |key: &str| {
        stored
            .and_then(|t| super::secrets::yaml_get(t, key))
            .is_some_and(|v| !v.trim().is_empty())
    };
    PaymentsDoc {
        env: env.to_string(),
        local,
        providers: setups(stored, &vars, base.as_deref()),
        base_url: base,
        cash_key: has("cash_key"),
        cash_mail_to: has("cash_mail_to"),
        problem,
    }
}

/// Makes the cash-by-post codes' key and stores it as the token server's secret; a key stored
/// before stays (a new one would make every open activation code worthless), and so does one that
/// could not be read: a file that did not open is no file without the key (C6-20).
pub fn cash_key(cfg: &CtlConfig, env: &str) -> anyhow::Result<Action> {
    let refused = || {
        out::err(
            out::REFUSED,
            "a cash key is stored already: a new one would make every open activation code worthless",
        )
    };
    match workers::stored_file(cfg, env, "token-server") {
        Read::Failed(why) => {
            return Err(out::err(
                out::FAILED,
                format!("the stored secrets of {env} could not be read ({why}): no key was made, the stored one is untouched"),
            ))
        }
        Read::Found(t)
            if super::secrets::yaml_get(&t, "cash_key").is_some_and(|v| !v.trim().is_empty()) =>
        {
            return Err(refused())
        }
        Read::Found(_) | Read::Absent => {}
    }
    let key = azlin_proto::b64(&azlin_proto::keys::Seed::generate().0);
    // the store is brought up to date and the file read again under it: a key another computer set
    // meanwhile (this clone was behind) stays
    if !super::secrets::set_if_absent(cfg, &format!("{env}/token-server.cash_key"), &key)? {
        return Err(refused());
    }
    let mut a = Action::new(
        "golive cash-key",
        false,
        "the key of the cash activation codes is made and stored",
    );
    a.steps
        .push("send the token server its secrets again (Cloud services)".to_string());
    a.finish(serde_json::json!({ "stored": true }));
    Ok(a)
}

/// Switches `id` on in `mode` (`test`, `live`) or off (`None`) in the token server's `PROVIDERS`
/// setting; it takes effect at the token server's next deploy.
pub fn set_mode(
    cfg: &mut CtlConfig,
    env: &str,
    id: &str,
    mode: Option<&str>,
) -> anyhow::Result<Action> {
    let p = provider(id)
        .ok_or_else(|| out::err(out::USAGE, format!("{id:?} is no payment provider")))?;
    if let Some(m) = mode {
        if azlin_token::providers::Mode::parse(m).is_none() {
            return Err(out::err(
                out::USAGE,
                format!("the mode is test or live, not {m:?}"),
            ));
        }
    }
    let vars = workers::config_of(cfg, env, Worker::TokenServer)
        .map(|c| c.vars)
        .unwrap_or_default();
    let on = parse_providers(vars.get("PROVIDERS").map_or("", String::as_str));
    let value = providers_value(&with_provider(&on, p.id, mode));
    cfg.set(
        &format!("envs.{env}.worker_vars.token-server.PROVIDERS"),
        &value,
    )?;
    cfg.save()?;
    let summary = match mode {
        Some(m) => format!(
            "the token server offers {} in {m} mode from its next deploy",
            p.id
        ),
        None => format!(
            "the token server stops offering {} at its next deploy",
            p.id
        ),
    };
    let mut a = Action::new("golive payments mode", false, summary);
    a.finish(serde_json::json!({ "providers": value }));
    Ok(a)
}

/// Keeps Stripe's publishable key (it is public) as the token server's setting.
pub fn set_public(cfg: &mut CtlConfig, env: &str, key: &str) -> anyhow::Result<Action> {
    let key = key.trim();
    if !key.is_empty() && !key.starts_with("pk_") {
        return Err(out::err(
            out::USAGE,
            "Stripe's publishable key starts with pk_",
        ));
    }
    cfg.set(
        &format!("envs.{env}.worker_vars.token-server.PROVIDER_STRIPE_PUBLIC"),
        key,
    )?;
    cfg.save()?;
    let mut a = Action::new(
        "golive payments public",
        false,
        "Stripe's publishable key is kept",
    );
    a.finish(serde_json::json!({ "set": !key.is_empty() }));
    Ok(a)
}

/// What a webhook test found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// Signed with the stored secret, the token server's own verified it.
    SecretMatches,
    /// Signed with the stored secret, the token server refused it: its secret is another.
    SecretDiffers,
    /// Unsigned, the token server answered and checked the signature.
    Reachable,
    /// The token server does not offer the provider (not in its settings, or not deployed).
    NotOffered,
    /// The token server answered with an error of its own.
    ServerError,
    /// No answer.
    Unreachable,
    /// An answer the test cannot read.
    Unexpected,
}

/// A webhook test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookTest {
    pub provider: String,
    pub url: String,
    /// The test was signed with the stored webhook secret.
    pub signed: bool,
    pub status: Option<u16>,
    pub verdict: Verdict,
}

impl WebhookTest {
    /// The address works as it should.
    #[must_use]
    pub fn ok(&self) -> bool {
        matches!(self.verdict, Verdict::SecretMatches | Verdict::Reachable)
    }
}

/// What the token server's `status` to a test webhook means (`signed`: with the stored secret).
#[must_use]
pub fn verdict(p: &Provider, signed: bool, status: Option<u16>) -> Verdict {
    match status {
        None => Verdict::Unreachable,
        Some(404) => Verdict::NotOffered,
        // a signature that verified, then a body without an event in it (refused, or nothing to do)
        Some(400) if signed => Verdict::SecretMatches,
        Some(s) if signed && (200..300).contains(&s) => Verdict::SecretMatches,
        Some(s) if s == p.refusal && signed => Verdict::SecretDiffers,
        Some(s) if s == p.refusal => Verdict::Reachable,
        Some(s) if s >= 500 => Verdict::ServerError,
        Some(_) => Verdict::Unexpected,
    }
}

/// The body and headers of a test webhook for `p`, signed with `secret` where its scheme is a
/// plain HMAC (Stripe, GoCardless) at `now`; the body holds no event, so nothing is recorded.
#[must_use]
pub fn test_request(
    p: &Provider,
    secret: Option<&str>,
    now: i64,
) -> (Vec<u8>, Vec<(String, String)>, bool) {
    let body = b"{\"azlin_webhook_test\":true}".to_vec();
    let secret = secret
        .and_then(|s| s.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
    match (p.id, secret) {
        ("stripe", Some(s)) => {
            let mut payload = format!("{now}.").into_bytes();
            payload.extend_from_slice(&body);
            let sig = azlin_proto::hex(&azlin_proto::hmac_sha256(s.as_bytes(), &payload));
            headers.push(("stripe-signature".to_string(), format!("t={now},v1={sig}")));
            (body, headers, true)
        }
        ("gocardless", Some(s)) => {
            let sig = azlin_proto::hex(&azlin_proto::hmac_sha256(s.as_bytes(), &body));
            headers.push(("webhook-signature".to_string(), sig));
            (body, headers, true)
        }
        _ => (body, headers, false),
    }
}

/// Sends the token server of `env` a test webhook of provider `id` (module docs).
pub async fn webhook_test(
    cfg: &CtlConfig,
    env: &str,
    id: &str,
    now: i64,
) -> anyhow::Result<WebhookTest> {
    let p = provider(id)
        .ok_or_else(|| out::err(out::USAGE, format!("{id:?} is no payment provider")))?;
    let vars = workers::config_of(cfg, env, Worker::TokenServer)
        .map(|c| c.vars)
        .unwrap_or_default();
    let base = base_url(cfg, env, &vars).ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            "the token server's address is not known",
        )
    })?;
    let url = format!("{base}/v1/webhook/{}", p.id);
    let secret = super::secrets::provider(
        cfg,
        env,
        "token-server",
        &secret_key(p.id, "webhook_secret"),
    );
    let (body, headers, signed) = test_request(&p, secret.as_deref(), now);
    let mut req = super::testing::http_client()
        .post(&url)
        .timeout(std::time::Duration::from_secs(20))
        .body(body);
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let status = req.send().await.ok().map(|r| r.status().as_u16());
    Ok(WebhookTest {
        provider: p.id.to_string(),
        url,
        signed,
        status,
        verdict: verdict(&p, signed, status),
    })
}

#[cfg(test)]
#[path = "paysetup_tests.rs"]
mod tests;
