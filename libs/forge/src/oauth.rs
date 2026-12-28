//! The two sign-ins that need a registered app: GitHub's device flow and the browser sign-in with
//! PKCE (GitLab; GitHub's web flow needs a client secret to refresh, so GitHub gets the device
//! flow only; Forgejo has the browser sign-in only). Both stay DORMANT while a host has no client id:
//! [`client_for`] says "not set up yet" in a typed answer. The ids are one constant per host
//! ([`AZLIN_CLIENTS`]), and the workspace settings may name another.
//!
//! - [`endpoints`]: where a host keeps its authorize, token and device endpoints. GitHub: the web
//!   host (`github.com`, a server, `SUBDOMAIN.ghe.com`), not the API host. GitLab: the instance.
//! - [`device_start`], [`device_poll`] and [`device_wait`]: RFC 8628. The code the person types, the
//!   polling with the host's interval, `slow_down` (the interval grows by 5 s and never shrinks),
//!   the expiry, a cancel, and a few failed calls in a row before it gives up. The clock and the
//!   waiting are a [`Pacer`] the caller owns, so a test never sleeps.
//! - [`pkce`], [`authorize_url`], [`exchange_code`]: the browser sign-in. The system browser and the
//!   loopback listener are azul's `AuthSession`; this module makes the verifier, the challenge
//!   (RFC 7636, S256), the URL, and trades the code for tokens. No client secret is ever sent.
//! - [`refresh_tokens`] and [`OAuthRefresher`]: a new access token for an account's refresh token,
//!   written back under the keyring entry's lock by the grant store.
//! - [`revoke`]: GitHub cannot revoke a device-flow token without the app's secret, so the answer
//!   is the page where the person ends it; GitLab's endpoint is tried and its answer reported.
//!
//! Every token is a [`Secret`]: `Debug` prints `***`. Caps with a diagnostic: the device code's
//! life, the polling interval, the number of polls, the lengths of what a host sends. No global
//! state; no random source or clock of its own.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use azul_crypto::compat::{base64url_nopad, pkce_s256_challenge};
use azul_crypto::Rng;
use azul_storage::oauth::is_token_endpoint;
use azul_storage::{CallLimits, HttpCall, Method, Transport};

use crate::accounts::{AccountId, Grant, GrantKind, Refresher};
use crate::error::ForgeError;
use crate::model::ForgeKind;
use crate::secret::Secret;
use crate::transport::valid_host;
use crate::urlenc::encode_component;

/// The longest a device code is waited for, whatever the host says (GitHub: 900 s).
pub const MAX_DEVICE_SECS: u64 = 1800;
/// The shortest and the longest wait between two polls. The host's `interval` is raised to the
/// first and cut at the second, with the cut named in [`DeviceCode::notes`].
pub const MIN_INTERVAL_SECS: u64 = 1;
pub const MAX_INTERVAL_SECS: u64 = 60;
/// The interval RFC 8628 says to use when the host names none.
pub const DEFAULT_INTERVAL_SECS: u64 = 5;
/// The most polls of one sign-in. At the shortest interval this is longer than the longest wait.
pub const MAX_POLLS: u32 = 2000;
/// How many calls in a row may fail to get an answer before the sign-in gives up.
pub const MAX_TRANSPORT_FAILS: u32 = 3;
/// The longest text of a host's answer we keep (a code, a URL, a token).
pub const MAX_FIELD_LEN: usize = 4096;
/// An access token that claims to live longer than this lives this long.
pub const MAX_LIFETIME_SECS: u64 = 10 * 365 * 24 * 3600;

/// Why a sign-in step did not bring what it should. Never holds a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInError {
    /// No client id is configured for this host: the sign-in is dormant, not broken.
    NotSetUp,
    /// The person said no at the host.
    Denied,
    /// The code ran out before the person entered it.
    Expired,
    /// The caller's pacer said stop.
    Cancelled,
    /// The host has the device flow off (GitHub: "Enable Device Flow" is not ticked on the app;
    /// GitLab: an instance or an application without the grant).
    DeviceFlowOff,
    /// The host refused: OAuth's `error` code and its description (capped).
    Rejected {
        status: u16,
        error: String,
        description: String,
    },
    /// No answer at all (DNS, connection, TLS, a timeout).
    Transport(String),
    /// An answer that is no OAuth answer, or an address a code or a token may not go to.
    Protocol(String),
    /// A cap was hit: the sentence says which.
    Limit(String),
    /// The random source failed; nothing was made.
    Random,
}

