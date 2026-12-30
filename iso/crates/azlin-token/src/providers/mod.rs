//! The payment providers behind the in-app checkout: one [`ProviderAdapter`] per provider, compiled
//! into both hosts of the token server (native `azctl token` and the Worker).
//!
//! An adapter creates the provider's session for a checkout, verifies the provider's webhooks with
//! the provider's own scheme, and maps the provider's events to the few [`OutcomeKind`]s the
//! payment side records. The provider only ever sees the checkout's random `provider_ref`, never
//! the checkout id (the app's capability for the poll and the period tokens), and nothing of the
//! payer leaves an adapter: event bodies are parsed into structs that have no field for a name,
//! an email, an address or card details.
//!
//! The network is the host's: adapters talk through the one HTTP seam both hosts implement
//! ([`Http`], the same one ACME uses), so the tests and the local stack drive them against fakes.
//! Each provider's secrets come from the environment ([`keys_from_env`]); a server refuses to
//! start with a live key in a dev environment, a key in the wrong mode, or a local stand-in on a
//! public address ([`check_keys`]).

pub mod dlocal;
pub mod ebanx;
pub mod fake;
pub mod gocardless;
pub mod komoju;
pub mod offer;
pub mod routes;
pub mod stripe;

#[cfg(test)]
#[path = "../tests/provider_routes_tests.rs"]
mod routes_tests;

#[cfg(test)]
#[path = "../tests/pay_pages_tests.rs"]
mod pay_pages_tests;

#[cfg(test)]
#[path = "../tests/fakes_tests.rs"]
mod fakes_tests;

#[cfg(test)]
#[path = "../tests/sca_tests.rs"]
mod sca_tests;

#[cfg(test)]
#[path = "../tests/offer_tests.rs"]
mod offer_tests;

#[cfg(test)]
#[path = "../tests/dlocal_tests.rs"]
pub(crate) mod dlocal_tests;

#[cfg(test)]
#[path = "../tests/ebanx_tests.rs"]
pub(crate) mod ebanx_tests;

#[cfg(test)]
#[path = "../tests/komoju_tests.rs"]
pub(crate) mod komoju_tests;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub use azlin_proto::acme::{AcmeHttp as Http, BoxFut, HttpRequest, Reply};

use crate::Request;
use azlin_proto::Secret;

/// What every provider call says it is; no person and no address in it.
pub const USER_AGENT: &str = "azlin-token";

/// The longest provider reference, error code or object id an adapter keeps from a body: 255, the
/// most Stripe documents for an object id (https://docs.stripe.com/api/checkout/sessions/object,
/// read 2026-11-07, whose Checkout Session id is `cs_test_` and 58 characters: 66). One cap for
/// every provider; with 64 no Stripe session could be created, and an event naming one lost its
/// session (REVIEW28-delta MONEY-APPS-2).
pub const MAX_ID_LEN: usize = 255;
/// The longest reference of ours an event may name (`pr_` and 26 base32 characters are 29): our own
/// ids stay as short as they were made, whatever [`MAX_ID_LEN`] lets a provider's through.
pub const MAX_REF_LEN: usize = 64;

pub use azul_pay_methods::{Amount, Registry};
pub use offer::{ladder_method, offers, ordered};

/// What the adapters need to be shared: across the native server's tasks, not in the Worker.
#[cfg(not(target_family = "wasm"))]
pub trait Shared: Send + Sync {}
#[cfg(not(target_family = "wasm"))]
impl<T: Send + Sync> Shared for T {}
#[cfg(target_family = "wasm")]
pub trait Shared {}
#[cfg(target_family = "wasm")]
impl<T> Shared for T {}

/// Test mode (Stripe's test keys, GoCardless's sandbox) or live money.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Test,
    Live,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Test => "test",
            Mode::Live => "live",
        }
    }

    /// The mode `name` names (`test`, `live`), as `PROVIDERS` and `azctl payments mode` write it.
    pub fn parse(name: &str) -> Option<Mode> {
        [Mode::Test, Mode::Live]
            .into_iter()
            .find(|m| m.name() == name)
    }
}

/// One provider's settings and secrets. Never written to `token.json` and never shown: the secret
/// key, the webhook secrets, the trans key and the JWS key are [`Secret`]s (ARCH27 RF10).
#[derive(Debug, Clone)]
pub struct Secrets {
    /// The provider id, the app registry's (`stripe`, `gocardless`, `fake-stripe`, ...): it picks
    /// the adapter and names the webhook route `/v1/webhook/<id>`.
    pub id: String,
    /// Which keys these are; checked against the key's own prefix ([`check_keys`]).
    pub mode: Mode,
    /// The secret API key or access token (Stripe `sk_`/`rk_`, GoCardless `sandbox_`/`live_`).
    pub secret_key: Secret<String>,
    /// The webhook signing secrets: one, or two while the provider rolls it.
    pub webhook_secrets: Vec<Secret<String>>,
    /// The publishable key the fields page needs (Stripe `pk_`); public.
    pub public: Option<String>,
    /// Another API address: a local stand-in's (`fake-*`), only on a dev server.
    pub api_base: Option<String>,
    /// Another fields page for the popover (a fake's own); default the pay site's.
    pub fields_page: Option<String>,
    /// Stripe test mode: each recurring checkout gets a test clock, so renewals can be run ahead.
    pub test_clocks: bool,
    /// The registry methods the operator activated at this provider (`PROVIDER_<ID>_METHODS`, a
    /// comma list); empty: every generally available route the registry has for it. A provider
    /// takes only the methods switched on in its dashboard, so a live account lists them.
    pub methods: Vec<String>,
    /// The account's login a provider signs with besides its secret (dLocal's `X-Login`,
    /// `PROVIDER_<ID>_LOGIN`); none for the others. A credential: a [`Secret`] (TESTREVIEW27
    /// report 4).
    pub login: Option<Secret<String>>,
    /// A second API key some providers send with every request (dLocal's `X-Trans-Key`,
    /// `PROVIDER_<ID>_TRANS_KEY`); secret.
    pub trans_key: Option<Secret<String>>,
    /// How long one call to the provider may take (`PROVIDER_<ID>_TIMEOUT_SECS`); none:
    /// [`DEFAULT_TIMEOUT_SECS`]. A provider that does not answer must not hold the app's checkout
    /// (or the Worker's request) for the transport's own minutes.
    pub timeout_secs: Option<u64>,
    /// The hosts the provider's own payment pages are on (`PROVIDER_<ID>_PAGE_HOSTS`, a comma
    /// list; `*.domain` takes its subdomains), for a provider whose live hosts only a live account
    /// can confirm: a session's page elsewhere is never handed to the app.
    pub page_hosts: Vec<String>,
    /// The private key our requests are signed with (EBANX's JWS, `PROVIDER_<ID>_JWS_KEY`: PKCS#8,
    /// PEM or base64 DER); secret. With [`Secrets::jws_kid`] it replaces the key in the body.
    pub jws_key: Option<Secret<String>>,
    /// The id the provider gave our registered public key (`PROVIDER_<ID>_JWS_KID`).
    pub jws_kid: Option<String>,
    /// The provider's public key its notifications are signed with (`PROVIDER_<ID>_NOTIFY_KEY`,
    /// SPKI PEM or base64 DER) and that key's fingerprint as its headers name it
    /// (`PROVIDER_<ID>_NOTIFY_FINGERPRINT`); the provider's published one when not set.
    pub notify_key: Option<String>,
    pub notify_fingerprint: Option<String>,
}

/// RSA signatures (RSASSA-PKCS1-v1_5) as the host has them: aws-lc natively, WebCrypto in the
/// Worker; both constant-time with private keys. EBANX signs its notifications with RSA-SHA1 and
/// takes requests signed RS256 (JWS); nothing else here needs RSA.
pub trait Rsa: Shared {
    /// The signature of `msg` with SHA-256 under the PKCS#8 private key `pkcs8_der`.
    fn sign_sha256<'a>(
        &'a self,
        pkcs8_der: &'a [u8],
        msg: &'a [u8],
    ) -> BoxFut<'a, Result<Vec<u8>, String>>;
    /// Whether `sig` is the signature of `msg` with SHA-1 under the SPKI public key `spki_der`.
    fn verify_sha1<'a>(
        &'a self,
        spki_der: &'a [u8],
        msg: &'a [u8],
        sig: &'a [u8],
    ) -> BoxFut<'a, Result<bool, String>>;
}

/// The DER of a key setting: a PEM block (its base64 between the armour lines) or bare base64.
pub fn key_der(text: &str) -> Option<Vec<u8>> {
    let inner: String = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("-----"))
        .collect();
    azlin_proto::b64_decode(&inner).filter(|d| !d.is_empty())
}

/// How long a call to a payment provider may take unless its setting says otherwise: their
/// answers come within seconds; one that has not answered in this time is given up as not
/// reached (the app offers another way to pay, the webhook or the reconcile completes it later).
pub const DEFAULT_TIMEOUT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(20);
/// The longest timeout a setting may ask for.
pub const MAX_TIMEOUT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(120);

impl Secrets {
    /// The time one call to this provider may take.
    pub fn timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(
            self.timeout_secs
                .unwrap_or(DEFAULT_TIMEOUT_SECS.get())
                .clamp(1, MAX_TIMEOUT_SECS.get()),
        )
    }
}

/// `fake-stripe` -> `FAKE_STRIPE`: a provider id as part of a variable's name.
pub fn env_name(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// Which part of the payments a program does. The parts are programs of their own where that is possible, so that the one
/// that shows prices to everybody has no key that somebody could steal from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// It sends orders to the providers and hears of the payments.
    Whole,
    /// It sends orders. Another program hears of the payments, so this one has no webhook secret and refuses to have one.
    Orders,
    /// It says what somebody can pay with and never talks to a provider: it has no key at all and refuses to have one.
    Offers,
}