impl fmt::Display for SignInError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignInError::NotSetUp => f.write_str("browser sign-in is not set up yet for this host"),
            SignInError::Denied => f.write_str("the sign-in was declined at the host"),
            SignInError::Expired => f.write_str("the code ran out before it was entered"),
            SignInError::Cancelled => f.write_str("the sign-in was cancelled"),
            SignInError::DeviceFlowOff => f.write_str("the host has the device sign-in switched off"),
            SignInError::Rejected {
                status,
                error,
                description,
            } => {
                let what = if error.is_empty() {
                    format!("HTTP {status}")
                } else {
                    error.clone()
                };
                if description.is_empty() {
                    write!(f, "the host refused ({what})")
                } else {
                    write!(f, "the host refused ({what}): {description}")
                }
            }
            SignInError::Transport(why) => write!(f, "the host did not answer: {why}"),
            SignInError::Protocol(why) | SignInError::Limit(why) => f.write_str(why),
            SignInError::Random => f.write_str("no random numbers are available on this device"),
        }
    }
}

impl std::error::Error for SignInError {}

impl SignInError {
    /// Whether only a new sign-in helps: the code, the refresh token or the client was refused.
    #[must_use]
    pub fn needs_new_sign_in(&self) -> bool {
        matches!(
            self,
            SignInError::Rejected { error, .. }
                if matches!(
                    error.as_str(),
                    "invalid_grant"
                        | "bad_refresh_token"
                        | "bad_verification_code"
                        | "invalid_client"
                        | "unauthorized_client"
                        | "incorrect_client_credentials"
                )
        )
    }

    /// A stable code for the words of the dialog.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            SignInError::NotSetUp => "not-set-up",
            SignInError::Denied => "denied",
            SignInError::Expired => "expired",
            SignInError::Cancelled => "cancelled",
            SignInError::DeviceFlowOff => "device-flow-off",
            SignInError::Rejected { .. } => "rejected",
            SignInError::Transport(_) => "transport",
            SignInError::Protocol(_) => "protocol",
            SignInError::Limit(_) => "limit",
            SignInError::Random => "random",
        }
    }
}

/// Whether a browser or device sign-in can start for a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Setup {
    /// No client id is configured. The dialog says "not set up yet" in plain words; no error.
    NotSetUp,
    /// A client id from the shared config (`oauth.<provider>`), trimmed.
    Ready(String),
}

/// The client ids of Azlin's own registrations, one line per host. They are public values: a device
/// or browser sign-in proves itself without a secret, and there is none here. An empty one is "not
/// registered yet", and the sign-in for that host says so. The owner fills in the first two
/// (design/forge/oauth_registration.md).
pub static AZLIN_CLIENTS: [(&str, ForgeKind, &str); 3] = [
    ("github.com", ForgeKind::Github, ""),
    ("gitlab.com", ForgeKind::Gitlab, ""),
    ("codeberg.org", ForgeKind::Forgejo, ""),
];

/// The client for `host`: the id the workspace settings name for it, else Azlin's own. A setting that
/// cannot be an id is "not set up", never silently another client's sign-in.
#[must_use]
pub fn client_for(host: &str, configured: Option<&str>) -> Setup {
    if configured.is_some_and(|id| !id.trim().is_empty()) {
        return client_setup(configured);
    }
    let own = AZLIN_CLIENTS
        .iter()
        .find(|(h, _, _)| h.eq_ignore_ascii_case(host))
        .map(|(_, _, id)| *id);
    client_setup(own)
}