/// [`keys_of`] for a program that does it all.
pub fn keys_from_env(get: &dyn Fn(&str) -> Option<String>) -> Result<Vec<Secrets>, String> {
    keys_of(Part::Whole, get)
}

/// The providers of `PROVIDERS` (`stripe:test,gocardless:test`) with their
/// `PROVIDER_<ID>_SECRET_KEY`, `_WEBHOOK_SECRET` (comma-separated, two during a roll), `_PUBLIC`,
/// `_API`, `_FIELDS_PAGE` and `_TEST_CLOCKS`, read through `get` (the Worker's variables, or the
/// native server's switches). No `PROVIDERS`: none. A provider without its secret key or webhook
/// secret is an error: it could take money and never hear of it.
pub fn keys_of(part: Part, get: &dyn Fn(&str) -> Option<String>) -> Result<Vec<Secrets>, String> {
    let set = |name: &str| {
        get(name)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let mut out = Vec::new();
    let Some(list) = set("PROVIDERS") else {
        return Ok(out);
    };
    for item in list.split(',').map(str::trim).filter(|i| !i.is_empty()) {
        let (id, mode) = item.split_once(':').ok_or_else(|| {
            format!("PROVIDERS: {item} names no mode (stripe:test or stripe:live)")
        })?;
        let id = id.trim().to_ascii_lowercase();
        let mode = Mode::parse(mode.trim()).ok_or_else(|| {
            format!(
                "PROVIDERS: {id}: the mode is test or live, not {}",
                mode.trim()
            )
        })?;
        let name = |what: &str| format!("PROVIDER_{}_{what}", env_name(&id));
        let secret_key: Secret<String> = match (part, set(&name("SECRET_KEY"))) {
            (Part::Whole | Part::Orders, Some(key)) => key.into(),
            (Part::Whole | Part::Orders, None) => {
                return Err(format!("{} is not set", name("SECRET_KEY")))
            }
            (Part::Offers, None) => String::new().into(),
            (Part::Offers, Some(_)) => return Err(too_much(&name("SECRET_KEY"))),
        };
        let webhook_secrets: Vec<Secret<String>> = set(&name("WEBHOOK_SECRET"))
            .map(|v| {
                v.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(Secret::from)
                    .collect()
            })
            .unwrap_or_default();
        match part {
            Part::Whole if webhook_secrets.is_empty() => {
                return Err(format!("{} is not set", name("WEBHOOK_SECRET")))
            }
            Part::Orders | Part::Offers if !webhook_secrets.is_empty() => {
                return Err(too_much(&name("WEBHOOK_SECRET")))
            }
            Part::Whole | Part::Orders | Part::Offers => {}
        }
        let public = set(&name("PUBLIC"));
        let api_base = set(&name("API"));
        let fields_page = set(&name("FIELDS_PAGE"));
        let clocks = set(&name("TEST_CLOCKS"));
        let test_clocks = clocks.is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let methods = set(&name("METHODS"))
            .map(|v| {
                v.split(',')
                    .map(|m| m.trim().to_string())
                    .filter(|m| !m.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let login = set(&name("LOGIN")).map(Secret::from);
        let trans_key = set(&name("TRANS_KEY")).map(Secret::from);
        let timeout_secs = match set(&name("TIMEOUT_SECS")) {
            Some(v) => Some(
                v.parse::<u64>()
                    .ok()
                    .filter(|s| (1..=MAX_TIMEOUT_SECS.get()).contains(s))
                    .ok_or_else(|| {
                        format!(
                            "{}: whole seconds from 1 to {MAX_TIMEOUT_SECS}",
                            name("TIMEOUT_SECS"),
                            MAX_TIMEOUT_SECS = MAX_TIMEOUT_SECS.get()
                        )
                    })?,
            ),
            None => None,
        };
        let (jws_key, jws_kid) = (
            set(&name("JWS_KEY")).map(Secret::from),
            set(&name("JWS_KID")),
        );
        let (notify_key, notify_fingerprint) =
            (set(&name("NOTIFY_KEY")), set(&name("NOTIFY_FINGERPRINT")));
        let page_hosts = set(&name("PAGE_HOSTS"))
            .map(|v| {
                v.split(',')
                    .map(|h| h.trim().to_ascii_lowercase())
                    .filter(|h| !h.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        out.push(Secrets {
            id,
            mode,
            secret_key,
            webhook_secrets,
            public,
            api_base,
            fields_page,
            test_clocks,
            methods,
            login,
            trans_key,
            timeout_secs,
            page_hosts,
            jws_key,
            jws_kid,
            notify_key,
            notify_fingerprint,
        });
    }
    Ok(out)
}

/// Whether `host` is `pattern` (`pay.dlocal.com`) or under it (`*.ebanxpay.com`).
fn host_matches(pattern: &str, host: &str) -> bool {
    match pattern.strip_prefix("*.") {
        Some(domain) => {
            host.len() > domain.len() + 1
                && host.ends_with(domain)
                && host[..host.len() - domain.len()].ends_with('.')
        }
        None => pattern == host,
    }
}

/// A page host setting is a host or `*.domain` (lower-case labels, no scheme, port or path), and a
/// live provider whose pages the registry does not list has them: its payers would otherwise be
/// sent wherever its answer says.
fn page_hosts_ok(
    registry: &Registry,
    k: &Secrets,
    adapter: &dyn ProviderAdapter,
) -> Result<(), String> {
    let name = format!("PROVIDER_{}_PAGE_HOSTS", env_name(&k.id));
    for h in &k.page_hosts {
        let bare = h.strip_prefix("*.").unwrap_or(h);
        let label_ok = |l: &str| {
            !l.is_empty()
                && l.len() <= 63
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if !bare.contains('.') || !bare.split('.').all(label_ok) {
            return Err(format!(
                "{name}: {h:?} is no host (pay.example.com, or *.example.com for its subdomains)"
            ));
        }
    }
    let listed = adapter
        .routes_of()
        .and_then(|id| registry.provider(id))
        .is_some_and(|r| !r.origins.is_empty());
    if k.mode == Mode::Live
        && adapter.local_origin().is_none()
        && !listed
        && k.page_hosts.is_empty()
    {
        return Err(format!(
            "{name} is not set: the hosts of the live payment pages, which only a live account confirms (notes/USER-TODO.md)"
        ));
    }
    Ok(())
}

/// Which implementation a provider id runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Stripe,
    GoCardless,
    DLocal,
    Ebanx,
    Komoju,
}

fn kind_of(id: &str) -> Option<Kind> {
    match id {
        "stripe" | "fake-stripe" => Some(Kind::Stripe),
        "gocardless" | "fake-gocardless" => Some(Kind::GoCardless),
        "dlocal" | "fake-dlocal" => Some(Kind::DLocal),
        "ebanx" | "fake-ebanx" => Some(Kind::Ebanx),
        "komoju" | "fake-komoju" => Some(Kind::Komoju),
        _ => None,
    }
}

/// Whether `key` is a key of `mode` for a provider of `kind`, by its documented prefix. dLocal's,
/// EBANX's and KOMOJU's keys have none documented: their mode is the account they belong to (the
/// sandbox's API for the first two, a test merchant's key at KOMOJU).
fn key_in_mode(kind: Kind, mode: Mode, key: &str) -> bool {
    let prefixes: &[&str] = match (kind, mode) {
        (Kind::Stripe, Mode::Test) => &["sk_test_", "rk_test_"],
        (Kind::Stripe, Mode::Live) => &["sk_live_", "rk_live_"],
        (Kind::GoCardless, Mode::Test) => &["sandbox_"],
        (Kind::GoCardless, Mode::Live) => &["live_"],
        (Kind::DLocal | Kind::Ebanx | Kind::Komoju, _) => return !key.is_empty(),
    };
    prefixes.iter().any(|p| key.starts_with(p))
}

/// Refuses what a token server must not start with: a provider without an
/// adapter, a key in the wrong mode, a live key on a dev server (`dev`: one at a loopback address,
/// [`crate::dev_allowed`]), a local stand-in (`fake-*`) or a moved API address anywhere else, a
/// provider without its webhook secret, Stripe without its publishable key, one provider twice.
pub fn check_keys(keys: &[Secrets], dev: bool) -> Result<(), String> {
    check_keys_of(Part::Whole, keys, dev)
}

/// Why a program that does only a part of the payments does not start with the setting `name`.
fn too_much(name: &str) -> String {
    format!("{name} is set, and this program does not need it: take it out of its settings")
}

/// [`check_keys`] for a program that does `part` of the payments.
fn check_keys_of(part: Part, keys: &[Secrets], dev: bool) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for k in keys {
        let id = k.id.as_str();
        let kind = kind_of(id).ok_or_else(|| format!("{id}: no adapter for this provider"))?;
        if !seen.insert(id) {
            return Err(format!("{id}: named twice"));
        }
        let fake = id.starts_with("fake-");
        if fake && !dev {
            return Err(format!(
                "{id} is a local stand-in: only on a server at a loopback address"
            ));
        }
        if fake && k.api_base.is_none() {
            return Err(format!(
                "{id}: the stand-in's address is not set (PROVIDER_{}_API)",
                env_name(id)
            ));
        }
        if fake && k.mode == Mode::Live {
            return Err(format!("{id}: a stand-in has test keys only"));
        }
        if !fake && k.api_base.is_some() && !dev {
            return Err(format!(
                "{id}: the provider's API address is its own outside the local stack"
            ));
        }
        if k.mode == Mode::Live && dev {
            return Err(format!("{id}: a live key on a dev server"));
        }
        let sends = part != Part::Offers;
        if sends && (k.secret_key.is_empty() || !key_in_mode(kind, k.mode, k.secret_key.expose())) {
            return Err(format!(
                "{id}: the secret key is not a {} key",
                k.mode.name()
            ));
        }
        let hears = part == Part::Whole;
        if (hears && k.webhook_secrets.is_empty()) || k.webhook_secrets.iter().any(|s| s.is_empty())
        {
            return Err(format!(
                "{id}: no webhook secret: every event of it would be refused"
            ));
        }
        if kind == Kind::Stripe {
            if k.webhook_secrets
                .iter()
                .any(|s| !s.expose().starts_with("whsec_"))
            {
                return Err(format!("{id}: a Stripe webhook secret starts with whsec_"));
            }
            let want = format!("pk_{}_", k.mode.name());
            if !k.public.as_deref().is_some_and(|p| p.starts_with(&want)) {
                return Err(format!("{id}: the publishable key ({want}...) is not set"));
            }
        }
        if kind == Kind::DLocal && (k.login.is_none() || k.trans_key.is_none()) {
            let name = env_name(id);
            return Err(format!("{id}: dLocal signs with its login and trans key (PROVIDER_{name}_LOGIN, PROVIDER_{name}_TRANS_KEY)"));
        }
        if kind == Kind::Ebanx
            && k.webhook_secrets.iter().any(|t| {
                let t = t.expose();
                t.len() < 16
                    || !t
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
        {
            return Err(format!(
                "{id}: the notification URL's token is 16 or more letters, digits, - or _"
            ));
        }
        if k.webhook_secrets.len() > 2 {
            return Err(format!(
                "{id}: at most two webhook secrets (the old and the new one)"
            ));
        }
    }
    Ok(())
}

/// Where a checkout's provider page or fields are shown (the app registry's surfaces).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceKind {
    /// The provider's hosted fields in the popover's webview.
    Fields,
    /// The provider's hosted page in the webview.
    Page,
    /// The provider's hosted page in the system browser.
    Browser,
    /// A native IBAN field talking to the provider directly.
    Iban,
    /// The platform's payment sheet (Apple Pay).
    Sheet,
}

impl SurfaceKind {
    pub const ALL: [SurfaceKind; 5] = [
        SurfaceKind::Fields,
        SurfaceKind::Page,
        SurfaceKind::Browser,
        SurfaceKind::Iban,
        SurfaceKind::Sheet,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SurfaceKind::Fields => "fields",
            SurfaceKind::Page => "page",
            SurfaceKind::Browser => "browser",
            SurfaceKind::Iban => "iban",
            SurfaceKind::Sheet => "sheet",
        }
    }

    pub fn parse(name: &str) -> Option<SurfaceKind> {
        SurfaceKind::ALL.into_iter().find(|k| k.name() == name)
    }
}

impl From<azul_pay_methods::Surface> for SurfaceKind {
    fn from(s: azul_pay_methods::Surface) -> SurfaceKind {
        use azul_pay_methods::Surface as S;
        match s {
            S::Sheet => SurfaceKind::Sheet,
            S::Iban => SurfaceKind::Iban,
            S::Fields => SurfaceKind::Fields,
            S::Page => SurfaceKind::Page,
            S::Browser => SurfaceKind::Browser,
        }
    }
}

/// What the app gets to show for a checkout. Its `Debug` never shows a client secret.
#[derive(Clone, PartialEq, Eq)]
pub enum Surface {
    Fields {
        page: String,
        publishable_key: String,
        /// Confirms the payment from our page: a [`Secret`], written only into the app's answer.
        client_secret: Secret<String>,
    },
    Page {
        url: String,
    },
    Browser {
        url: String,
    },
}

impl std::fmt::Debug for Surface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Surface::Fields { page, .. } => {
                write!(f, "Fields {{ page: {page:?}, keys: <redacted> }}")
            }
            // a hosted page's URL may carry a session's secret in its fragment
            Surface::Page { url } => write!(f, "Page {{ {} }}", host_of(url)),
            Surface::Browser { url } => write!(f, "Browser {{ {} }}", host_of(url)),
        }
    }
}

impl Surface {
    pub fn kind(&self) -> SurfaceKind {
        match self {
            Surface::Fields { .. } => SurfaceKind::Fields,
            Surface::Page { .. } => SurfaceKind::Page,
            Surface::Browser { .. } => SurfaceKind::Browser,
        }
    }

    /// The checkout answer's `surface`.
    pub fn to_json(&self) -> Value {
        match self {
            Surface::Fields {
                page,
                publishable_key,
                client_secret,
            } => json!({"kind": "fields", "page": page, "publishable_key": publishable_key,
                        "client_secret": client_secret.expose()}),
            Surface::Page { url } => json!({"kind": "page", "url": url}),
            Surface::Browser { url } => json!({"kind": "browser", "url": url}),
        }
    }

    /// The provider's page the payer is sent to; none for the fields, which are on our page.
    pub fn url(&self) -> Option<&str> {
        match self {
            Surface::Fields { .. } => None,
            Surface::Page { url } | Surface::Browser { url } => Some(url),
        }
    }
}

/// The host of `url` (no scheme, path, query or userinfo), for logs.
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.rsplit('@').next().unwrap_or(authority)
}

/// One provider session for one checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// The provider's id of the session (`cs_...`, `BRQ...`): what is expired or read later.
    pub session_id: String,
    pub surface: Surface,
    /// When the provider ends the session.
    pub expires_at: i64,
    /// Further provider objects it made (a Billing Request Flow): they name this checkout.
    pub objects: Vec<String>,
}

/// The payer's identity a provider's API wants in our request (the route's `request_data`): the
/// app asks for exactly these, the checkout hands them to the adapter for that one request, and
/// nothing keeps them. Its `Debug` shows which fields are set, never a value.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Payer {
    pub name: Option<String>,
    pub email: Option<String>,
    pub national_id: Option<String>,
    pub tax_id: Option<String>,
    pub phone: Option<String>,
}