/// The clients of every host that has one, for [`OAuthRefresher::new`]: Azlin's own and those of the
/// workspace settings (`host`, kind, id), which win.
#[must_use]
pub fn clients_of(configured: &[(String, ForgeKind, String)]) -> BTreeMap<String, HostClient> {
    let mut out = BTreeMap::new();
    let own = AZLIN_CLIENTS.iter().map(|(h, f, id)| ((*h).to_string(), *f, (*id).to_string()));
    for (host, forge, id) in own.chain(configured.iter().cloned()) {
        let host = host.to_ascii_lowercase();
        match client_setup(Some(&id)) {
            Setup::Ready(client_id) => {
                out.insert(host, HostClient { forge, client_id });
            }
            // As in `client_for`: a setting that cannot be an id is no reason to use another client.
            Setup::NotSetUp if !id.trim().is_empty() => {
                out.remove(&host);
            }
            Setup::NotSetUp => {}
        }
    }
    out
}

/// What the config says. An empty or blank id is "not set up".
#[must_use]
pub fn client_setup(configured: Option<&str>) -> Setup {
    match configured.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) if id.len() <= 256 && id.chars().all(|c| c.is_ascii_graphic()) => {
            Setup::Ready(id.to_string())
        }
        _ => Setup::NotSetUp,
    }
}

/// The OAuth endpoints of a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub host: String,
    pub forge: ForgeKind,
    pub authorize: String,
    pub token: String,
    /// Empty where the host has no device flow (Forgejo).
    pub device: String,
    /// GitLab's revoke endpoint; GitHub and Forgejo have none a public client can use.
    pub revoke: Option<String>,
}

/// The endpoints of `host`.
///
/// # Errors
///
/// [`SignInError::Limit`] for a host that is no plausible name or a kind of forge with no OAuth
/// sign-in here.
pub fn endpoints(forge: ForgeKind, host: &str) -> Result<Endpoints, SignInError> {
    if !valid_host(host) {
        return Err(SignInError::Limit(String::from(
            "the host is no plausible name (letters, digits, - and . only)",
        )));
    }
    let base = format!("https://{host}");
    match forge {
        ForgeKind::Github => Ok(Endpoints {
            host: host.to_string(),
            forge,
            authorize: format!("{base}/login/oauth/authorize"),
            token: format!("{base}/login/oauth/access_token"),
            device: format!("{base}/login/device/code"),
            revoke: None,
        }),
        ForgeKind::Gitlab => Ok(Endpoints {
            host: host.to_string(),
            forge,
            authorize: format!("{base}/oauth/authorize"),
            token: format!("{base}/oauth/token"),
            device: format!("{base}/oauth/authorize_device"),
            revoke: Some(format!("{base}/oauth/revoke")),
        }),
        // Forgejo has the browser sign-in with PKCE and no device flow. A person ends a grant on
        // the page of their applications.
        ForgeKind::Forgejo => Ok(Endpoints {
            host: host.to_string(),
            forge,
            authorize: format!("{base}/login/oauth/authorize"),
            token: format!("{base}/login/oauth/access_token"),
            device: String::new(),
            revoke: None,
        }),
        ForgeKind::Bitbucket => Err(SignInError::Limit(String::from(crate::signin::BITBUCKET_CHOICE))),
    }
}

/// The scopes to ask for. GitHub has no read-only scope for private repositories, so `repo`
/// serves reads and writes; `read:org` lists the organisations. GitLab separates them.
#[must_use]
pub fn scopes_for(forge: ForgeKind, write: bool) -> &'static str {
    match (forge, write) {
        (ForgeKind::Github, _) => "repo read:org",
        (ForgeKind::Gitlab, false) => "read_api read_user read_repository",
        (ForgeKind::Gitlab, true) => "api read_user write_repository",
        (ForgeKind::Forgejo, false) => "read:repository read:issue read:user read:organization read:notification",
        (ForgeKind::Forgejo, true) => {
            "write:repository write:issue read:user read:organization write:notification"
        }
        (ForgeKind::Bitbucket, _) => "",
    }
}

/// Which kind of GitHub client the configured id belongs to. An OAuth App asks for scopes at
/// sign-in; a GitHub App has no scopes: what it may do is what its installations were given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClientKind {
    #[default]
    OAuthApp,
    GithubApp,
}

/// The scopes to ask for with a client of `kind`. A GitHub App sends none (an empty text, which
/// [`device_start`] leaves out of the request); every other client asks as [`scopes_for`] says.
#[must_use]
pub fn scopes_for_client(forge: ForgeKind, write: bool, kind: ClientKind) -> &'static str {
    match (forge, kind) {
        (ForgeKind::Github, ClientKind::GithubApp) => "",
        _ => scopes_for(forge, write),
    }
}

/// What a token endpoint handed out. `Debug` hides the tokens.
#[derive(PartialEq, Eq)]
pub struct Tokens {
    pub access: Secret,
    pub refresh: Option<Secret>,
    /// Seconds the access token lives, as the host said; `None` when it said nothing or zero.
    pub expires_in: Option<u64>,
    /// The scopes granted, as the host said.
    pub scopes: Vec<String>,
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tokens")
            .field("access", &"***")
            .field("refresh", &self.refresh.as_ref().map(|_| "***"))
            .field("expires_in", &self.expires_in)
            .field("scopes", &self.scopes)
            .finish()
    }
}

impl Tokens {
    /// The grant to keep in the keyring. A refresh token the host did not repeat is taken from
    /// `previous` (a host that keeps its refresh tokens).
    #[must_use]
    pub fn into_grant(self, now_ms: i64, previous: Option<&Grant>) -> Grant {
        let expires_at = self.expires_in.filter(|s| *s > 0).map(|s| {
            let secs = i64::try_from(s.min(MAX_LIFETIME_SECS)).unwrap_or(0);
            now_ms.saturating_add(secs.saturating_mul(1000))
        });
        Grant {
            kind: GrantKind::Oauth,
            access: self.access,
            refresh: self.refresh.or_else(|| previous.and_then(|p| p.refresh.as_ref().map(Secret::duplicate))),
            expires_at,
        }
    }
}

/// The clock and the waiting of a sign-in. The app's implementation sleeps; a test's records.
pub trait Pacer {
    /// UTC milliseconds now.
    fn now_ms(&self) -> i64;
    /// Waits `secs` seconds. `false`: the person cancelled, stop.
    fn sleep(&self, secs: u64) -> bool;
}

/// The code a person enters at the host.
#[derive(PartialEq, Eq)]
pub struct DeviceCode {
    /// What the person types (`WDJB-MJHT`).
    pub user_code: String,
    /// Where they type it.
    pub verification_uri: String,
    /// The same page with the code filled in, when the host offers it (GitLab).
    pub verification_uri_complete: Option<String>,
    device_code: Secret,
    /// Seconds the code lives, capped at [`MAX_DEVICE_SECS`].
    pub expires_in: u64,
    /// Seconds between polls, within [`MIN_INTERVAL_SECS`] and [`MAX_INTERVAL_SECS`].
    pub interval: u64,
    /// UTC milliseconds the code was made.
    pub started_ms: i64,
    /// What was cut or raised, in words for a diagnostic.
    pub notes: Vec<String>,
}

impl fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCode")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("device_code", &"***")
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish()
    }
}

fn text(json: &serde_json::Value, name: &str) -> Option<String> {
    json.get(name)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(MAX_FIELD_LEN).collect())
}

fn number(json: &serde_json::Value, name: &str) -> Option<u64> {
    json.get(name).and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
    })
}

/// One form POST; the answer's JSON is read whatever the status: GitHub says "pending" with a
/// 200, GitLab with a 400.
fn post_form(
    http: &dyn Transport,
    url: &str,
    form: &[(&str, &str)],
) -> Result<(u16, serde_json::Value), SignInError> {
    if !is_token_endpoint(url) {
        return Err(SignInError::Protocol(String::from(
            "a code or a token may only go to an https address",
        )));
    }
    let body = form
        .iter()
        .map(|(name, value)| format!("{}={}", encode_component(name), encode_component(value)))
        .collect::<Vec<_>>()
        .join("&");
    let call = HttpCall {
        method: Method::Post,
        url: url.to_string(),
        headers: vec![(String::from("Accept"), String::from("application/json"))],
        body: body.into_bytes(),
        content_type: String::from("application/x-www-form-urlencoded"),
        limits: CallLimits::json(),
    };
    // The form holds a code or a refresh token: it goes to this address and to no other.
    let reply = http.send_once(&call).map_err(SignInError::Transport)?;
    if (300..400).contains(&reply.status) {
        let to = reply.header("location").unwrap_or_default();
        let to: String = to.split(['?', '#']).next().unwrap_or_default().chars().filter(|c| !c.is_control()).take(200).collect();
        return Err(SignInError::Protocol(format!("the host sends the sign-in on to another address: {to}")));
    }
    let json = serde_json::from_slice(&reply.body).unwrap_or(serde_json::Value::Null);
    Ok((reply.status, json))
}