impl std::fmt::Debug for Payer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Payer")
            .field("name", &self.name.is_some())
            .field("email", &self.email.is_some())
            .field("national_id", &self.national_id.is_some())
            .field("tax_id", &self.tax_id.is_some())
            .field("phone", &self.phone.is_some())
            .finish()
    }
}

impl Payer {
    /// The field of `name` (`name`, `email`, `national_id`, `tax_id`, `phone`).
    fn slot(&mut self, name: &str) -> Option<&mut Option<String>> {
        Some(match name {
            "name" => &mut self.name,
            "email" => &mut self.email,
            "national_id" => &mut self.national_id,
            "tax_id" => &mut self.tax_id,
            "phone" => &mut self.phone,
            _ => return None,
        })
    }

    /// Whether `value` can be the field `name`: a provider refuses less, but nothing longer or
    /// stranger is passed on.
    fn valid(name: &str, value: &str) -> bool {
        let n = value.chars().count();
        let printable = value.chars().all(|c| !c.is_control());
        match name {
            "name" => (1..=100).contains(&n) && printable,
            "email" => {
                let parts = value.split_once('@');
                n <= 254
                    && value.matches('@').count() == 1
                    && !value.chars().any(|c| c.is_whitespace() || c.is_control())
                    && parts.is_some_and(|(local, domain)| {
                        !local.is_empty()
                            && domain.contains('.')
                            && !domain.starts_with('.')
                            && !domain.ends_with('.')
                    })
            }
            "national_id" | "tax_id" => {
                (1..=30).contains(&n)
                    && value
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || " .-/".contains(c))
            }
            "phone" => {
                (4..=20).contains(&n)
                    && value
                        .chars()
                        .all(|c| c.is_ascii_digit() || " +-()".contains(c))
            }
            _ => false,
        }
    }

    /// The `payer` of a checkout body for a method whose provider wants `wanted` in our request:
    /// exactly those fields, each well formed; none when it wants nothing. The errors name the
    /// fields, never a value.
    pub fn of_body(body: &Value, wanted: &[&str]) -> Result<Option<Payer>, PayerError> {
        let given = match body.get("payer") {
            None | Some(Value::Null) => serde_json::Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return Err(PayerError::Invalid(vec!["payer".into()])),
        };
        let unexpected: Vec<String> = given
            .keys()
            .filter(|k| !wanted.contains(&k.as_str()))
            .cloned()
            .collect();
        if !unexpected.is_empty() {
            return Err(PayerError::Unexpected(unexpected));
        }
        let text = |k: &str| {
            given
                .get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
        };
        let missing: Vec<String> = wanted
            .iter()
            .copied()
            .filter(|w| text(w).is_none())
            .map(String::from)
            .collect();
        if !missing.is_empty() {
            return Err(PayerError::Required(missing));
        }
        if wanted.is_empty() {
            return Ok(None);
        }
        let mut p = Payer::default();
        let mut invalid = Vec::new();
        for &w in wanted {
            let v = text(w).unwrap_or_default();
            match p.slot(w) {
                Some(slot) if Payer::valid(w, v) => *slot = Some(v.to_string()),
                _ => invalid.push(w.to_string()),
            }
        }
        if invalid.is_empty() {
            Ok(Some(p))
        } else {
            Err(PayerError::Invalid(invalid))
        }
    }
}

/// Why a checkout's `payer` was refused: the fields, never their values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PayerError {
    /// The method's provider wants these and they were not given.
    Required(Vec<String>),
    /// Given, but the method's provider does not want them: never passed on.
    Unexpected(Vec<String>),
    /// Given, but not what such a field can be.
    Invalid(Vec<String>),
}

/// What a session is created for. Nothing in it names the checkout; the payer only where the
/// provider's API wants it ([`Payer`]).
#[derive(Debug, Clone)]
pub struct SessionRequest<'a> {
    /// The checkout's opaque reference (`pr_<base32>`): the provider's metadata and the root of
    /// every idempotency key, so a retried POST never makes two sessions.
    pub provider_ref: &'a str,
    /// The idempotency key of the session, when it is not `provider_ref`: a request that is made
    /// again with a later `expires_at` needs another one.
    pub key: Option<&'a str>,
    /// The registry's method id (`card`, `sepa_debit`, `blik`, ...).
    pub method: &'a str,
    /// The provider's own id for the method, which the session names (Stripe's
    /// `payment_method_types`: Apple Pay is a `card`, a bank transfer `customer_balance`).
    pub provider_type: &'a str,
    /// The provider converts the charge into the payer's currency (Stripe's Adaptive Pricing):
    /// a one-off BLIK of a euro price is paid in zloty.
    pub convert: bool,
    pub surface: SurfaceKind,
    /// What the session charges: the whole prepaid amount, or one month of a recurring plan.
    pub amount_cents: i64,
    pub currency: &'a str,
    /// The line the payer sees, e.g. `Azlin Storage 1TB, 12 months`.
    pub description: &'a str,
    /// A plan the provider charges every month until it is cancelled.
    pub recurring: bool,
    /// The free days before a recurring plan's first charge (the free month).
    pub free_days: i64,
    pub success_url: &'a str,
    pub cancel_url: &'a str,
    pub expires_at: i64,
    /// The page's language (`de`), when the app said.
    pub locale: Option<&'a str>,
    pub now: i64,
    /// The payer's declared country, two letters: the payment's country for a provider that asks
    /// (dLocal, EBANX).
    pub country: &'a str,
    /// The payer's identity, only for a route whose provider wants it in our request.
    pub payer: Option<&'a Payer>,
}

/// What an adapter knows of a stored checkout: never its id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checkout {
    pub provider_ref: String,
    /// The currency it charges (`PLN`): a refund is in it, in the provider's own unit.
    pub currency: String,
    /// The provider session it has now (none before it was made).
    pub session_id: Option<String>,
    /// The provider's mandate or subscription.
    pub mandate_ref: Option<String>,
    /// Every provider object known to belong to it (`provider_objects`).
    pub objects: Vec<String>,
    pub recurring: bool,
}

/// What the token server can show of one provider for one checkout (the app's pills).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderOffer {
    pub provider: &'static str,
    /// `processor` (Azlin sells) or `merchant_of_record` (the provider sells).
    pub kind: &'static str,
    /// The hosts its pages live on (the app's registry has the binding list).
    pub origins: Vec<String>,
    pub fields_page: Option<String>,
    pub methods: Vec<MethodOffer>,
}

/// One method of a provider's offer: a route of the registry the server can sell now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodOffer {
    /// The registry's method id (the pill).
    pub method: String,
    /// The provider's own id for it, which its session names (`payment_method_types`).
    pub provider_type: String,
    /// Where the app may show it, best first, already narrowed to the app and the adapter.
    pub surfaces: Vec<SurfaceKind>,
    /// `instant` or `days`: whether the app waits for the outcome or checks back later.
    pub settles: &'static str,
    /// Whether it charges later periods without the payer.
    pub recurring: bool,
    /// What the payer does (`fields`, `redirect`, `qr`, `code`, `push`, `voucher`, `debit`,
    /// `transfer`): the popover's waiting text follows it.
    pub flow: &'static str,
    /// Where the payer finishes (`phone_qr`, `bank_login`, ...).
    pub handoff: &'static str,
    /// Its place in the payer country's order of use (0 = most used): the pill order.
    pub rank: usize,
    /// The currency the session charges: the payer's own where the price ladder has it and the
    /// route takes it, else the ladder's own.
    pub currency: String,
    /// What the session charges; none when the request named no tier.
    pub charge: Option<Amount>,
    /// The currency the payer sees when the provider converts the charge (a one-off BLIK of a
    /// euro price is paid in zloty); none when the charge is paid as it is.
    pub presented_in: Option<String>,
    /// How long its code, QR or voucher lives (0 = not applicable): the popover counts it down.
    pub expires_minutes: i64,
    /// `low`, `medium`, `high` or `unknown`: the fee's share of the price.
    pub fee_level: &'static str,
    /// The cheapest route of this method among all the offers (the "via ..." default).
    pub preferred: bool,
    /// The personal data the payer gives the provider on this route (`name`, `email`, ...),
    /// wherever it is typed: the app says so before the payer picks the method. Empty for an
    /// anonymous route.
    pub needs_identity: Vec<&'static str>,
    /// The part of it the provider's API wants in our request: the app asks the payer for exactly
    /// these and the checkout passes them on once, keeping none. Empty when the provider's
    /// own page asks.
    pub identity_in_app: Vec<&'static str>,
}

impl ProviderOffer {
    pub fn to_json(&self) -> Value {
        let methods: Vec<Value> = self
            .methods
            .iter()
            .map(|m| {
                let surfaces: Vec<&str> = m.surfaces.iter().map(|s| s.name()).collect();
                let mut j = json!({"method": m.method, "provider_type": m.provider_type,
                                   "surfaces": surfaces, "settles": m.settles, "recurring": m.recurring,
                                   "flow": m.flow, "handoff": m.handoff, "rank": m.rank,
                                   "currency": m.currency,
                                   "expires_minutes": m.expires_minutes, "fee_level": m.fee_level,
                                   "preferred": m.preferred, "needs_identity": m.needs_identity,
                                   "identity_in_app": m.identity_in_app});
                if let Some(c) = &m.charge {
                    j["amount_cents"] = json!(c.minor);
                    j["currency"] = json!(c.currency);
                }
                if let Some(p) = &m.presented_in {
                    j["presented_in"] = json!(p);
                }
                j
            })
            .collect();
        let mut v = json!({"provider": self.provider, "kind": self.kind, "origins": self.origins,
                           "methods": methods});
        if let Some(p) = &self.fields_page {
            v["fields_page"] = json!(p);
        }
        v
    }
}

/// What an offer is asked for.
#[derive(Debug, Clone, Default)]
pub struct OfferCtx<'a> {
    /// The payer's declared country of residence, two letters.
    pub country: &'a str,
    /// The currencies the checkout may charge, the payer's own first: the payer's currency where
    /// the price ladder prices the tier in it, then the ladder's own; a renewal's one locked
    /// currency.
    pub currencies: Vec<String>,
    /// The price ladder's own currency: the only one a provider is asked to convert for the
    /// payer, and the one a provider's fee is read on.
    pub base: &'a str,
    /// A monthly plan the provider charges until it is cancelled.
    pub recurring: bool,
    /// The months paid at once (1 for a monthly plan).
    pub months: i64,
    /// What the checkout costs in each of `currencies`; empty when the request named no tier,
    /// and then neither fees nor amount limits are checked.
    pub prices: Vec<Amount>,
    /// The price ladder's methods the tier is sold with (`sepa`, `card`, ...); empty: every one.
    pub ladder_methods: &'a [String],
    /// The surfaces the app can show; empty: every one.
    pub surfaces: &'a [SurfaceKind],
}

impl OfferCtx<'_> {
    /// `wanted` narrowed to what the app can show.
    pub fn narrow(&self, wanted: &[SurfaceKind]) -> Vec<SurfaceKind> {
        wanted
            .iter()
            .copied()
            .filter(|s| self.surfaces.is_empty() || self.surfaces.contains(s))
            .collect()
    }
}

/// One provider event after its signature was checked: typed fields only, nothing of the payer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderEvent {
    /// The provider's event id: each counts once (`webhook_events`).
    pub id: String,
    /// The provider's time of the event (unix seconds), for the replay window.
    pub created_at: i64,
    /// The provider's event type (`payment_intent.succeeded`, `payments.confirmed`).
    pub kind: String,
    /// The object the event is about.
    pub object_id: Option<String>,
    /// Our reference (`pr_...`) where the object carries it.
    pub provider_ref: Option<String>,
    /// Every provider object the event names (sessions, payments, mandates, subscriptions).
    pub objects: Vec<String>,
    /// The provider's payment the event is about (a PaymentIntent, a GoCardless payment).
    pub payment: Option<String>,
    /// The provider's mandate or subscription.
    pub mandate: Option<String>,
    /// In the minor unit of `currency` (ISO 4217), whatever unit the provider counts in.
    pub amount_cents: Option<i64>,
    /// The currency of `amount_cents` (`PLN`).
    pub currency: Option<String>,
    /// The euro cents the provider settled this money for, where it says (Stripe's balance
    /// transaction, GoCardless's payout exchange): the books' euros of a payment in another
    /// currency. A provider's estimate never counts.
    pub settled_eur: Option<i64>,
    /// A decline code or reason code (`insufficient_funds`, `AM04`).
    pub reason: Option<String>,
    /// The provider's sentence about it where it is a fixed one that names nobody
    /// ([`decline_text`]): Stripe's and dLocal's; none from GoCardless.
    pub reason_text: Option<String>,
    /// The payment instrument's country: VAT evidence, nothing more.
    pub country: Option<[u8; 2]>,
    /// The provider says the money is not there yet (Stripe's `payment_status: unpaid` on a
    /// completed session).
    pub unpaid: bool,
}