fn rejected(status: u16, json: &serde_json::Value) -> SignInError {
    SignInError::Rejected {
        status,
        error: text(json, "error").unwrap_or_default(),
        description: text(json, "error_description")
            .map(|d| d.chars().take(300).collect())
            .unwrap_or_default(),
    }
}

fn clamp_interval(wanted: Option<u64>, notes: &mut Vec<String>) -> u64 {
    let wanted = wanted.unwrap_or(DEFAULT_INTERVAL_SECS);
    if wanted < MIN_INTERVAL_SECS {
        notes.push(format!("the polling interval was raised to {MIN_INTERVAL_SECS} s"));
        MIN_INTERVAL_SECS
    } else if wanted > MAX_INTERVAL_SECS {
        notes.push(format!("the polling interval was cut to {MAX_INTERVAL_SECS} s"));
        MAX_INTERVAL_SECS
    } else {
        wanted
    }
}

/// Asks the host for a code (RFC 8628, section 3.1).
///
/// # Errors
///
/// [`SignInError::DeviceFlowOff`] when the host has no device sign-in (GitHub's
/// `device_flow_disabled`, or a 404 from an instance without it), [`SignInError::Rejected`],
/// [`SignInError::Transport`] and [`SignInError::Protocol`] for an answer that cannot be right.
pub fn device_start(
    http: &dyn Transport,
    ep: &Endpoints,
    client_id: &str,
    scope: &str,
    now_ms: i64,
) -> Result<DeviceCode, SignInError> {
    if ep.device.is_empty() {
        return Err(SignInError::DeviceFlowOff);
    }
    let mut form = vec![("client_id", client_id)];
    if !scope.is_empty() {
        form.push(("scope", scope));
    }
    let (status, json) = post_form(http, &ep.device, &form)?;
    if status == 404 || text(&json, "error").as_deref() == Some("device_flow_disabled") {
        return Err(SignInError::DeviceFlowOff);
    }
    if !(200..300).contains(&status) || json.get("error").is_some() {
        return Err(rejected(status, &json));
    }
    let device_code = text(&json, "device_code")
        .ok_or_else(|| SignInError::Protocol(String::from("the host sent no device code")))?;
    let user_code = text(&json, "user_code")
        .filter(|c| c.len() <= 64)
        .ok_or_else(|| SignInError::Protocol(String::from("the host sent no usable user code")))?;
    let uri = |name: &str| text(&json, name).filter(|u| is_token_endpoint(u));
    let verification_uri = uri("verification_uri")
        .or_else(|| uri("verification_url"))
        .ok_or_else(|| {
            SignInError::Protocol(String::from("the host sent no https page for the code"))
        })?;
    let mut notes = Vec::new();
    let interval = clamp_interval(number(&json, "interval"), &mut notes);
    let mut expires_in = number(&json, "expires_in").unwrap_or(MAX_DEVICE_SECS);
    if expires_in > MAX_DEVICE_SECS {
        notes.push(format!("the code's life was cut to {MAX_DEVICE_SECS} s"));
        expires_in = MAX_DEVICE_SECS;
    }
    if expires_in == 0 {
        return Err(SignInError::Protocol(String::from("the code is already out of date")));
    }
    Ok(DeviceCode {
        user_code,
        verification_uri,
        verification_uri_complete: uri("verification_uri_complete"),
        device_code: Secret::new(device_code),
        expires_in,
        interval,
        started_ms: now_ms,
        notes,
    })
}

/// What one poll found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    /// The person has not entered the code yet.
    Waiting,
    /// Too fast: wait this long between polls from now on.
    SlowDown(u64),
    /// Done.
    Done(Tokens),
}