/// Why a payment did not go through, in a few words every provider's codes map to: the app says
/// it to the payer, AzCtl to the operator. The provider's own code and sentence are kept beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decline {
    /// Not enough money on the card or the account.
    InsufficientFunds,
    /// The card's bank said no without a reason.
    CardDeclined,
    ExpiredCard,
    /// A card number, security code or expiry date that is wrong.
    IncorrectDetails,
    /// 3-D Secure or the bank's app did not confirm the payment.
    AuthenticationFailed,
    /// The bank or the provider suspects fraud (a card reported lost or stolen, a high risk score).
    Suspected,
    /// A limit of the card or the account was reached.
    LimitExceeded,
    /// A failure on the way that a later try may not have.
    TryAgain,
    /// The payer's bank refused a debit (or asked the payer to talk to it).
    BankRefused,
    /// The account was closed or moved.
    AccountClosed,
    /// The payer cancelled.
    Cancelled,
    Other,
}

impl Decline {
    pub fn name(self) -> &'static str {
        match self {
            Decline::InsufficientFunds => "insufficient_funds",
            Decline::CardDeclined => "card_declined",
            Decline::ExpiredCard => "expired_card",
            Decline::IncorrectDetails => "incorrect_details",
            Decline::AuthenticationFailed => "authentication_failed",
            Decline::Suspected => "suspected",
            Decline::LimitExceeded => "limit_exceeded",
            Decline::TryAgain => "try_again",
            Decline::BankRefused => "bank_refused",
            Decline::AccountClosed => "account_closed",
            Decline::Cancelled => "cancelled",
            Decline::Other => "other",
        }
    }

    /// The shared word for a provider's code: Stripe's decline and error codes
    /// (https://docs.stripe.com/declines/codes), GoCardless's causes and the SEPA reason codes
    /// it passes on (https://developer.gocardless.com/api-reference/#events-reason-codes), dLocal's
    /// payment status codes (https://docs.dlocal.com/reference/payment-status-codes); the sets do
    /// not overlap in meaning, so one table serves every adapter.
    pub fn of(code: &str) -> Decline {
        match code.trim() {
            "insufficient_funds" | "AM04" | "302" | "319" => Decline::InsufficientFunds,
            "expired_card" | "309" => Decline::ExpiredCard,
            "incorrect_cvc"
            | "invalid_cvc"
            | "incorrect_number"
            | "invalid_number"
            | "invalid_expiry_month"
            | "invalid_expiry_year"
            | "incorrect_zip"
            | "invalid_bank_details"
            | "AC01"
            | "314"
            | "315"
            | "324" => Decline::IncorrectDetails,
            "authentication_required"
            | "payment_intent_authentication_failure"
            | "authentication_not_handled"
            | "320"
            | "330"
            | "341" => Decline::AuthenticationFailed,
            "lost_card" | "stolen_card" | "fraudulent" | "pickup_card" | "merchant_blacklist"
            | "303" | "304" | "310" | "311" | "313" | "317" => Decline::Suspected,
            "card_velocity_exceeded"
            | "withdrawal_count_limit_exceeded"
            | "305"
            | "325"
            | "344" => Decline::LimitExceeded,
            "processing_error"
            | "try_again_later"
            | "issuer_not_available"
            | "reenter_transaction"
            | "321"
            | "327"
            | "102"
            | "800" => Decline::TryAgain,
            "bank_account_closed"
            | "bank_account_transferred"
            | "account_closed"
            | "AC04"
            | "AC06"
            | "MD07"
            | "308"
            | "326" => Decline::AccountClosed,
            "refer_to_payer"
            | "mandate_cancelled"
            | "mandate_expired"
            | "authorisation_disputed"
            | "MS02"
            | "MS03"
            | "MD01"
            | "MD06"
            | "AG01"
            | "SL01"
            | "RR04"
            | "301"
            | "306"
            | "312" => Decline::BankRefused,
            "cancelled" | "customer_cancelled" | "331" | "340" => Decline::Cancelled,
            "generic_decline"
            | "card_declined"
            | "do_not_honor"
            | "not_permitted"
            | "transaction_not_allowed"
            | "card_not_supported"
            | "payment_method_provider_decline"
            | "300" => Decline::CardDeclined,
            _ => Decline::Other,
        }
    }
}

/// A provider's sentence about a decline, kept only when it cannot name anybody: printable ASCII,
/// no `@`, no run of four digits (a card's or an account's), at most 160 characters. Providers
/// whose sentences may name the payer (GoCardless's descriptions) never hand one in.
pub fn decline_text(text: Option<&str>) -> Option<String> {
    let t = text?.trim();
    let mut digits = 0;
    for b in t.bytes() {
        digits = if b.is_ascii_digit() { digits + 1 } else { 0 };
        if digits >= 4 || b == b'@' || !(b == b' ' || b.is_ascii_graphic()) {
            return None;
        }
    }
    (!t.is_empty()).then(|| t.chars().take(160).collect())
}

/// What a recorded payment was reversed by (`payment_events.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reversal {
    SepaReturn,
    Chargeback,
    Refund,
}

impl Reversal {
    pub fn kind(self) -> &'static str {
        match self {
            Reversal::SepaReturn => "sepa_return",
            Reversal::Chargeback => "chargeback",
            Reversal::Refund => "refund",
        }
    }
}

/// What the payment side does with an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutcomeKind {
    /// Approve the checkout: a card paid, a mandate accepted for a plan's free month.
    Authorized,
    /// The payer committed but the money is not there yet: a debit submitted, a voucher or a
    /// transfer waiting to be paid, a BLIK code waiting for its approval. The token server
    /// approves a debit in good faith (D37) and waits for the money for everything else.
    Pending,
    /// Money arrived: for a recurring plan one more month, counted once per `period` (the
    /// provider's invoice or payment); for a prepaid one the settlement of what was approved.
    Paid {
        period: Option<String>,
    },
    /// A payment failed: nothing on an open checkout (the payer may try again); on an approved one
    /// a SEPA return only for a debit whose payment the provider's own read still says did not
    /// succeed - any other failure of an approved checkout is an earlier attempt's, kept as its
    /// record (MONEY2-1).
    Failed {
        reason: String,
    },
    /// The provider's session is over without a payment.
    Declined {
        reason: String,
    },
    /// The session ran out.
    Expired,
    Reversal(Reversal),
    /// A reversal the provider told us about did not stand (MONEY2-9): a refund that failed, a
    /// dispute the merchant won. `key` names the refund or the dispute the reversal was booked
    /// under; the payment side books the correction and approves the checkout again when no other
    /// reversal of it stands ([`crate::payments::restore_reversal`]).
    Restore,
    /// The recurring plan ended at the provider; the months paid stay.
    RecurringCancelled,
    /// The issuer wants the payer to confirm a payment (3-D Secure): a renewal made without the
    /// payer, or a first payment the payer has not answered yet. Nothing is written. The
    /// provider's own state is the one record: the payer's app asks for it
    /// ([`ProviderAdapter::plan_action`]) and the provider answers with the page to open.
    ActionRequired,
    /// The provider paid out (or accounted) the money of an earlier payment: its euros are known
    /// now (GoCardless's payout of a payment in another currency).
    Settled,
    /// Nothing changes; the event links provider objects to the checkout (and maybe a country).
    Linked,
}

/// One event's meaning for one checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Our reference, when the event carries it.
    pub provider_ref: Option<String>,
    /// The provider objects that name the checkout when the reference is missing.
    pub objects: Vec<String>,
    /// The provider's id of what this outcome is about (a payment, a refund, a dispute): a
    /// reversal or a failure counts once per key.
    pub key: Option<String>,
    pub event_id: String,
    pub created_at: i64,
    pub kind: OutcomeKind,
    pub amount_cents: Option<i64>,
    /// The currency of `amount_cents`.
    pub currency: Option<String>,
    /// The euros the provider settled the money for, when the event says.
    pub settled_eur: Option<i64>,
    /// The provider object whose read gives those euros when the event does not (a PaymentIntent,
    /// a refund, a payment): read only for a payment in another currency than the euro.
    pub settle: Option<String>,
    pub mandate_ref: Option<String>,
    pub country: Option<[u8; 2]>,
    /// An object to read before the outcome is recorded (its amount is not in the event).
    pub fetch: Option<String>,
    /// The provider's sentence about a failure or a decline ([`ProviderEvent::reason_text`]).
    pub reason_text: Option<String>,
    /// The provider session this event is about, when it is about one (Stripe: the Checkout
    /// Session of a `checkout.session.*` event). An expiry closes a checkout only when it is the
    /// expiry of the session the checkout is on now (REVIEW28 T1-1); none: the adapter has one
    /// session per checkout.
    pub session: Option<String>,
    /// A reversal that is one for good: booked under its key once, and not again after it was
    /// undone. An event that only says again that the money of a dispute left may come late, behind
    /// the one that says the merchant won it.
    pub once: bool,
}

impl Outcome {
    /// `kind` for `ev`, with what the event names.
    pub fn of(ev: &ProviderEvent, kind: OutcomeKind) -> Outcome {
        Outcome {
            provider_ref: ev.provider_ref.clone(),
            objects: ev.objects.clone(),
            key: None,
            event_id: ev.id.clone(),
            created_at: ev.created_at,
            kind,
            amount_cents: ev.amount_cents,
            currency: ev.currency.clone(),
            settled_eur: ev.settled_eur,
            settle: None,
            mandate_ref: ev.mandate.clone(),
            country: ev.country,
            fetch: None,
            reason_text: ev.reason_text.clone(),
            session: None,
            once: false,
        }
    }
}

/// The events of one verified webhook (GoCardless sends several at once).
#[derive(Debug, Clone, Default)]
pub struct Verified {
    pub events: Vec<ProviderEvent>,
    /// Objects a notification only names (EBANX's payment hashes): each is read back from the
    /// provider ([`ProviderAdapter::read_hint`]) and its answer is the event.
    pub hints: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WebhookError {
    #[error("no webhook secret is configured for this provider")]
    NotConfigured,
    #[error("the webhook signature does not verify")]
    BadSignature,
    #[error("the signature's time is outside the tolerance")]
    Stale,
    #[error("the webhook body is not the provider's: {0}")]
    Malformed(String),
}

impl WebhookError {
    /// A body that does not read as the provider's: serde's description without the values it
    /// quotes (a webhook carries the payer's name and address, ARCH27 RF10).
    pub fn malformed(e: impl std::fmt::Display) -> WebhookError {
        WebhookError::Malformed(azlin_proto::scrub::serde_message(&e.to_string()))
    }
}

/// Longest web address of a provider's page that is passed on to the payer's app.
pub const MAX_PAGE_URL: usize = 2048;

/// What the provider says of a recurring plan's latest payment, for the payer's app.
#[derive(Clone, PartialEq, Eq)]
pub enum PlanAction {
    /// Nothing waits for the payer (also what a provider without such a step says).
    Settled,
    /// The payer has to confirm a payment. `since` is the provider's time of the invoice (seconds
    /// since 1970); `url` is the provider's own page, a secret of the payer.
    Waiting { since: i64, url: String },
    /// The plan has ended at the provider.
    Ended,
}

impl std::fmt::Debug for PlanAction {
    /// The page's address is never shown: whoever holds it can open the invoice.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanAction::Settled => f.write_str("Settled"),
            PlanAction::Waiting { since, .. } => f
                .debug_struct("Waiting")
                .field("since", since)
                .field("url", &"<hidden>")
                .finish(),
            PlanAction::Ended => f.write_str("Ended"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AdapterError {
    /// No answer at all.
    #[error("the provider was not reached: {0}")]
    Transport(String),
    /// The provider refused the request (a 4xx): its error code only.
    #[error("the provider refused ({status}): {code}")]
    Refused { status: u16, code: String },
    /// The provider failed or limited us (a 5xx, 429): try again later.
    #[error("the provider is unavailable ({status})")]
    Unavailable { status: u16 },
    #[error("the provider's answer was not understood: {0}")]
    Answer(String),
    #[error("{0}")]
    Unsupported(&'static str),
}

impl AdapterError {
    /// An answer that does not read as the provider's: serde's description without the values
    /// it quotes (an answer carries client secrets and the payer's details, ARCH27 RF10).
    pub fn answer(e: impl std::fmt::Display) -> AdapterError {
        AdapterError::Answer(azlin_proto::scrub::serde_message(&e.to_string()))
    }

    /// Whether the provider judged this very request: nothing came of it, and nothing will. A
    /// conflict or an idempotency error is about another request under the same key, 401 and 403
    /// are about our own key, and an answer that did not come says nothing.
    pub fn judged(&self) -> bool {
        match self {
            AdapterError::Refused { status, code } => {
                !matches!(status, 401 | 403 | 409) && !code.contains("idempotency")
            }
            AdapterError::Unsupported(_) => true,
            _ => false,
        }
    }

    /// Whether the same call may work later.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            AdapterError::Transport(_) | AdapterError::Unavailable { .. }
        )
    }
}

/// A provider call is sorted by the one outcome type too (ARCH27 RF2, K6): a refusal (4xx), a
/// rate limit (429) and a call this adapter does not make did nothing; no answer, a 5xx and an
/// answer that does not read may have created what was asked (a payment, a refund), so nothing
/// that undoes the steps before it may run.
impl azlin_proto::outcome::MayHaveApplied for AdapterError {
    fn may_have_applied(&self) -> bool {
        match self {
            AdapterError::Transport(_) | AdapterError::Answer(_) => true,
            AdapterError::Unavailable { status } => *status != 429,
            AdapterError::Refused { .. } | AdapterError::Unsupported(_) => false,
        }
    }
}

/// A charge of a way to pay its payer kept (the automatic top-up of the credits).
#[derive(Debug, Clone, Copy)]
pub struct KeptCharge<'a> {
    /// Our reference: what the provider's event names, and its idempotency key.
    pub provider_ref: &'a str,
    /// What [`ProviderAdapter::kept_method`] gave.
    pub kept: &'a str,
    pub amount_cents: i64,
    pub currency: &'a str,
    pub description: &'a str,
}

/// A refund with a name of ours, so that the provider can be asked later what became of it.
#[derive(Debug, Clone, Copy)]
pub struct NamedRefund<'a> {
    /// Our reference of the checkout; with `n` the refund's name and its idempotency key.
    pub provider_ref: &'a str,
    /// The provider's payment it goes back from.
    pub payment: &'a str,
    pub n: i64,
    pub cents: i64,
    pub currency: &'a str,
}

/// What a provider has of a [`NamedRefund`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefundState {
    /// It is made, under this id: on its way, or arrived.
    Made(String),
    /// It was made, under this id, and nothing went out: the money is ours again.
    Failed(String),
}

/// What a provider has of a [`KeptCharge`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChargeState {
    /// It is made, under this id: paid, or on its way.
    Made(String),
    /// It was tried and nothing was charged.
    Failed,
}