fn tokens_from(status: u16, json: &serde_json::Value) -> Result<Tokens, SignInError> {
    if json.get("error").is_some() || !(200..300).contains(&status) {
        return Err(rejected(status, json));
    }
    let access = text(json, "access_token")
        .ok_or_else(|| SignInError::Protocol(String::from("the answer has no access token")))?;
    if let Some(kind) = text(json, "token_type").filter(|t| !t.eq_ignore_ascii_case("bearer")) {
        return Err(SignInError::Protocol(format!(
            "the host hands out {kind} tokens, not bearer tokens"
        )));
    }
    let scopes = text(json, "scope")
        .map(|s| {
            s.split([',', ' '])
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .take(64)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(Tokens {
        access: Secret::new(access),
        refresh: text(json, "refresh_token").map(Secret::new),
        expires_in: number(json, "expires_in").filter(|s| *s > 0),
        scopes,
    })
}

/// One poll of the token endpoint (RFC 8628, section 3.4).
///
/// # Errors
///
/// [`SignInError::Denied`], [`SignInError::Expired`], [`SignInError::DeviceFlowOff`],
/// [`SignInError::Rejected`], [`SignInError::Transport`], [`SignInError::Protocol`].
pub fn device_poll(
    http: &dyn Transport,
    ep: &Endpoints,
    client_id: &str,
    device: &DeviceCode,
) -> Result<Poll, SignInError> {
    let (status, json) = device.device_code.with(|device_code| post_form(
        http,
        &ep.token,
        &[
            ("client_id", client_id),
            ("device_code", device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ],
    ))?;
    match text(&json, "error").as_deref() {
        Some("authorization_pending") => Ok(Poll::Waiting),
        Some("slow_down") => Ok(Poll::SlowDown(number(&json, "interval").unwrap_or(0))),
        Some("expired_token") => Err(SignInError::Expired),
        Some("access_denied") => Err(SignInError::Denied),
        Some("device_flow_disabled") => Err(SignInError::DeviceFlowOff),
        _ => tokens_from(status, &json).map(Poll::Done),
    }
}

/// What a waiting sign-in tells its caller, so the dialog can show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Poll number `attempt` is about to go out; the next wait is `interval` seconds.
    Polling { attempt: u32, interval: u64 },
    /// The host said "slower": the interval is now this long.
    SlowedDown { interval: u64 },
}

/// Polls until the person has entered the code (or said no, or the code ran out, or the pacer
/// cancelled). The first poll comes one interval after the start, as RFC 8628 asks.
///
/// # Errors
///
/// [`SignInError::Cancelled`], [`SignInError::Expired`], [`SignInError::Limit`] after
/// [`MAX_POLLS`], and what [`device_poll`] gives. A call that gets no answer is tried again; the
/// [`MAX_TRANSPORT_FAILS`]th in a row ends the sign-in with its error.
pub fn device_wait(
    http: &dyn Transport,
    ep: &Endpoints,
    client_id: &str,
    device: &DeviceCode,
    pacer: &dyn Pacer,
    progress: &mut dyn FnMut(Progress),
) -> Result<Tokens, SignInError> {
    let expires_at = device
        .started_ms
        .saturating_add(i64::try_from(device.expires_in).unwrap_or(0).saturating_mul(1000));
    let mut interval = device.interval.clamp(MIN_INTERVAL_SECS, MAX_INTERVAL_SECS);
    let mut failures = 0u32;
    for attempt in 1..=MAX_POLLS {
        progress(Progress::Polling { attempt, interval });
        if !pacer.sleep(interval) {
            return Err(SignInError::Cancelled);
        }
        if pacer.now_ms() >= expires_at {
            return Err(SignInError::Expired);
        }
        match device_poll(http, ep, client_id, device) {
            Ok(Poll::Waiting) => failures = 0,
            Ok(Poll::SlowDown(host_interval)) => {
                failures = 0;
                // RFC 8628: at least 5 s more, for this and every later request.
                interval = host_interval
                    .max(interval.saturating_add(5))
                    .clamp(MIN_INTERVAL_SECS, MAX_INTERVAL_SECS);
                progress(Progress::SlowedDown { interval });
            }
            Ok(Poll::Done(tokens)) => return Ok(tokens),
            Err(SignInError::Transport(why)) => {
                failures += 1;
                if failures >= MAX_TRANSPORT_FAILS {
                    return Err(SignInError::Transport(why));
                }
            }
            Err(other) => return Err(other),
        }
    }
    Err(SignInError::Limit(format!(
        "the sign-in asked the host {MAX_POLLS} times and stopped"
    )))
}

/// What the browser sign-in needs to remember between the URL and the code: the verifier stays
/// here, the challenge and the state go in the URL.
pub struct Pkce {
    pub verifier: Secret,
    pub challenge: String,
    pub state: String,
}

impl fmt::Debug for Pkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pkce")
            .field("verifier", &"***")
            .field("challenge", &self.challenge)
            .field("state", &self.state)
            .finish()
    }
}

/// A fresh verifier (32 random bytes, 43 characters: RFC 7636's shortest), its S256 challenge,
/// and a state.
///
/// # Errors
///
/// [`SignInError::Random`] when the source fails.
pub fn pkce(rng: &mut dyn Rng) -> Result<Pkce, SignInError> {
    let mut verifier = [0u8; 32];
    let mut state = [0u8; 16];
    rng.fill(&mut verifier).map_err(|_| SignInError::Random)?;
    rng.fill(&mut state).map_err(|_| SignInError::Random)?;
    let verifier = base64url_nopad(&verifier);
    Ok(Pkce {
        challenge: pkce_s256_challenge(&verifier),
        verifier: Secret::new(verifier),
        state: base64url_nopad(&state),
    })
}

/// The address the system browser opens.
///
/// # Errors
///
/// [`SignInError::Protocol`] for a redirect address that is neither https nor this computer.
pub fn authorize_url(
    ep: &Endpoints,
    client_id: &str,
    redirect_uri: &str,
    scope: &str,
    pkce: &Pkce,
) -> Result<String, SignInError> {
    if !is_token_endpoint(redirect_uri) {
        return Err(SignInError::Protocol(String::from(
            "the redirect address must be https or on this computer",
        )));
    }
    Ok(format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        ep.authorize,
        encode_component(client_id),
        encode_component(redirect_uri),
        encode_component(scope),
        encode_component(&pkce.state),
        encode_component(&pkce.challenge),
    ))
}

/// What the browser brought back to the redirect address.
#[derive(Clone, Copy)]
pub struct Returned<'a> {
    pub code: &'a str,
    pub state: &'a str,
}

/// Trades the code of the browser sign-in for tokens. The `state` that came back must be the one of this
/// sign-in: another one means that somebody else started it, and nothing is sent. Only the verifier proves who asks: no
/// client secret is sent.
///
/// # Errors
///
/// [`SignInError::Rejected`] (`invalid_grant`: the code is used or out of date),
/// [`SignInError::Transport`], [`SignInError::Protocol`] (also for a wrong `state`),
/// [`SignInError::Limit`] for a code that is too long to be one.
pub fn exchange_code(
    http: &dyn Transport,
    ep: &Endpoints,
    client_id: &str,
    redirect_uri: &str,
    returned: Returned<'_>,
    pkce: &Pkce,
) -> Result<Tokens, SignInError> {
    let Returned { code, state } = returned;
    if state != pkce.state {
        return Err(SignInError::Protocol(String::from(
            "the browser brought back the answer to another sign-in",
        )));
    }
    if code.is_empty() || code.len() > MAX_FIELD_LEN {
        return Err(SignInError::Limit(String::from(
            "the code the browser brought back cannot be right",
        )));
    }
    let (status, json) = pkce.verifier.with(|verifier| post_form(
        http,
        &ep.token,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
        ],
    ))?;
    tokens_from(status, &json)
}

/// A new access token for `refresh` (and, with GitHub and GitLab, a new refresh token: the old
/// one no longer works).
///
/// # Errors
///
/// As [`exchange_code`]; [`SignInError::needs_new_sign_in`] says the refresh token is gone.
pub fn refresh_tokens(
    http: &dyn Transport,
    ep: &Endpoints,
    client_id: &str,
    refresh: &Secret,
) -> Result<Tokens, SignInError> {
    let (status, json) = refresh.with(|refresh| post_form(
        http,
        &ep.token,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh),
        ],
    ))?;
    tokens_from(status, &json)
}