/// One payment provider. Every network call goes through `http`, the host's
/// transport; `s` is this provider's [`Secrets`].
pub trait ProviderAdapter: Shared {
    /// The app registry's id of this provider.
    fn id(&self) -> &'static str;
    /// Whose routes in the payment methods registry this adapter sells: the real provider's id
    /// (a local stand-in sells the routes of the provider it stands in for); none for an adapter
    /// that is not offered as a pill (the dev provider of the v1 page).
    fn routes_of(&self) -> Option<&'static str> {
        None
    }
    /// The host its pages are on when that is not the registry's (a local stand-in on loopback).
    fn local_origin(&self) -> Option<String> {
        None
    }
    /// The page the popover's webview loads to show this provider's fields, if it has one.
    fn fields_page(&self) -> Option<&str> {
        None
    }
    /// The hosts its sandbox's payment pages are on, as its documentation names them: a test
    /// account's pages need no setting. The live ones are configuration ([`Secrets::page_hosts`]).
    fn sandbox_page_hosts(&self) -> &'static [&'static str] {
        &[]
    }
    /// Whether the adapter can make a session for `surface`: the registry says where a method
    /// may be shown, the adapter what it can build.
    fn can_show(&self, surface: SurfaceKind) -> bool {
        matches!(surface, SurfaceKind::Page | SurfaceKind::Browser)
    }
    /// Whether the adapter charges later periods of a monthly plan by itself (a subscription, a
    /// mandate): one that does not is offered for prepaid periods only.
    fn recurs(&self) -> bool {
        true
    }
    /// One provider session for one checkout, created once per `provider_ref` (the provider's
    /// idempotency key).
    fn create_session<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>>;
    /// Whether an [`OutcomeKind::Authorized`] of a prepaid checkout says that the money is there: a
    /// card's session completed and paid. Default: it says that the payer agreed, and the money is
    /// an [`OutcomeKind::Paid`] of its own (a debit, a card that is captured later).
    fn authorized_is_paid(&self) -> bool {
        false
    }
    /// Whether this adapter makes and finds refunds by a name of ours
    /// ([`ProviderAdapter::refund_named`], [`ProviderAdapter::find_refund`]).
    fn refunds_by_name(&self) -> bool {
        false
    }
    /// Makes a refund under its name, once.
    fn refund_named<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _r: &'a NamedRefund<'a>,
    ) -> BoxFut<'a, Result<RefundState, AdapterError>> {
        Box::pin(async { Err(AdapterError::Unsupported("no refunds by name")) })
    }
    /// What became of a refund by its name; none when the provider never made it.
    fn find_refund<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _r: &'a NamedRefund<'a>,
    ) -> BoxFut<'a, Result<Option<RefundState>, AdapterError>> {
        Box::pin(async { Err(AdapterError::Unsupported("no refunds by name")) })
    }
    /// Whether a payment by `method` can keep it for later charges without the payer.
    fn keeps_method(&self, _method: &str) -> bool {
        false
    }
    /// [`ProviderAdapter::create_session`] whose payer agrees that the way to pay is charged again
    /// by [`ProviderAdapter::charge_kept`].
    fn create_session_kept<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>> {
        Box::pin(async {
            Err(AdapterError::Unsupported(
                "this provider keeps no way to pay",
            ))
        })
    }
    /// The provider's names of the way to pay that the paid checkout with these `objects` kept;
    /// none when it kept none.
    fn kept_method<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _objects: &'a [String],
    ) -> BoxFut<'a, Result<Option<String>, AdapterError>> {
        Box::pin(async { Ok(None) })
    }
    /// Charges a kept way to pay, once for each reference. The provider's objects of the payment;
    /// whether it was paid is its webhook's word. A payment the payer's bank wants confirmed is
    /// refused: nobody is there to confirm it.
    fn charge_kept<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _c: &'a KeptCharge<'a>,
    ) -> BoxFut<'a, Result<Vec<String>, AdapterError>> {
        Box::pin(async {
            Err(AdapterError::Unsupported(
                "this provider keeps no way to pay",
            ))
        })
    }
    /// What became of a [`ProviderAdapter::charge_kept`] that was asked for after `from`; none when
    /// the provider never made it.
    fn find_charge<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _c: &'a KeptCharge<'a>,
        _from: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
    ) -> BoxFut<'a, Result<Option<ChargeState>, AdapterError>> {
        Box::pin(async {
            Err(AdapterError::Unsupported(
                "this provider keeps no way to pay",
            ))
        })
    }
    /// The same checkout on another surface (`req.surface`): returns the new session when the
    /// provider needs one. The old session is not expired here: the route expires it once the
    /// checkout names the new one, so the expiry's event finds the checkout on the new session
    /// (REVIEW28 T1-1).
    fn switch_surface<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        c: &'a Checkout,
        req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>>;
    /// The objects among `objects` (a checkout's linked provider objects) that are sessions of
    /// this provider's payment pages, in the order given: of the sessions a checkout has, the one
    /// the checkout is on is the current, the others are the ones a surface switch replaced, and
    /// the hourly reconcile ends them again if their expiry failed (REVIEW28 T1-1 step 7).
    /// Default: none - the adapter has one session per checkout, or none that ends separately.
    fn sessions_among<'a>(&self, _objects: &'a [String]) -> Vec<&'a String> {
        Vec::new()
    }
    /// The objects among `objects` that are payments, in the order given: two payment objects of
    /// one prepaid checkout that both succeeded are two payments of it (a replaced session paid
    /// beside the new one). Default: none - the adapter does not tell its payments apart.
    fn payments_among<'a>(&self, _objects: &'a [String]) -> Vec<&'a String> {
        Vec::new()
    }
    /// Whether an event of a payment made by `method` (the registry's id: `card`, `sepa_debit`) can ever carry the
    /// country of the payment instrument. The tax journal's posting at an approval waits for that country only where
    /// the adapter can send it ([`crate::tax::post_booked`], X-DELTA-MONEY6-8): a sale whose adapter never sends the
    /// evidence is booked at its approval, not held for a country that does not come. Default: none - the adapter's
    /// events carry no instrument country.
    fn reports_instrument_country(&self, _method: &str) -> bool {
        false
    }
    /// Ends a session nobody may pay any more (the popover closed before paying). `now` is the
    /// host's clock, for a provider whose requests are signed with the time.
    fn expire_session<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        session_id: &'a str,
        now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>>;
    /// The provider's own webhook scheme.
    fn verify_webhook(
        &self,
        req: &Request,
        s: &Secrets,
        now: i64,
    ) -> Result<Verified, WebhookError>;
    /// The part of a webhook's check that needs the host's crypto (EBANX's RSA signature), after
    /// [`ProviderAdapter::verify_webhook`]; nothing to check by default.
    fn verify_signature<'a>(
        &'a self,
        _req: &'a Request,
        _s: &'a Secrets,
    ) -> BoxFut<'a, Result<(), WebhookError>> {
        Box::pin(async { Ok(()) })
    }
    /// The host's RSA, for an adapter that signs or checks with it (EBANX); others ignore it.
    fn use_rsa(&mut self, _rsa: std::sync::Arc<dyn Rsa>) {}
    /// The status a webhook that does not verify is answered with.
    fn refusal_status(&self) -> u16 {
        401
    }
    /// An object read with our secret key, as an event: the reconcile poll, and what an event
    /// leaves out (whose payment, what amount).
    fn fetch<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        object_id: &'a str,
        now: i64,
    ) -> BoxFut<'a, Result<ProviderEvent, AdapterError>>;
    /// The events behind a webhook's hint ([`Verified::hints`]), read back from the provider:
    /// by default the object as [`ProviderAdapter::fetch`] reads it.
    fn read_hint<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        hint: &'a str,
        now: i64,
    ) -> BoxFut<'a, Result<Vec<ProviderEvent>, AdapterError>> {
        Box::pin(async move { self.fetch(http, s, hint, now).await.map(|ev| vec![ev]) })
    }
    /// A provider event's meaning; none for an event that changes nothing.
    fn map(&self, ev: &ProviderEvent) -> Option<Outcome>;
    /// Ends a recurring plan at the provider (§ 312k BGB's cancel button).
    fn cancel_recurring<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        c: &'a Checkout,
        now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>>;
    /// Whether the provider waits for the payer on a recurring plan's latest payment (the
    /// issuer's confirmation, 3-D Secure) and where the payer answers. Read fresh at each call:
    /// the page's address is the payer's secret and is never stored. A provider without such a
    /// step answers [`PlanAction::Settled`].
    fn plan_action<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _c: &'a Checkout,
        _now: i64,
    ) -> BoxFut<'a, Result<PlanAction, AdapterError>> {
        Box::pin(async move { Ok(PlanAction::Settled) })
    }
    /// The provider's payment a refund of one paid period names: `period`, the period's own id
    /// where the payment side recorded one (a renewal's invoice or payment), else the checkout's
    /// payment among its linked `objects`; none when they name none, an error when they name
    /// several (the operator then names it).
    fn refund_target<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        period: Option<&'a str>,
        _objects: &'a [String],
        _now: i64,
    ) -> BoxFut<'a, Result<Option<String>, AdapterError>> {
        Box::pin(async move { Ok(period.map(String::from)) })
    }
    /// Refunds `cents` of the provider's `payment` (the operator's decision).
    fn refund<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        c: &'a Checkout,
        payment: &'a str,
        cents: i64,
        now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>>;
}

/// One provider with its secrets.
pub struct Provider {
    pub keys: Secrets,
    pub adapter: Box<dyn ProviderAdapter>,
}

/// The providers a token server offers, in the order `PROVIDERS` names them.
#[derive(Default)]
pub struct Providers {
    pub list: Vec<Provider>,
    /// The payment methods registry the offers are read from, checked when the server starts.
    pub registry: Registry,
    /// Where the return pages and the fields pages live (`https://pay.azlin.io`; the token
    /// server's own address in the local stack). No trailing slash.
    pub pay_base: String,
}

impl std::fmt::Debug for Providers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ids: Vec<&str> = self.list.iter().map(|p| p.keys.id.as_str()).collect();
        f.debug_struct("Providers")
            .field("ids", &ids)
            .field("pay_base", &self.pay_base)
            .finish()
    }
}

impl Providers {
    /// The adapters for `keys`, after [`check_keys`]; `dev`: the server is at a loopback address.
    pub fn build(keys: Vec<Secrets>, dev: bool, pay_base: &str) -> Result<Providers, String> {
        Providers::build_part(Part::Whole, keys, dev, pay_base)
    }

    /// [`Providers::build`] for a program that does `part` of the payments.
    ///
    /// # Errors
    ///
    /// The sentence of the first key that does not check out.
    pub fn build_part(
        part: Part,
        keys: Vec<Secrets>,
        dev: bool,
        pay_base: &str,
    ) -> Result<Providers, String> {
        check_keys_of(part, &keys, dev)?;
        let registry = Registry::builtin().map_err(|e| e.to_string())?;
        let pay_base = pay_base.trim().trim_end_matches('/').to_string();
        let mut list = Vec::new();
        for k in keys {
            let adapter = adapter_for(&k)?;
            activated_ok(&registry, &k, adapter.routes_of())?;
            page_hosts_ok(&registry, &k, adapter.as_ref())?;
            list.push(Provider { keys: k, adapter });
        }
        Ok(Providers {
            list,
            registry,
            pay_base,
        })
    }

    pub fn get(&self, id: &str) -> Option<&Provider> {
        self.list.iter().find(|p| p.keys.id == id)
    }

    /// The host's RSA, handed to the adapters that sign or check with it.
    pub fn with_rsa(mut self, rsa: std::sync::Arc<dyn Rsa>) -> Providers {
        for p in &mut self.list {
            p.adapter.use_rsa(rsa.clone());
        }
        self
    }