/// What [`revoke`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Revoked {
    /// The host ended the grant.
    Done,
    /// The host has no way for this client: the person ends it at this page.
    InAccount(String),
    /// The host answered and refused; the sentence says how. The local token is deleted anyway.
    Failed(String),
}

/// Ends the grant the token belongs to, where a client without a secret can.
///
/// GitHub: `DELETE /applications/{client_id}/token` needs the app's secret, which a device-flow
/// client does not have, so the answer is the page of the app in the person's settings. GitLab:
/// `POST /oauth/revoke` with the client id and the token. Whether a public client is accepted is
/// NOT VERIFIED; the answer is reported either way.
pub fn revoke(http: &dyn Transport, ep: &Endpoints, client_id: &str, token: &Secret) -> Revoked {
    let Some(url) = ep.revoke.as_deref() else {
        return Revoked::InAccount(match ep.forge {
            ForgeKind::Forgejo => format!("https://{}/user/settings/applications", ep.host),
            _ => format!(
                "https://{}/settings/connections/applications/{}",
                ep.host,
                encode_component(client_id)
            ),
        });
    };
    match token.with(|token| post_form(http, url, &[("client_id", client_id), ("token", token)])) {
        Ok((status, _)) if (200..300).contains(&status) => Revoked::Done,
        Ok((status, json)) => Revoked::Failed(format!(
            "the host answered HTTP {status}{}",
            text(&json, "error").map(|e| format!(" ({e})")).unwrap_or_default()
        )),
        Err(error) => Revoked::Failed(error.to_string()),
    }
}

/// One host's client: which kind of forge it is and the client id the config names for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostClient {
    pub forge: ForgeKind,
    pub client_id: String,
}

/// Renews OAuth grants. One per app; it knows the clients of every host that has one. A pasted
/// token has no refresh token and never reaches it.
pub struct OAuthRefresher {
    http: Arc<dyn Transport>,
    clients: BTreeMap<String, HostClient>,
    now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl OAuthRefresher {
    /// A refresher over `http` for the hosts in `clients` (keys are lower-case hosts).
    #[must_use]
    pub fn new(
        http: Arc<dyn Transport>,
        clients: BTreeMap<String, HostClient>,
        now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Self {
        OAuthRefresher {
            http,
            clients,
            now_ms,
        }
    }
}

impl fmt::Debug for OAuthRefresher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthRefresher")
            .field("hosts", &self.clients.keys().collect::<Vec<_>>())
            .finish()
    }
}

fn forge_error(error: SignInError) -> ForgeError {
    if error.needs_new_sign_in() {
        ForgeError::Unauthorized
    } else {
        match error {
            SignInError::Transport(why) => ForgeError::Transport(why),
            other => ForgeError::Status {
                status: 0,
                message: other.to_string(),
            },
        }
    }
}

impl Refresher for OAuthRefresher {
    fn refresh(&self, _grant: &Grant) -> Result<Grant, ForgeError> {
        Err(ForgeError::Limit(String::from(
            "a refresh needs to know the account's host",
        )))
    }

    fn refresh_account(&self, id: &AccountId, grant: &Grant) -> Result<Grant, ForgeError> {
        let refresh = grant.refresh.as_ref().ok_or(ForgeError::Unauthorized)?;
        // The id is `host:login`; a host may carry a port, a login never has a colon.
        let host = id
            .as_str()
            .rsplit_once(':')
            .map_or(id.as_str(), |(host, _)| host);
        let client = self.clients.get(host).ok_or(ForgeError::Unauthorized)?;
        let ep = endpoints(client.forge, host).map_err(forge_error)?;
        let tokens = refresh_tokens(self.http.as_ref(), &ep, &client.client_id, refresh)
            .map_err(forge_error)?;
        Ok(tokens.into_grant((self.now_ms)(), Some(grant)))
    }
}

#[cfg(test)]
#[path = "oauth_test.rs"]
mod oauth_test;

#[cfg(test)]
#[path = "oauth_host_test.rs"]
mod oauth_host_test;