    /// Whether `url` is one of `p`'s own payment pages, the only kind handed to the app: a local
    /// stand-in's loopback page, a host the registry lists for the provider, one of its
    /// configured page hosts, or (with test keys) one its sandbox documents; over https except
    /// on loopback.
    pub fn page_host_ok(&self, p: &Provider, url: &str) -> bool {
        let authority = host_of(url);
        let host = authority
            .split(':')
            .next()
            .unwrap_or(authority)
            .to_ascii_lowercase();
        if p.adapter.local_origin().is_some_and(|o| o == host) {
            return url.starts_with("http://") || url.starts_with("https://");
        }
        if !url.starts_with("https://") {
            return false;
        }
        let listed = p
            .adapter
            .routes_of()
            .and_then(|id| self.registry.provider(id))
            .is_some_and(|r| r.origins.iter().any(|o| o.eq_ignore_ascii_case(&host)));
        let sandbox =
            p.keys.mode == Mode::Test && p.adapter.sandbox_page_hosts().iter().any(|h| *h == host);
        listed
            || sandbox
            || p.keys
                .page_hosts
                .iter()
                .any(|pattern| host_matches(pattern, &host))
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The return pages a session sends the payer to: they carry no id (the app knows which
    /// checkout it waits for).
    pub fn returns(&self) -> (String, String, String) {
        let base = &self.pay_base;
        (
            format!("{base}/return/ok"),
            format!("{base}/return/cancel"),
            format!("{base}/return/pending"),
        )
    }
}

/// Every method an operator activated must be one the registry has for the provider: a typo
/// would otherwise switch a method off without a word.
fn activated_ok(registry: &Registry, k: &Secrets, routes_of: Option<&str>) -> Result<(), String> {
    for m in &k.methods {
        let carried = routes_of.is_some_and(|p| registry.routes_of(m).any(|r| r.provider == p));
        if !carried {
            let var = format!("PROVIDER_{}_METHODS", env_name(&k.id));
            return Err(format!(
                "{}: {var} names {m}, a method the payment methods registry has no route of for it",
                k.id
            ));
        }
    }
    Ok(())
}

/// `scheme://host[:port]` of `url`.
fn origin_of(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => format!("{scheme}://{}", rest.split('/').next().unwrap_or("")),
        None => url.to_string(),
    }
}

fn adapter_for(k: &Secrets) -> Result<Box<dyn ProviderAdapter>, String> {
    let api = k.api_base.as_deref();
    match k.id.as_str() {
        // the pay site's fields page (PROVIDER_STRIPE_FIELDS_PAGE: pay.azlin.io/fields/stripe/v1,
        // served by routes::stripe_fields_page); without one Stripe is offered on its hosted page
        "stripe" => {
            let page = k.fields_page.as_deref();
            Ok(Box::new(stripe::Stripe::new(
                "stripe",
                api.unwrap_or(stripe::API),
                page,
            )))
        }
        // the sandbox serves its own fields page beside its API
        "fake-stripe" => {
            let api = api.ok_or("fake-stripe: no API address")?;
            let own = format!("{}/fields/fake-stripe/v1", origin_of(api));
            let page = k.fields_page.clone().unwrap_or(own);
            Ok(Box::new(stripe::Stripe::new(
                "fake-stripe",
                api,
                Some(&page),
            )))
        }
        "gocardless" => {
            let own = match k.mode {
                Mode::Test => gocardless::SANDBOX_API,
                Mode::Live => gocardless::LIVE_API,
            };
            Ok(Box::new(gocardless::GoCardless::new(
                "gocardless",
                api.unwrap_or(own),
            )))
        }
        "fake-gocardless" => {
            let api = api.ok_or("fake-gocardless: no API address")?;
            Ok(Box::new(gocardless::GoCardless::new(
                "fake-gocardless",
                api,
            )))
        }
        "dlocal" => {
            let own = match k.mode {
                Mode::Test => dlocal::SANDBOX_API,
                Mode::Live => dlocal::LIVE_API,
            };
            Ok(Box::new(dlocal::DLocal::new("dlocal", api.unwrap_or(own))))
        }
        "fake-dlocal" => {
            let api = api.ok_or("fake-dlocal: no API address")?;
            Ok(Box::new(dlocal::DLocal::new("fake-dlocal", api)))
        }
        "ebanx" => {
            let own = match k.mode {
                Mode::Test => ebanx::SANDBOX_API,
                Mode::Live => ebanx::LIVE_API,
            };
            Ok(Box::new(ebanx::Ebanx::new("ebanx", api.unwrap_or(own))))
        }
        "fake-ebanx" => {
            let api = api.ok_or("fake-ebanx: no API address")?;
            Ok(Box::new(ebanx::Ebanx::new("fake-ebanx", api)))
        }
        // test and live merchants share KOMOJU's API: the key decides
        "komoju" => Ok(Box::new(komoju::Komoju::new(
            "komoju",
            api.unwrap_or(komoju::API),
        ))),
        "fake-komoju" => {
            let api = api.ok_or("fake-komoju: no API address")?;
            Ok(Box::new(komoju::Komoju::new("fake-komoju", api)))
        }
        other => Err(format!("{other}: no adapter for this provider")),
    }
}

// ---- helpers the adapters share ----

/// `application/x-www-form-urlencoded`, as Stripe's API takes it (brackets percent-encoded).
pub fn form_encode<K: AsRef<str>, V: AsRef<str>>(pairs: &[(K, V)]) -> String {
    fn enc(s: &str, out: &mut String) {
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    out.push(b as char)
                }
                b' ' => out.push('+'),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
    }
    let mut out = String::new();
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        enc(k.as_ref(), &mut out);
        out.push('=');
        enc(v.as_ref(), &mut out);
    }
    out
}

/// The pairs of a form body, decoded (`+` is a space, `%XX` a byte, invalid UTF-8 replaced).
pub fn form_decode(body: &str) -> Vec<(String, String)> {
    fn dec(s: &str) -> String {
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while let Some(&b) = bytes.get(i) {
            let hex = |at: usize| bytes.get(at).and_then(|c| (*c as char).to_digit(16));
            match b {
                b'+' => out.push(b' '),
                b'%' => match (hex(i + 1), hex(i + 2)) {
                    (Some(h), Some(l)) => {
                        out.push((h * 16 + l) as u8);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                },
                _ => out.push(b),
            }
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }
    body.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('=') {
            Some((k, v)) => (dec(k), dec(v)),
            None => (dec(p), String::new()),
        })
        .collect()
}

/// A provider id we keep (an object id, a reference, a code): ASCII letters, digits, `_`, `-`
/// and `.`, at most [`MAX_ID_LEN`]; anything else is dropped, so a body cannot put text into
/// our tables or a path into a URL.
pub fn clean_id(v: Option<&str>) -> Option<String> {
    let v = v?.trim();
    let ok = !v.is_empty()
        && v.len() <= MAX_ID_LEN
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.');
    ok.then(|| v.to_string())
}

/// Our reference (`pr_` and base32, at most [`MAX_REF_LEN`]), or none.
pub fn clean_ref(v: Option<&str>) -> Option<String> {
    clean_id(v).filter(|r| {
        r.len() <= MAX_REF_LEN
            && r.starts_with("pr_")
            && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

/// A currency code as an event names it (`pln` -> `PLN`); none for anything else.
pub fn clean_currency(v: Option<&str>) -> Option<String> {
    let c = v?.trim().to_ascii_uppercase();
    (c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase())).then_some(c)
}

/// A country code as the VAT evidence keeps it.
pub fn clean_country(v: Option<&str>) -> Option<[u8; 2]> {
    let b = v?.trim().as_bytes();
    match b {
        [a, c] if a.is_ascii_alphabetic() && c.is_ascii_alphabetic() => {
            Some([a.to_ascii_uppercase(), c.to_ascii_uppercase()])
        }
        _ => None,
    }
}

/// A JSON object written field by field, so an amount goes in as the exact decimal it is
/// (`raw`), never through a float; strings are escaped by serde_json.
pub(crate) struct JsonObject(String);

impl Default for JsonObject {
    fn default() -> JsonObject {
        JsonObject::new()
    }
}

impl JsonObject {
    pub fn new() -> JsonObject {
        JsonObject(String::from("{"))
    }

    /// `key` with `raw` JSON as its value (a number's text, a nested object).
    pub fn raw(mut self, key: &str, raw: &str) -> JsonObject {
        if self.0.len() > 1 {
            self.0.push(',');
        }
        self.0
            .push_str(&serde_json::to_string(key).unwrap_or_default());
        self.0.push(':');
        self.0.push_str(raw);
        self
    }

    /// `key` with the string `value`.
    pub fn str(self, key: &str, value: &str) -> JsonObject {
        let v = serde_json::to_string(value).unwrap_or_default();
        self.raw(key, &v)
    }

    /// `other`'s fields after this one's.
    pub fn merge(mut self, other: JsonObject) -> JsonObject {
        let fields = other.0.get(1..).unwrap_or("");
        if !fields.is_empty() {
            if self.0.len() > 1 {
                self.0.push(',');
            }
            self.0.push_str(fields);
        }
        self
    }

    pub fn end(mut self) -> String {
        self.0.push('}');
        self.0
    }
}

/// One call to a provider's API.
pub(crate) struct Call {
    pub method: &'static str,
    pub url: String,
    pub body: Option<Vec<u8>>,
    pub content_type: Option<&'static str>,
    pub headers: Vec<(&'static str, String)>,
    /// The provider's own limit ([`Secrets::timeout`]).
    pub timeout: std::time::Duration,
}

/// Sends `c` with `secret` as the bearer token and reads the JSON answer: a 2xx is the body, a
/// 429 or 5xx is [`AdapterError::Unavailable`], any other status [`AdapterError::Refused`] with
/// the provider's error code read by `code_of` (never its message, which may name the payer).
pub(crate) async fn call(
    http: &dyn Http,
    secret: &str,
    c: Call,
    code_of: fn(&Value) -> Option<String>,
) -> Result<(u16, Value), AdapterError> {
    let mut headers = c.headers;
    headers.push(("user-agent", USER_AGENT.to_string()));
    let req = HttpRequest {
        method: c.method,
        url: &c.url,
        body: c.body,
        content_type: c.content_type,
        accept: Some("application/json"),
        bearer: Some(secret),
        headers,
        timeout: Some(c.timeout),
    };
    let reply = http.send(req).await.map_err(|e| {
        let short: String = e.chars().take(200).collect();
        AdapterError::Transport(short)
    })?;
    let body: Value = if reply.body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&reply.body).unwrap_or(Value::Null)
    };
    match reply.status {
        200..=299 => Ok((reply.status, body)),
        429 | 500..=599 => Err(AdapterError::Unavailable {
            status: reply.status,
        }),
        status => Err(AdapterError::Refused {
            status,
            code: code_of(&body).unwrap_or_else(|| "unknown".into()),
        }),
    }
}

/// The ids of `list` that are set and clean, without repeats.
/// The one object of `objects` that `is_payment` says is a payment: none without one, an error
/// naming them when there are several (a checkout paid twice, or a session switched).
pub fn one_payment(
    objects: &[String],
    is_payment: impl Fn(&str) -> bool,
) -> Result<Option<String>, AdapterError> {
    let found: Vec<&String> = objects.iter().filter(|o| is_payment(o)).collect();
    match found.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some((*one).clone())),
        _ => Err(AdapterError::Answer(format!(
            "the checkout has several payments ({}): name the one to refund",
            found
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

pub(crate) fn ids<'a>(list: impl IntoIterator<Item = Option<&'a str>>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in list.into_iter().filter_map(clean_id) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Metadata as the adapters read it: our reference and nothing else.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RefMeta {
    pub provider_ref: Option<String>,
}
