//! The providers' APIs from `ctl` (§7.9, §7.12, D31): the environment's server providers, the DNS
//! provider of the failover domain, and Cloudflare, the platform the S3 names live on (its load
//! balancer and the main zone). A provider is configuration ([`configured`]): a name the operator
//! picks, a provider type ([`schema`]) and that type's fields; a type with an API has an adapter
//! ([`adapters`], the only modules that name a provider). Every call goes through a `Transport`:
//! the live API (never in tests), a `--dry-run` that prints what would be sent, or recorded
//! fixtures (`iso/fixtures/<type id>/<METHOD> <path>.json`) that the tests replay. Anything that
//! costs money or deletes something asks for confirmation (`--yes` only against test accounts).

pub mod adapter;
pub mod adapters;
pub mod configured;
pub mod schema;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use azlin_proto::control::{Block, Node};
use azlin_proto::outcome::{Classified, Failure};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub use adapter::{Adapter, Product, RentedServer, ServerKind};
pub use configured::{Configured, ProviderConfig};
pub use schema::{Capability, Pager};

use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::env::Env;
use super::out::{self, Action, Progress};
use super::secrets;
use super::signed::Signed;

/// A credential a call sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    /// A provider's field that is no secret (a user name in ctl.toml): its value, none when unset.
    Field {
        provider: String,
        field: String,
        value: Option<String>,
    },
    /// A secret of the secrets repo, `<env>/<file>.<key>`, read only when a call goes out.
    Secret { file: String, key: String },
}

/// How a call authenticates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    #[cfg_attr(not(test), allow(dead_code))]
    None,
    /// HTTP basic.
    Basic {
        user: Credential,
        password: Credential,
    },
    /// `Authorization: Bearer <token>`.
    Bearer(Credential),
    /// The token in a header of its own.
    Header { name: String, token: Credential },
}

/// Where an API's calls go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// The recorded answers' folder (`iso/fixtures/<dir>/`) and the stand-in server's prefix: a
    /// provider type's id (or a second API of the type), or the platform's name.
    pub dir: String,
    /// The live API's base URL.
    pub base: String,
    pub auth: Auth,
    /// Bodies go as a form, lists as `key[]=v` (else as JSON).
    pub form: bool,
}

impl Endpoint {
    pub fn new(dir: &str, base: &str, auth: Auth) -> Endpoint {
        Endpoint {
            dir: dir.to_string(),
            base: base.to_string(),
            auth,
            form: false,
        }
    }

    /// Bodies go as a form.
    pub fn with_form(mut self) -> Endpoint {
        self.form = true;
        self
    }
}

/// The platform's API (Cloudflare: the load balancer, the main zone, the Workers), its token from
/// the secrets repo (`<env>/cloudflare.token`).
pub fn cloudflare() -> Endpoint {
    Endpoint::new(
        "cloudflare",
        "https://api.cloudflare.com/client/v4",
        Auth::Bearer(Credential::Secret {
            file: "cloudflare".into(),
            key: "token".into(),
        }),
    )
}

/// One call, as the tests look at it.
#[derive(Debug, Clone)]
pub struct Call {
    /// The endpoint's folder ([`Endpoint::dir`]).
    pub dir: String,
    pub method: String,
    pub path: String,
    pub body: Option<Value>,
}

pub enum Transport {
    /// The real APIs, with credentials from ctl.toml and the secrets repo. Never used by tests.
    Live { http: reqwest::Client },
    /// A stand-in server for every API (`AZLIN_PROVIDER_API=<base>`, a local mock): each call
    /// goes to `<base>/<endpoint folder><path>` (the fixtures' folder names), with the
    /// environment's credentials when it has them. Never the real APIs.
    Mock { base: String, http: reqwest::Client },
    /// Prints every call and answers with the fixture when one exists, else an empty object.
    DryRun,
    /// Recorded answers from `iso/fixtures/`; the calls are kept for assertions.
    Fixtures { dir: PathBuf },
}

/// The transport [`Api::new`] picks.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pick {
    Fixtures(PathBuf),
    Mock(String),
    DryRun,
    Live,
}

/// The transport from `AZLIN_PROVIDER_FIXTURES` (`fixtures`), `AZLIN_PROVIDER_API` (`mock`),
/// `--dry-run` and the environment. Live calls its providers (a plan sends nothing), never a
/// stand-in or recordings, whatever the shell holds (K10-2).
fn pick_transport(fixtures: Option<String>, mock: Option<String>, dry_run: bool, env: Env) -> Pick {
    if env.is_live() {
        return if dry_run { Pick::DryRun } else { Pick::Live };
    }
    let dev = env.is_dev();
    let mock = mock
        .map(|m| m.trim().trim_end_matches('/').to_string())
        .filter(|m| !m.is_empty());
    match (fixtures, mock) {
        (Some(dir), _) => Pick::Fixtures(PathBuf::from(dir)),
        _ if dry_run => Pick::DryRun,
        (None, Some(base)) => Pick::Mock(base),
        (None, None) if dev => Pick::DryRun,
        (None, None) => Pick::Live,
    }
}

fn transport_of(pick: Pick) -> Transport {
    match pick {
        Pick::Fixtures(dir) => Transport::Fixtures { dir },
        Pick::Mock(base) => Transport::Mock {
            base,
            http: super::testing::http_client(),
        },
        Pick::DryRun => Transport::DryRun,
        Pick::Live => Transport::Live {
            http: super::testing::http_client(),
        },
    }
}

/// What a call sends as its body.
enum Payload {
    None,
    Json(Value),
    /// Bytes as they are, with their content type: the Worker upload's multipart form.
    Raw {
        content_type: String,
        bytes: Vec<u8>,
    },
}

impl Payload {
    /// The JSON body, when it is one.
    fn json(&self) -> Option<&Value> {
        match self {
            Payload::Json(v) => Some(v),
            _ => None,
        }
    }

    /// What a dry run says of it after the path.
    fn said(&self) -> String {
        match self {
            Payload::None => String::new(),
            Payload::Json(b) => format!(" {b}"),
            Payload::Raw {
                content_type,
                bytes,
            } => format!(" ({} bytes, {content_type})", bytes.len()),
        }
    }
}

/// Whether the stand-in server at `base` runs on this computer: `localhost` or a loopback address.
pub(crate) fn loopback_base(base: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// `base`, named by the variable `var`, as a stand-in that may be sent the environment's
/// credentials (`what`: "provider credentials", "Turso token"); `example` is an address that is
/// accepted. The one rule of every stand-in that gets a credential of the environment: the
/// provider API (C2-11) and the control database (X-DELTA-OPS-CMD-26).
///
/// # Errors
/// It is not on this computer (`usage`); nothing was sent.
pub(crate) fn stand_in_here(
    var: &str,
    what: &str,
    example: &str,
    base: &str,
) -> anyhow::Result<()> {
    if loopback_base(base) {
        return Ok(());
    }
    Err(out::err(
        out::USAGE,
        format!(
            "{var} {base}: a stand-in server gets the environment's {what}, so it must be on this computer ({example}); nothing was sent"
        ),
    ))
}

/// Where a call goes: the stand-in server's `<base>/<endpoint folder><path>` when one is named
/// (`mock`), else the API itself.
pub(crate) fn call_url(ep: &Endpoint, mock: Option<&str>, path: &str) -> String {
    match mock {
        Some(base) => format!("{}/{}{path}", base.trim_end_matches('/'), ep.dir),
        None => format!("{}{path}", ep.base),
    }
}

pub struct Api {
    pub transport: Transport,
    /// A dry run reads: its GET calls go here (the live API, or the stand-in server) when set;
    /// its writes are only listed. `None`: the fixtures answer (the dev environment, the tests).
    pub reads: Option<Transport>,
    pub cfg: CtlConfig,
    pub env: String,
    pub calls: Mutex<Vec<Call>>,
    /// The changes (every call but a GET) a provider accepted, in order: what a run that stops
    /// halfway has done ([`Api::halfway`]).
    pub applied: Mutex<Vec<String>>,
}

/// Where a dry run's GET calls go: the stand-in server when one is named, else the live API outside
/// the dev environment, else nowhere (the fixtures answer).
fn read_through(mock: Option<String>, env: Env) -> Option<Pick> {
    if env.is_live() {
        return Some(Pick::Live);
    }
    let dev = env.is_dev();
    let mock = mock
        .map(|m| m.trim().trim_end_matches('/').to_string())
        .filter(|m| !m.is_empty());
    match mock {
        Some(base) => Some(Pick::Mock(base)),
        None if dev => None,
        None => Some(Pick::Live),
    }
}

/// The credentials a call sends, read. The password and the tokens are [`Secret`]s: `Debug`
/// shows none of them (ARCH27 RF10).
///
/// [`Secret`]: azlin_proto::Secret
#[derive(Debug, Default)]
struct Creds {
    basic: Option<(String, azlin_proto::Secret<String>)>,
    bearer: Option<azlin_proto::Secret<String>>,
    header: Option<(String, azlin_proto::Secret<String>)>,
}

impl Api {
    pub fn new(cfg: CtlConfig, env: String, dry_run: bool) -> Api {
        // live never sends its credentials to a stand-in from the shell (K10-2)
        let kind = Env::of(&env);
        let fixtures = super::env::var(kind, "AZLIN_PROVIDER_FIXTURES");
        let mock = super::env::var(kind, "AZLIN_PROVIDER_API");
        let pick = pick_transport(fixtures, mock.clone(), dry_run, kind);
        let reads = if pick == Pick::DryRun && dry_run {
            read_through(mock, kind).map(transport_of)
        } else {
            None
        };
        Api {
            transport: transport_of(pick),
            reads,
            cfg,
            env,
            calls: Mutex::new(Vec::new()),
            applied: Mutex::new(Vec::new()),
        }
    }

    pub fn fixtures_dir(&self) -> PathBuf {
        match &self.transport {
            Transport::Fixtures { dir } => dir.clone(),
            _ => super::build::iso_dir()
                .map(|i| i.join("fixtures"))
                .unwrap_or_else(|_| PathBuf::from("fixtures")),
        }
    }

    fn fixture(&self, ep: &Endpoint, method: &str, path: &str) -> Option<Value> {
        let name = format!(
            "{method} {}.json",
            path.trim_start_matches('/').replace(['/', '?'], "_")
        );
        let f = self.fixtures_dir().join(&ep.dir).join(name);
        std::fs::read(&f)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
    }

    /// The value of `c`, or why there is none.
    fn credential(&self, c: &Credential) -> anyhow::Result<String> {
        match c {
            Credential::Field {
                provider,
                field,
                value,
            } => value
                .clone()
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| {
                    out::err(
                        out::NOT_CONFIGURED,
                        format!(
                            "provider {provider}: no {field} (`azctl providers set {provider} --set {field}=<value>`)"
                        ),
                    )
                }),
            Credential::Secret { file, key } => {
                secrets::provider(&self.cfg, &self.env, file, key)
                    .filter(|v| !v.trim().is_empty())
                    .ok_or_else(|| missing(&self.env, file, key))
            }
        }
    }

    fn auth(&self, ep: &Endpoint) -> anyhow::Result<Creds> {
        let mut c = Creds::default();
        match &ep.auth {
            Auth::None => {}
            Auth::Basic { user, password } => {
                c.basic = Some((self.credential(user)?, self.credential(password)?.into()));
            }
            Auth::Bearer(t) => c.bearer = Some(self.credential(t)?.into()),
            Auth::Header { name, token } => {
                c.header = Some((name.clone(), self.credential(token)?.into()));
            }
        }
        Ok(c)
    }

    /// The credentials a call to `mock` (the stand-in's base; none: the API itself) carries. The
    /// API needs them. A stand-in gets the environment's when it has them, and only when it runs
    /// on this computer: one elsewhere would be sent the real tokens of a trial environment, which
    /// holds real servers, and the run would succeed against it (REVIEW28 C2-11).
    ///
    /// # Errors
    /// A credential the API needs and the secrets store lacks; a stand-in that is not on this
    /// computer (`usage`).
    fn creds_for(&self, ep: &Endpoint, mock: Option<&str>) -> anyhow::Result<Creds> {
        match mock {
            Some(base) => {
                stand_in_here(
                    "AZLIN_PROVIDER_API",
                    "provider credentials",
                    "http://127.0.0.1:<port>",
                    base,
                )?;
                Ok(self.auth(ep).unwrap_or_default())
            }
            None => self.auth(ep),
        }
    }

    pub async fn call(
        &self,
        ep: &Endpoint,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> anyhow::Result<Value> {
        self.call_with(ep, method, path, body.map_or(Payload::None, Payload::Json))
            .await
    }

    /// [`Api::call`] with a body that is not JSON: `body` as it is, of `content_type` (the
    /// Worker upload's multipart form). The transport decides as it does for every call - the
    /// recordings, a dry run, the stand-in server or the API itself - so a body never goes to the
    /// API a run was told to keep away from (REVIEW28 C2-11).
    pub async fn call_raw(
        &self,
        ep: &Endpoint,
        method: &str,
        path: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> anyhow::Result<Value> {
        let content_type = content_type.to_string();
        self.call_with(
            ep,
            method,
            path,
            Payload::Raw {
                content_type,
                bytes: body,
            },
        )
        .await
    }

    async fn call_with(
        &self,
        ep: &Endpoint,
        method: &str,
        path: &str,
        payload: Payload,
    ) -> anyhow::Result<Value> {
        let described = describe(ep, method, path, payload.json());
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(Call {
                dir: ep.dir.clone(),
                method: method.into(),
                path: path.into(),
                body: payload.json().cloned(),
            });
        }
        let r = self.dispatch(ep, method, path, payload).await;
        if r.is_ok() && method != "GET" && !matches!(self.transport, Transport::DryRun) {
            if let Ok(mut applied) = self.applied.lock() {
                applied.push(described);
            }
        }
        r
    }

    /// The changes the providers accepted so far.
    pub fn applied(&self) -> Vec<String> {
        self.applied.lock().map(|a| a.clone()).unwrap_or_default()
    }

    /// `e` as the error of a run that stopped after the changes in [`Api::applied`] (the bare
    /// error when none was made); `next` finishes it (a sync run again picks up where it was).
    pub fn halfway(&self, e: anyhow::Error, next: &str) -> anyhow::Error {
        let mut p = Progress::new();
        for change in self.applied() {
            p.did(change);
        }
        p.next(next);
        p.fail(e)
    }

    async fn dispatch(
        &self,
        ep: &Endpoint,
        method: &str,
        path: &str,
        payload: Payload,
    ) -> anyhow::Result<Value> {
        match &self.transport {
            Transport::DryRun => {
                if method == "GET" {
                    if let Some(reads) = &self.reads {
                        return self.send(reads, ep, method, path, payload).await;
                    }
                }
                say!("[dry-run] {method} {}{path}{}", ep.base, payload.said());
                Ok(self.fixture(ep, method, path).unwrap_or_else(|| json!({})))
            }
            Transport::Fixtures { .. } => self.fixture(ep, method, path).ok_or_else(|| {
                anyhow::anyhow!(
                    "no fixture for {method} {path} under {}",
                    self.fixtures_dir().join(&ep.dir).display()
                )
            }),
            live_or_mock => self.send(live_or_mock, ep, method, path, payload).await,
        }
    }

    /// One call over the live API or the stand-in server. GET / PUT / DELETE are tried three
    /// times on a dropped connection, a 429 or a 5xx ([`retryable`], [`retry_wait`]); a POST
    /// once (an order or a create may have been done).
    async fn send(
        &self,
        transport: &Transport,
        ep: &Endpoint,
        method: &str,
        path: &str,
        payload: Payload,
    ) -> anyhow::Result<Value> {
        let (http, mock) = match transport {
            Transport::Live { http } => (http, None),
            Transport::Mock { base, http } => (http, Some(base.as_str())),
            _ => anyhow::bail!("{method} {path}: not a sending transport"),
        };
        let creds = self.creds_for(ep, mock)?;
        let url = call_url(ep, mock, path);
        let verb = reqwest::Method::from_bytes(method.as_bytes())?;
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            let mut req = http.request(verb.clone(), &url);
            if let Some((u, pw)) = &creds.basic {
                req = req.basic_auth(u, Some(pw.expose()));
            }
            if let Some(t) = &creds.bearer {
                req = req.bearer_auth(t.expose());
            }
            if let Some((name, t)) = &creds.header {
                req = req.header(name.as_str(), t.expose().as_str());
            }
            match &payload {
                Payload::None => {}
                Payload::Json(b) => {
                    req = if ep.form {
                        req.form(&flatten_form(b))
                    } else {
                        req.json(b)
                    };
                }
                Payload::Raw {
                    content_type,
                    bytes,
                } => {
                    req = req
                        .header("content-type", content_type.as_str())
                        .body(bytes.clone());
                }
            }
            let r = match req.send().await {
                Ok(r) => r,
                Err(e) if retryable(method, None) && attempt < RETRY_TRIES => {
                    say!("{method} {path}: {e}; trying again");
                    tokio::time::sleep(retry_wait(attempt, None)).await;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let st = r.status();
            let retry_after = r
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .map(String::from);
            let v = body_value(
                &azinit::util::http::bytes_capped(r, azinit::util::http::ANSWER_MAX).await?,
            );
            if Answered(st.as_u16()).failure() == Failure::Denied {
                return Err(out::err(out::DENIED, format!("{method} {path}: {st} {v}")));
            }
            if st.is_success() {
                return Ok(v);
            }
            // a DELETE tried again after a dropped connection or a 5xx may have taken effect the
            // first time: the retry's "not there" is the record gone, not a failure (REVIEW28 C2-10)
            if method == "DELETE" && attempt > 1 && Answered(st.as_u16()).gone() {
                return Ok(v);
            }
            if retryable(method, Some(st.as_u16())) && attempt < RETRY_TRIES {
                say!("{method} {path}: {st}; trying again");
                tokio::time::sleep(retry_wait(attempt, retry_after.as_deref())).await;
                continue;
            }
            return Err(StatusError {
                status: st.as_u16(),
                said: format!("{method} {path}: {st} {v}"),
            }
            .into());
        }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().map(|c| c.clone()).unwrap_or_default()
    }

    /// Every item of the list `path` answers, page by page (RF30 4b, class N): the items under
    /// `key` of each page's answer, in order, until `pager` says the last page was read. The first
    /// page is `path` as given (a `per_page` the API takes belongs in it, so every page is the same
    /// size); the later ones end in `page=N`. A list is never cut short: an answer that holds no
    /// list under `key`, a page that is not the one asked for, a page the next call fails on and a
    /// list of more than [`LIST_PAGES_MAX`] pages are errors, not a shorter list.
    pub async fn list(
        &self,
        ep: &Endpoint,
        path: &str,
        key: &str,
        pager: Pager,
    ) -> anyhow::Result<Vec<Value>> {
        let mut items = Vec::new();
        let mut page = 1u32;
        loop {
            let at = page_path(path, page);
            let answer = self.call(ep, "GET", &at, None).await?;
            let here = self.items_of(&answer, key, &at)?;
            let held = here.len();
            items.extend(here);
            match pager
                .next(&answer, page)
                .map_err(|why| anyhow::anyhow!("GET {path}: {why}"))?
            {
                // the last page, as far as the answer says: an answer that carries no pagination
                // says nothing, and a page of the size asked for may be followed by another - the
                // list is not taken for the whole (X-DELTA-OPS-CMD-24)
                None if !pager.names_pages(&answer)
                    && per_page_of(path).is_some_and(|per| held >= per) =>
                {
                    anyhow::bail!(
                        "GET {at}: the page holds {held} items, a full page, and the answer carries no pagination: the list may go on, so it is not taken for the whole"
                    )
                }
                None => return Ok(items),
                Some(n) if n <= LIST_PAGES_MAX => page = n,
                Some(_) => anyhow::bail!(
                    "GET {path} lists more than {LIST_PAGES_MAX} pages: read it in the provider's own console"
                ),
            }
        }
    }

    /// The list `answer` holds under `key`. Only a plan that has nothing to read (a dry run in the
    /// dev environment answers `{}` where no recording exists) reads a missing list as an empty
    /// one; from any other transport it is an error.
    fn items_of(&self, answer: &Value, key: &str, at: &str) -> anyhow::Result<Vec<Value>> {
        if let Some(Value::Array(items)) = answer.get(key) {
            return Ok(items.clone());
        }
        let nothing = answer.is_null() || answer.as_object().is_some_and(|o| o.is_empty());
        if nothing && matches!(self.transport, Transport::DryRun) && self.reads.is_none() {
            return Ok(Vec::new());
        }
        anyhow::bail!("GET {at}: the answer holds no list `{key}`")
    }
}

/// The most pages [`Api::list`] reads: a list of more pages is an error, never a shorter list.
pub const LIST_PAGES_MAX: u32 = 100;

/// The `per_page` a list path asks for, when it names one.
fn per_page_of(path: &str) -> Option<usize> {
    path.split(['?', '&'])
        .find_map(|kv| kv.strip_prefix("per_page="))
        .and_then(|v| v.parse().ok())
}

/// The path of page `page` of the list `path`: the first as it is, the later ones with `page=N`.
pub(crate) fn page_path(path: &str, page: u32) -> String {
    if page <= 1 {
        return path.to_string();
    }
    let sep = if path.contains('?') { '&' } else { '?' };
    format!("{path}{sep}page={page}")
}

/// Every item of a list of the platform's API (Cloudflare answers `result`, and `result_info`
/// for its pages): the account's pools, monitors and load balancers, a zone's DNS records. A list
/// read once and taken for the whole was how a record on page 2 looked missing and was made again
/// (REVIEW28 X-AR4-19; WO-10).
pub async fn cf_list(api: &Api, path: &str) -> anyhow::Result<Vec<Value>> {
    api.list(&cloudflare(), path, "result", Pager::ResultInfo)
        .await
}

/// How many tries a retryable provider call gets.
const RETRY_TRIES: u32 = 3;

/// A provider's answer that was not a success: its status, and the sentence an operator reads
/// (`GET /servers: 500 ...`). It is the error of a call the provider answered, so a caller that must
/// tell "surely not done" from "may have been done" asks [`Classified::failure`] of it
/// (REVIEW28 C2-10) instead of searching the sentence.
#[derive(Debug)]
pub struct StatusError {
    pub status: u16,
    said: String,
}

impl std::fmt::Display for StatusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.said)
    }
}

impl std::error::Error for StatusError {}

impl Classified for StatusError {
    fn failure(&self) -> Failure {
        Answered(self.status).failure()
    }
}

/// A provider's answer by its status, sorted once (RF13; REVIEW28 X-AR3-NA4): the retry rule and
/// the "credentials refused" error both ask here, where each kept a list of status numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answered(pub u16);

impl Answered {
    /// The thing is not there (404, 410). For a DELETE that was tried again it means the first
    /// try took effect.
    #[must_use]
    pub fn gone(self) -> bool {
        matches!(self.0, 404 | 410)
    }
}

impl Classified for Answered {
    fn failure(&self) -> Failure {
        match self.0 {
            // the token or the account is refused: a person acts
            401 | 403 => Failure::Denied,
            // not now: rate limited, or asked too early
            408 | 425 | 429 => Failure::Busy,
            // the provider's side, and it may have done it
            500.. => Failure::NoAnswer,
            // the rest of the 4xx (and anything below 400, which a caller does not ask about):
            // the provider judged the request
            _ => Failure::Rejected,
        }
    }
}

/// Whether a provider call that failed (`status`: its answer; `None`: no answer) is tried again:
/// only an idempotent one (GET, PUT, DELETE, HEAD), and only when the failure may pass (no
/// answer, busy, a 5xx).
pub fn retryable(method: &str, status: Option<u16>) -> bool {
    let idempotent = matches!(method, "GET" | "PUT" | "DELETE" | "HEAD");
    idempotent
        && status.is_none_or(|s| matches!(Answered(s).failure(), Failure::Busy | Failure::NoAnswer))
}

/// The wait before retry `attempt` (1 = the first retry): the provider's `Retry-After` seconds
/// (at most 30), else 1 s doubling ([`azlin_proto::retry::Backoff`]).
pub fn retry_wait(attempt: u32, retry_after: Option<&str>) -> std::time::Duration {
    use std::time::Duration;
    const MAX: Duration = Duration::from_secs(30);
    if let Some(secs) = retry_after.and_then(|r| r.trim().parse::<u64>().ok()) {
        return Duration::from_secs(secs).min(MAX);
    }
    let b = azlin_proto::retry::Backoff::doubling(Duration::from_secs(1), MAX, u32::MAX);
    b.after_failures(attempt.saturating_sub(1))
}

/// A provider's answer body: nothing is `null`, JSON is the value, anything else its text (never
/// dropped: an error names it).
pub fn body_value(bytes: &[u8]) -> Value {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Value::Null;
    }
    serde_json::from_slice(bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(bytes).into_owned()))
}

/// Under `--json` nobody answers: a provider sync that asks midway (before each delete) runs only
/// as a plan or with `--yes`.
pub fn needs_plan_or_yes(json: bool, dry_run: bool, yes: bool) -> bool {
    json && !dry_run && !yes
}

/// A change as the record of a stopped run lists it: `POST cloudflare /zones/z/dns_records (A
/// n5.s3.example 203.0.113.5)`.
fn describe(ep: &Endpoint, method: &str, path: &str, body: Option<&Value>) -> String {
    let fields: Vec<String> = ["type", "name", "content", "value"]
        .iter()
        .filter_map(|k| body.and_then(|b| b[*k].as_str()).map(String::from))
        .collect();
    if fields.is_empty() {
        format!("{method} {} {path}", ep.dir)
    } else {
        format!("{method} {} {path} ({})", ep.dir, fields.join(" "))
    }
}

impl Api {
    /// A read-only `GET` that reports what came back instead of failing on it (`dns check`): the
    /// status (none: no answer, or no credential to send), the body and the error. A fixture
    /// answers 200 when it exists; a dry run reads through like [`Api::call`].
    pub async fn probe(&self, ep: &Endpoint, path: &str) -> Probe {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Call {
                dir: ep.dir.clone(),
                method: "GET".into(),
                path: path.into(),
                body: None,
            });
        let transport = match (&self.transport, &self.reads) {
            (Transport::DryRun, Some(reads)) => reads,
            (t, _) => t,
        };
        match transport {
            Transport::DryRun | Transport::Fixtures { .. } => match self.fixture(ep, "GET", path) {
                Some(body) => Probe {
                    status: Some(200),
                    body,
                    error: None,
                },
                None => Probe {
                    status: None,
                    body: Value::Null,
                    error: Some(format!("no fixture for GET {path}")),
                },
            },
            Transport::Live { http } | Transport::Mock { http, .. } => {
                let mock = match transport {
                    Transport::Mock { base, .. } => Some(base.as_str()),
                    _ => None,
                };
                let creds = match self.creds_for(ep, mock) {
                    Ok(creds) => creds,
                    Err(e) => {
                        return Probe {
                            status: None,
                            body: Value::Null,
                            error: Some(format!("{e:#}")),
                        }
                    }
                };
                // a probe answers within 15 s whatever the client's own timeout is
                let mut req = http
                    .get(call_url(ep, mock, path))
                    .timeout(std::time::Duration::from_secs(15));
                if let Some((u, pw)) = &creds.basic {
                    req = req.basic_auth(u, Some(pw.expose()));
                }
                if let Some(t) = &creds.bearer {
                    req = req.bearer_auth(t.expose());
                }
                if let Some((name, t)) = &creds.header {
                    req = req.header(name.as_str(), t.expose().as_str());
                }
                match req.send().await {
                    Ok(r) => {
                        let status = r.status().as_u16();
                        let body: Value =
                            azinit::util::http::json_capped(r, azinit::util::http::ANSWER_MAX)
                                .await
                                .unwrap_or(Value::Null);
                        Probe {
                            status: Some(status),
                            body,
                            error: None,
                        }
                    }
                    Err(e) => Probe {
                        status: None,
                        body: Value::Null,
                        error: Some(e.to_string()),
                    },
                }
            }
        }
    }
}

/// What a [`Api::probe`] got back.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    /// The HTTP status (none: no answer, or no credential to send).
    pub status: Option<u16>,
    /// The answer's JSON (null when it was none).
    pub body: Value,
    /// Why there was no answer.
    pub error: Option<String>,
}

/// A credential the secrets repo lacks: a provider's secret names the command that stores it.
fn missing(env: &str, file: &str, key: &str) -> anyhow::Error {
    let how = match file.strip_prefix("provider-") {
        Some(name) => format!("`azctl providers set {name} --set {key}=-` reads it from stdin"),
        None => format!("`azctl secrets set {env}/{file}.{key} <value>`"),
    };
    out::err(
        out::NOT_CONFIGURED,
        format!("no {env}/{file}.{key} in the secrets repo ({how})"),
    )
}

/// A form body: lists become `key[]=v`.
pub fn flatten_form(v: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(o) = v.as_object() {
        for (k, v) in o {
            match v {
                Value::Array(a) => out.extend(a.iter().map(|x| {
                    (
                        format!("{k}[]"),
                        x.as_str()
                            .map(String::from)
                            .unwrap_or_else(|| x.to_string()),
                    )
                })),
                Value::String(s) => out.push((k.clone(), s.clone())),
                other => out.push((k.clone(), other.to_string())),
            }
        }
    }
    out
}

// ---- servers: what every server provider lists, orders, rescues ----------------------------------

/// The adapter of `p`, or why it has none (a type without an API).
pub fn adapter_of(p: &Configured) -> anyhow::Result<&'static dyn Adapter> {
    p.adapter().ok_or_else(|| {
        out::err(
            out::REFUSED,
            format!(
                "provider {} is of type {}, which has no API azctl calls",
                p.name, p.kind.id
            ),
        )
    })
}

/// A server provider's servers, or why they could not be read.
pub type Listed = (Configured, Result<Vec<RentedServer>, String>);

/// Every server provider of the environment with its servers, or why it did not answer.
pub async fn servers_by_provider(api: &Api) -> Vec<Listed> {
    let mut out = Vec::new();
    for p in configured::able(&api.cfg, &api.env, Capability::Servers) {
        let r = match p.adapter() {
            Some(a) => a.servers(api, &p).await.map_err(|e| format!("{e:#}")),
            None => Err(format!("provider {} has no API azctl calls", p.name)),
        };
        out.push((p, r));
    }
    out
}

/// The server with the public IPv4 `ip` among `all`, with its provider.
pub fn server_at<'a>(all: &'a [Listed], ip: &str) -> Option<(&'a Configured, &'a RentedServer)> {
    if ip.is_empty() {
        return None;
    }
    all.iter()
        .find_map(|(p, r)| r.as_ref().ok()?.iter().find(|s| s.ip == ip).map(|s| (p, s)))
}

/// Where an order of `product` goes: the first wanted location as the product spells it, else the
/// product's first location.
fn order_location(product: &Product, locations: &[String]) -> String {
    match locations.first() {
        Some(w) => product
            .locations
            .iter()
            .find(|x| x.eq_ignore_ascii_case(w))
            .cloned()
            .unwrap_or_else(|| w.clone()),
        None => product.locations.first().cloned().unwrap_or_default(),
    }
}

/// `count` times the first of `prices`, two decimals.
pub fn total_of(prices: &[String], count: u32) -> Option<String> {
    let p: f64 = prices.first()?.parse().ok()?;
    Some(format!("{:.2}", p * count as f64))
}

fn product_row(p: &Product) -> Value {
    json!({
        "id": p.id,
        "name": p.name,
        "price_monthly_net": p.price_monthly_net,
        "price_setup_net": p.price_setup_net,
        "locations": p.locations,
    })
}

/// `block order` as an action: the matching products of provider `p` with their prices, the
/// product and location the order takes, what it costs a month. Reads only (`dry_run`: the plan).
pub async fn block_order_plan(
    api: &Api,
    p: &Configured,
    server_type: &str,
    locations: &[String],
    count: u32,
    uplink_10g: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let matching = adapter_of(p)?
        .products(api, p, server_type, locations)
        .await?;
    let Some(product) = matching.first() else {
        return Err(out::err(
            out::NOT_FOUND,
            format!(
                "provider {} sells no product matching {server_type} in {locations:?}",
                p.name
            ),
        ));
    };
    let location = order_location(product, locations);
    let monthly = product.price_monthly_net.clone();
    let total = monthly
        .as_ref()
        .and_then(|m| total_of(std::slice::from_ref(m), count));
    let mut a = Action::new(
        "block order",
        dry_run,
        format!(
            "Order {count} x {} in {location}{} at {}{}",
            product.name,
            if uplink_10g {
                " with the 10G uplink"
            } else {
                ""
            },
            p.name,
            total
                .as_ref()
                .map(|t| format!(", EUR {t} a month net"))
                .unwrap_or_default()
        ),
    );
    a.costs_money = true;
    a.steps.push(format!(
        "{count} order(s) of product {} at {} in {location}, delivered into the rescue system",
        product.id, p.name
    ));
    a.steps.push(
        "wait for delivery: `azctl providers status` lists the servers when they are ready".into(),
    );
    a.steps.push(
        "provision each into a slot of the new block: `azctl node provision <server> --block <b> --slot <n>`"
            .into(),
    );
    if let Some(setup) = product
        .price_setup_net
        .clone()
        .filter(|s| s != "0.00" && !s.is_empty())
    {
        a.warnings
            .push(format!("a setup fee of EUR {setup} net per server"));
    }
    a.warnings
        .push("dedicated servers are billed monthly from delivery; cancel with notice".into());
    a.details = json!({
        "provider": p.name,
        "server_type": server_type,
        "count": count,
        "locations": locations,
        "uplink_10g": uplink_10g,
        "products": matching.iter().map(product_row).collect::<Vec<_>>(),
        "chosen": {
            "id": product.id,
            "name": product.name,
            "location": location,
            "price_monthly_net": monthly,
        },
        "total_monthly_net": total,
    });
    Ok(a)
}

/// Orders `count` servers at `p` (after a confirmation): the orders' ids and statuses.
#[allow(clippy::too_many_arguments)]
pub async fn block_order_tx(
    api: &Api,
    p: &Configured,
    server_type: &str,
    locations: &[String],
    count: u32,
    uplink_10g: bool,
    ssh_key: Option<&str>,
    yes: bool,
) -> anyhow::Result<Vec<(String, String)>> {
    let api_of = adapter_of(p)?;
    let matching = api_of.products(api, p, server_type, locations).await?;
    anyhow::ensure!(
        !matching.is_empty(),
        "provider {} sells no product matching {server_type} in {locations:?}",
        p.name
    );
    say!("{:<12} {:<40} {:<10} locations", "id", "name", "price/mo");
    for x in &matching {
        say!(
            "{:<12} {:<40} {:<10} {}",
            x.id,
            x.name,
            x.price_monthly_net.as_deref().unwrap_or("?"),
            x.locations.join(",")
        );
    }
    let product = &matching[0];
    let location = order_location(product, locations);
    anyhow::ensure!(
        confirm(
            &format!(
                "order {count} x {} in {location} at {}{} (costs money)?",
                product.name,
                p.name,
                if uplink_10g {
                    " with the 10G uplink"
                } else {
                    ""
                }
            ),
            yes
        )?,
        "cancelled"
    );
    // every placed order is kept: a stop names them and the order for the rest (an order is a
    // POST, never retried; a timeout does not say whether the provider placed it)
    let mut progress = Progress::new();
    let mut out = Vec::new();
    for i in 1..=count {
        let req = adapter::OrderRequest {
            product,
            location: &location,
            ssh_key,
            uplink_10g,
        };
        let ordered = match api_of.order(api, p, &req).await {
            Ok(o) => o,
            Err(e) => {
                progress.next(order_rest_command(
                    &p.name,
                    server_type,
                    locations,
                    count - i + 1,
                    uplink_10g,
                ));
                return Err(progress.fail(order_failed(i, count, e)));
            }
        };
        say!("order {}: {}", ordered.id, ordered.status);
        progress.did(format!(
            "ordered server {i} of {count}: order {} ({})",
            ordered.id, ordered.status
        ));
        out.push((ordered.id, ordered.status));
    }
    Ok(out)
}

/// The order for the servers a stopped `block order` did not place.
pub fn order_rest_command(
    provider: &str,
    server_type: &str,
    locations: &[String],
    left: u32,
    uplink_10g: bool,
) -> String {
    let mut c =
        format!("azctl block order --provider {provider} --type {server_type} --count {left}");
    if !locations.is_empty() {
        c.push_str(&format!(" --locations {}", locations.join(",")));
    }
    if uplink_10g {
        c.push_str(" --uplink-10g");
    }
    c
}

/// The error of order `i` of `count`: it may have been placed (a timeout does not say), so the
/// provider's servers are looked at before anything is ordered again.
pub fn order_failed(i: u32, count: u32, e: anyhow::Error) -> anyhow::Error {
    e.context(format!(
        "order {i} of {count} failed and may have been placed: look at the provider's servers and orders (`azctl providers status`) before ordering again"
    ))
}

// ---- Cloudflare: pools, monitors, load balancers, DNS; the failover domain's DNS provider ------------

#[derive(Debug)]
pub struct LbPlan {
    pub creates: Vec<String>,
    pub updates: Vec<String>,
    pub deletes: Vec<String>,
}

/// The Cloudflare monitor every block's pool uses: `GET /health` over HTTPS on 443, the node's
/// certificate validated (D13).
pub fn monitor_body() -> Value {
    json!({
        "type": "https",
        "description": "azlin /health",
        "method": "GET",
        "path": "/health",
        "port": 443,
        "interval": 60,
        "retries": 2,
        "timeout": 5,
        "expected_codes": "200",
        "allow_insecure": false,
        "follow_redirects": false,
    })
}

/// A block's pool origins: one per node with an IPv4, each sending the block's name as `Host` -
/// Cloudflare takes it as the SNI of the health check, without it the check has no name to
/// validate the certificate against.
pub fn pool_origins(
    block: &Signed<Block>,
    nodes: &[Signed<Node>],
    domain: &str,
) -> Vec<Value> {
    let host = format!("{}.{domain}", block.name);
    nodes
        .iter()
        .filter(|n| n.block_id == block.id)
        .filter_map(|n| {
            let ip = n.ipv4.clone()?;
            Some(json!({
                "name": n.name,
                "address": ip,
                "enabled": true,
                "header": { "Host": [host] },
            }))
        })
        .collect()
}

/// The failover domain's name (D36, §7.12): `envs.<env>.failover_domain`, else
/// [`DEFAULT_FAILOVER_DOMAIN`].
pub fn failover_domain(cfg: &CtlConfig, env: &str) -> String {
    cfg.envs
        .get(env)
        .and_then(|e| e.failover_domain.clone())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| DEFAULT_FAILOVER_DOMAIN.into())
}

/// The failover domain the plan names (§7.12).
pub const DEFAULT_FAILOVER_DOMAIN: &str = "azlin-dns-failover.com";

/// The field of a DNS provider that names the failover domain's zone.
pub const ZONE_FIELD: &str = "zone_id";

/// The failover domain's DNS provider (D36, §7.12): the provider `envs.<env>.failover_dns` names,
/// else the environment's only provider that keeps DNS records. None: the failover domain is not
/// configured; several and none named: an error that asks to name one.
pub fn failover_dns(cfg: &CtlConfig, env: &str) -> anyhow::Result<Option<Configured>> {
    let named = cfg
        .env_config(env)
        .failover_dns
        .filter(|n| !n.trim().is_empty());
    if let Some(name) = named {
        return configured::pick(cfg, env, Some(name.as_str()), Capability::Dns).map(Some);
    }
    let mut able = configured::able(cfg, env, Capability::Dns);
    match able.len() {
        0 => Ok(None),
        1 => Ok(Some(able.remove(0))),
        _ => Err(out::err(
            out::USAGE,
            format!(
                "several providers of {env} keep DNS records ({}): name the failover domain's with \
                 `azctl config set envs.{env}.failover_dns <provider>`",
                able.iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )),
    }
}

/// The failover domain's zone: its DNS provider and the zone's id there (the provider's
/// [`ZONE_FIELD`]). None: the failover domain is not configured.
pub fn failover_zone(cfg: &CtlConfig, env: &str) -> anyhow::Result<Option<(Configured, String)>> {
    Ok(failover_dns(cfg, env)?.and_then(|p| {
        let zone = p.field(ZONE_FIELD)?;
        Some((p, zone))
    }))
}

/// The zone `zone_id` at `p` through its adapter.
pub fn zone_of<'a>(
    api: &'a Api,
    p: &Configured,
    zone_id: &str,
) -> anyhow::Result<Box<dyn adapter::Zone + 'a>> {
    adapter_of(p)?
        .zone(api, p, zone_id)
        .ok_or_else(|| adapter::unsupported(p, "keep DNS records"))
}

/// Whether the nodes answer on IPv6. No: s3d binds IPv4 only (`0.0.0.0`, s3d/mod.rs) and the
/// providers' firewalls filter IPv4 (firewall.rs). Until they do, `lb sync` publishes no AAAA
/// record for a node - a client that prefers IPv6 would dial an address nothing listens on - and
/// removes one left from before. Future work: bind `[::]` too, open the firewalls for IPv6, then
/// flip this.
pub const NODES_LISTEN_ON_IPV6: bool = false;

/// The node records `lb sync` wants: `(name, type) -> address`, an A record per node with an IPv4
/// and, once [`NODES_LISTEN_ON_IPV6`], an AAAA per node with an IPv6.
pub fn node_records(
    nodes: &[Signed<Node>],
    domain: &str,
) -> BTreeMap<(String, String), String> {
    node_records_with(nodes, domain, NODES_LISTEN_ON_IPV6)
}

/// [`node_records`] with the IPv6 switch given.
pub fn node_records_with(
    nodes: &[Signed<Node>],
    domain: &str,
    ipv6: bool,
) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    for n in nodes {
        let name = format!("{}.{domain}", n.name);
        if let Some(ip) = &n.ipv4 {
            out.insert((name.clone(), "A".to_string()), ip.clone());
        }
        if let Some(ip6) = n.ipv6.as_ref().filter(|_| ipv6) {
            out.insert((name, "AAAA".to_string()), ip6.clone());
        }
    }
    out
}

/// Whether `name` is a node's record name in `domain`: `n<digits>.<domain>`.
fn is_node_name(name: &str, domain: &str) -> bool {
    name.strip_suffix(&format!(".{domain}"))
        .and_then(|label| label.strip_prefix('n'))
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

/// The node records in `existing` (Cloudflare's `dns_records`) that `wanted` no longer names:
/// `(record id, "<type> <name>")`. Only A and AAAA records of node names (`n<ID>.<domain>`) and,
/// when `challenges` (the challenge zone is set up, so `wanted` holds the CNAMEs), a node name's
/// `_acme-challenge` CNAME.
pub fn stale_node_records(
    existing: &[Value],
    wanted: &BTreeMap<(String, String), String>,
    domain: &str,
    challenges: bool,
) -> Vec<(String, String)> {
    existing
        .iter()
        .filter_map(|r| {
            let name = r["name"].as_str()?;
            let typ = r["type"].as_str()?;
            let id = r["id"].as_str()?;
            let challenge = challenges
                && typ == "CNAME"
                && name
                    .strip_prefix("_acme-challenge.")
                    .is_some_and(|n| is_node_name(n, domain));
            let ours = (matches!(typ, "A" | "AAAA") && is_node_name(name, domain)) || challenge;
            let wanted = wanted.contains_key(&(name.to_string(), typ.to_string()));
            (ours && !wanted).then(|| (id.to_string(), format!("{typ} {name}")))
        })
        .collect()
}

/// The token server's challenge zone of `env` (its `CHALLENGE_ZONE`), where it writes the nodes'
/// DNS-01 TXT records; none: the nodes' own certificates are not set up.
pub fn challenge_zone(cfg: &CtlConfig, env: &str) -> Option<String> {
    super::workers::config_of(cfg, env, super::workers::Worker::TokenServer)
        .ok()
        .and_then(|c| c.vars.get("CHALLENGE_ZONE").cloned())
        .map(|z| z.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|z| !z.is_empty())
}

/// The challenge CNAMEs of `domain` that `lb sync` keeps and `cert setup` checks: per name a node
/// serves there (its own and its block's, [`azlin_proto::acme::node::node_names`])
/// `_acme-challenge.<name>` CNAME into the challenge zone `zone`, where the token server writes
/// the TXT records with a token that can edit nothing else. `(name, "CNAME") -> target`.
pub fn challenge_records(
    blocks: &[Signed<Block>],
    nodes: &[Signed<Node>],
    domain: &str,
    zone: &str,
) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    let domains = [domain.trim_end_matches('.').to_ascii_lowercase()];
    for n in nodes {
        let block = blocks
            .iter()
            .find(|b| b.id == n.block_id)
            .map(|b| b.name.as_str());
        for name in azlin_proto::acme::node::node_names(&n.name, block, &domains) {
            out.insert(
                (format!("_acme-challenge.{name}"), "CNAME".to_string()),
                azlin_proto::acme::delegated_name(&name, zone),
            );
        }
    }
    out
}

/// A record's TTL at the zone: a day for a node's address, five minutes for a challenge CNAME.
fn ttl_of(typ: &str) -> u32 {
    if typ == "CNAME" {
        300
    } else {
        86_400
    }
}

/// Two names the same, whatever their case and a trailing dot.
fn same_name(a: &str, b: &str) -> bool {
    a.trim()
        .trim_end_matches('.')
        .eq_ignore_ascii_case(b.trim().trim_end_matches('.'))
}

/// Cloudflare's zone and account ids for `api`'s environment: the secrets store (or the
/// configuration, for the zone), else the error that says where to set them. A missing one used to
/// become the text "zone" or "account" and went to the live API (REVIEW28 C2-14).
fn cloudflare_ids(api: &Api) -> anyhow::Result<(String, String)> {
    let env = &api.env;
    let zone = secrets::provider(&api.cfg, env, "cloudflare", "zone_id")
        .or_else(|| {
            api.cfg
                .envs
                .get(env)
                .and_then(|e| e.cloudflare_zone.clone())
        })
        .filter(|z| !z.trim().is_empty())
        .ok_or_else(|| {
            out::err(
                out::NOT_CONFIGURED,
                format!(
                    "no Cloudflare zone for {env}: `azctl secrets set {env}/cloudflare.zone_id <id>` (or `azctl config set envs.{env}.cloudflare_zone <id>`)"
                ),
            )
        })?;
    let account = secrets::provider(&api.cfg, env, "cloudflare", "account_id")
        .filter(|a| !a.trim().is_empty())
        .ok_or_else(|| {
            out::err(
                out::NOT_CONFIGURED,
                format!(
                    "no Cloudflare account for {env}: `azctl secrets set {env}/cloudflare.account_id <id>`"
                ),
            )
        })?;
    Ok((zone, account))
}

/// A block's pool description: the stamp that says which environment's `lb sync` made the pool
/// (REVIEW28 C2-9).
fn pool_description(env: &str, block: &str) -> String {
    format!("{POOL_STAMP}{env} block {block}")
}

/// The start of every pool description `lb sync` writes.
const POOL_STAMP: &str = "azlin ";

/// Whether a pool's origins (Cloudflare's answer, which carries fields that were not sent:
/// weights, times) are the wanted ones: the same names, each with the address, the enabled flag and
/// the Host header that were sent (REVIEW28 C2-14: raw JSON never compares equal).
fn same_origins(have: &Value, want: &Value) -> bool {
    let (Some(have), Some(want)) = (have.as_array(), want.as_array()) else {
        return false;
    };
    have.len() == want.len()
        && want.iter().all(|w| {
            have.iter().any(|h| {
                h["name"] == w["name"]
                    && h["address"] == w["address"]
                    && h["enabled"] == w["enabled"]
                    && h["header"]["Host"] == w["header"]["Host"]
            })
        })
}

/// A pool of the account that this environment's `lb sync` made (its description says
/// `azlin <env> block ..`), named `azlin-<env>-..`, that no block wants now.
fn stale_own_pool(p: &Value, env: &str, wanted: &[String]) -> bool {
    let Some(name) = p["name"].as_str() else {
        return false;
    };
    name.starts_with(&format!("azlin-{env}-"))
        && !wanted.iter().any(|w| w == name)
        && p["description"]
            .as_str()
            .is_some_and(|d| d.starts_with(&format!("{POOL_STAMP}{env} block ")))
}

/// A pool named like this environment's that no block wants and that carries no stamp of any
/// environment (made by hand, or by a version before the stamp): not deleted.
fn unstamped_lookalike(p: &Value, env: &str, wanted: &[String]) -> bool {
    let Some(name) = p["name"].as_str() else {
        return false;
    };
    name.starts_with(&format!("azlin-{env}-"))
        && !wanted.iter().any(|w| w == name)
        && !p["description"]
            .as_str()
            .is_some_and(|d| d.starts_with(POOL_STAMP))
}

/// Whether the load balancer `lb` serves only the pools `pools` (ids): its default pools, and its
/// fallback when it names one, are all among them.
fn serves_only(lb: &Value, pools: &[&str]) -> bool {
    let default: Vec<&str> = lb["default_pools"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    !default.is_empty()
        && default.iter().all(|p| pools.contains(p))
        && lb["fallback_pool"]
            .as_str()
            .is_none_or(|f| f.is_empty() || pools.contains(&f))
}

/// `azctl lb sync`: Cloudflare matches Turso. One pool per block (origins = the block's nodes, health
/// check `/health` every 60 s), one DNS-only load balancer `b<N>.s3.<zone>` per block (TTL 30), one A
/// record `n<ID>.s3.<zone>` per node (TTL 1 day; no AAAA, [`NODES_LISTEN_ON_IPV6`]), the
/// `_acme-challenge` CNAMEs into the challenge zone once it is set up ([`challenge_records`]),
/// and the same records on the failover domain at its DNS provider when that is configured.
/// Decommissioned nodes and blocks are removed.
pub async fn lb_sync(api: &Api, ctl: &Ctl, yes: bool) -> anyhow::Result<LbPlan> {
    let cf = cloudflare();
    let (zone, account) = cloudflare_ids(api)?;
    let domain = api.cfg.domain(&api.env);
    // whoever is missing in these lists loses his records, and whoever is in them gets customers
    let blocks = ctl.all_blocks().await?;
    let nodes = ctl.all_nodes(None).await?;
    let mut plan = LbPlan {
        creates: vec![],
        updates: vec![],
        deletes: vec![],
    };
    // every list to its last page: a monitor, a pool or a load balancer on page 2 is not missing
    // (REVIEW28 X-AR4-19)
    let monitors = cf_list(api, &format!("/accounts/{account}/load_balancers/monitors")).await?;
    let monitor_id = match monitors
        .iter()
        .find(|m| m["description"] == "azlin /health")
    {
        Some(m) => m["id"].as_str().unwrap_or("").to_string(),
        None => {
            plan.creates.push("monitor azlin /health".into());
            let path = format!("/accounts/{account}/load_balancers/monitors");
            let r = api.call(&cf, "POST", &path, Some(monitor_body())).await?;
            r["result"]["id"].as_str().unwrap_or("new").to_string()
        }
    };
    let existing_pools = cf_list(api, &format!("/accounts/{account}/load_balancers/pools")).await?;
    let existing_records = cf_list(api, &format!("/zones/{zone}/dns_records?per_page=500")).await?;
    let existing_lbs = cf_list(api, &format!("/zones/{zone}/load_balancers")).await?;
    let mut wanted_pools = Vec::new();
    // (name, type) -> address: an A record per node (no AAAA while nodes listen on IPv4 only)
    let wanted_records = node_records(&nodes, &domain);
    // and the challenge CNAMEs of the nodes' names, once the challenge zone is set up
    let challenge = challenge_zone(&api.cfg, &api.env);
    let mut wanted_all = wanted_records.clone();
    if let Some(cz) = &challenge {
        wanted_all.extend(challenge_records(&blocks, &nodes, &domain, cz));
    }
    for b in &blocks {
        let origins = pool_origins(b, &nodes, &domain);
        let pool_name = format!("azlin-{}-{}", api.env, b.name);
        wanted_pools.push(pool_name.clone());
        let body = json!({"name": pool_name, "origins": origins, "monitor": monitor_id, "enabled": true, "minimum_origins": 1, "description": pool_description(&api.env, &b.name)});
        let pool_id = match existing_pools.iter().find(|p| p["name"] == pool_name) {
            Some(p) => {
                let id = p["id"]
                    .as_str()
                    .filter(|i| !i.is_empty())
                    .map(String::from)
                    .ok_or_else(|| {
                        anyhow::anyhow!("pool {pool_name}: Cloudflare's list gave it no id")
                    })?;
                // the answer carries more than was sent (weights, times): the fields sent are
                // compared, and the description that stamps the pool as this environment's
                if !same_origins(&p["origins"], &body["origins"])
                    || p["description"] != body["description"]
                {
                    plan.updates.push(format!("pool {pool_name}"));
                    api.call(
                        &cf,
                        "PUT",
                        &format!("/accounts/{account}/load_balancers/pools/{id}"),
                        Some(body),
                    )
                    .await?;
                }
                id
            }
            None => {
                plan.creates.push(format!("pool {pool_name}"));
                let r = api
                    .call(
                        &cf,
                        "POST",
                        &format!("/accounts/{account}/load_balancers/pools"),
                        Some(body),
                    )
                    .await?;
                r["result"]["id"].as_str().unwrap_or("new").to_string()
            }
        };
        // the load balancer is a step of its own: a run that made the pool and stopped (a token
        // without the zone's load balancing permission, a 5xx) is finished by the next run, and
        // one deleted in the console is made again (REVIEW28 C2-2)
        let lb_name = format!("{}.{domain}", b.name);
        if !existing_lbs.iter().any(|l| l["name"] == lb_name) {
            plan.creates.push(format!("load balancer {lb_name}"));
            api.call(&cf, "POST", &format!("/zones/{zone}/load_balancers"), Some(json!({"name": lb_name, "default_pools": [pool_id], "fallback_pool": pool_id, "proxied": false, "ttl": 30, "steering_policy": "random"}))).await?;
        }
    }
    for ((name, typ), content) in &wanted_all {
        let ttl = ttl_of(typ);
        match existing_records
            .iter()
            .find(|r| r["name"] == *name && r["type"] == *typ)
        {
            Some(r) if !same_name(r["content"].as_str().unwrap_or(""), content) => {
                plan.updates.push(format!("{typ} {name} -> {content}"));
                api.call(&cf, "PUT", &format!("/zones/{zone}/dns_records/{}", r["id"].as_str().unwrap_or("")), Some(json!({"type": typ, "name": name, "content": content, "ttl": ttl, "proxied": false}))).await?;
            }
            Some(_) => {}
            None => {
                plan.creates.push(format!("{typ} {name} -> {content}"));
                api.call(&cf, "POST", &format!("/zones/{zone}/dns_records"), Some(json!({"type": typ, "name": name, "content": content, "ttl": ttl, "proxied": false}))).await?;
            }
        }
    }
    // decommissioned nodes' records, and AAAA records from before NODES_LISTEN_ON_IPV6
    for (id, what) in
        stale_node_records(&existing_records, &wanted_all, &domain, challenge.is_some())
    {
        if confirm(
            &format!("delete DNS record {what} (no node in Turso wants it)?"),
            yes,
        )? {
            plan.deletes.push(format!("record {what}"));
            api.call(
                &cf,
                "DELETE",
                &format!("/zones/{zone}/dns_records/{id}"),
                None,
            )
            .await?;
        }
    }
    // the pools this environment's own `lb sync` made for a block that is gone (C2-9: a name that
    // only starts with `azlin-<env>-` is not enough - `azlin-trial-eu-b1` starts with
    // `azlin-trial-` - the pool carries the environment's stamp); a lookalike without any stamp is
    // left alone and said
    let stale: Vec<&Value> = existing_pools
        .iter()
        .filter(|p| stale_own_pool(p, &api.env, &wanted_pools))
        .collect();
    for p in existing_pools
        .iter()
        .filter(|p| unstamped_lookalike(p, &api.env, &wanted_pools))
    {
        say!(
            "pool {}: it looks like one of {} (azlin-{}-...) and carries no stamp of it: left alone; delete it in the Cloudflare console if it is stale",
            p["name"].as_str().unwrap_or("?"),
            api.env,
            api.env
        );
    }
    let stale_ids: Vec<&str> = stale.iter().filter_map(|p| p["id"].as_str()).collect();
    // a load balancer that serves only stale pools goes first: Cloudflare does not delete a pool
    // a load balancer still names, and a foreign load balancer is never touched (REVIEW28 C2-2)
    for l in existing_lbs.iter().filter(|l| serves_only(l, &stale_ids)) {
        let name = l["name"].as_str().unwrap_or("").to_string();
        let Some(id) = l["id"].as_str().filter(|i| !i.is_empty()) else {
            continue;
        };
        if confirm(
            &format!("delete load balancer {name} (its block is no longer in Turso)?"),
            yes,
        )? {
            plan.deletes.push(format!("load balancer {name}"));
            api.call(
                &cf,
                "DELETE",
                &format!("/zones/{zone}/load_balancers/{id}"),
                None,
            )
            .await?;
        }
    }
    for p in stale {
        let name = p["name"].as_str().unwrap_or("").to_string();
        if confirm(
            &format!("delete pool {name} (block no longer in Turso)?"),
            yes,
        )? {
            plan.deletes.push(format!("pool {name}"));
            api.call(
                &cf,
                "DELETE",
                &format!(
                    "/accounts/{account}/load_balancers/pools/{}",
                    p["id"].as_str().unwrap_or("")
                ),
                None,
            )
            .await?;
        }
    }
    // the failover domain at its DNS provider (§7.12): node records only, skipped until configured
    match failover_zone(&api.cfg, &api.env)? {
        Some((p, fz)) => {
            let fdomain = failover_domain(&api.cfg, &api.env);
            sync_failover_records(api, &p, &fz, &fdomain, &domain, &wanted_records, &mut plan)
                .await?;
            if let Some(cz) = &challenge {
                let wanted = challenge_records(&blocks, &nodes, &fdomain, cz);
                sync_failover_challenges(api, &p, &fz, &fdomain, &wanted, &mut plan).await?;
            }
        }
        None => say!(
            "failover domain: not configured (no DNS provider in {} with a {ZONE_FIELD}); skipped (§7.12)",
            api.env
        ),
    }
    Ok(plan)
}

/// A node record's name in the failover zone: `n1.<domain>` is `n1` there.
fn failover_short(name: &str, domain: &str) -> String {
    name.trim_end_matches(&format!(".{domain}")).to_string()
}

/// How many of `wanted` (node records in `domain`, [`node_records`]) the failover zone at `p` has
/// with the same address (`dns failover status`).
pub async fn failover_records_present(
    api: &Api,
    p: &Configured,
    zone_id: &str,
    domain: &str,
    wanted: &BTreeMap<(String, String), String>,
) -> anyhow::Result<usize> {
    let sets = zone_of(api, p, zone_id)?.record_sets().await?;
    let have = adapter::by_key(&sets);
    Ok(wanted
        .iter()
        .filter(|((name, typ), content)| {
            have.get(&(failover_short(name, domain), typ.clone()))
                .is_some_and(|s| s.values.iter().any(|v| v == *content))
        })
        .count())
}

/// The node records on the failover domain at its DNS provider `p` (§7.12): each of `wanted`
/// (names in `domain`) as `n<ID>` in the zone `zone_id` of `fdomain`, TTL 1 day, one address per
/// name; changes go into `plan`.
pub async fn sync_failover_records(
    api: &Api,
    p: &Configured,
    zone_id: &str,
    fdomain: &str,
    domain: &str,
    wanted: &BTreeMap<(String, String), String>,
    plan: &mut LbPlan,
) -> anyhow::Result<()> {
    let zone = zone_of(api, p, zone_id)?;
    let sets = zone.record_sets().await?;
    let have = adapter::by_key(&sets);
    for ((name, typ), content) in wanted {
        let short = failover_short(name, domain);
        let existing = have.get(&(short.clone(), typ.clone())).copied();
        match existing {
            Some(e) if e.values.len() == 1 && e.values.first() == Some(content) => {}
            Some(e) => {
                plan.updates
                    .push(format!("failover {typ} {short}.{fdomain}"));
                zone.set_one(&short, typ, content, 86_400, Some(e)).await?;
            }
            None => {
                plan.creates
                    .push(format!("failover {typ} {short}.{fdomain}"));
                zone.set_one(&short, typ, content, 86_400, None).await?;
            }
        }
    }
    Ok(())
}

/// The challenge CNAMEs of the failover domain at its DNS provider `p`: each of `wanted` (names
/// in `fdomain`, [`challenge_records`]) relative to the zone `zone_id`, the target as a fully
/// qualified name (a trailing dot), five minutes' TTL; changes go into `plan`.
pub async fn sync_failover_challenges(
    api: &Api,
    p: &Configured,
    zone_id: &str,
    fdomain: &str,
    wanted: &BTreeMap<(String, String), String>,
    plan: &mut LbPlan,
) -> anyhow::Result<()> {
    if wanted.is_empty() {
        return Ok(());
    }
    let zone = zone_of(api, p, zone_id)?;
    let sets = zone.record_sets().await?;
    let have = adapter::by_key(&sets);
    for ((name, typ), target) in wanted {
        let short = failover_short(name, fdomain);
        let fqdn = format!("{}.", target.trim_end_matches('.'));
        match have.get(&(short.clone(), typ.clone())).copied() {
            Some(e) if e.values.len() == 1 && e.values.iter().all(|v| same_name(v, target)) => {}
            Some(e) => {
                plan.updates
                    .push(format!("failover {typ} {name} -> {target}"));
                zone.set_one(&short, typ, &fqdn, ttl_of(typ), Some(e))
                    .await?;
            }
            None => {
                plan.creates
                    .push(format!("failover {typ} {name} -> {target}"));
                zone.set_one(&short, typ, &fqdn, ttl_of(typ), None).await?;
            }
        }
    }
    Ok(())
}

/// The PTR records `dns rdns` sets: every node IP (v4, then v6) to `<node>.<domain>`.
pub async fn rdns_records(api: &Api, ctl: &Ctl) -> anyhow::Result<Vec<(String, String)>> {
    let domain = api.cfg.domain(&api.env);
    let mut out = Vec::new();
    for node in ctl.nodes(None).await? {
        for ip in node.ipv4.iter().chain(node.ipv6.iter()) {
            out.push((ip.clone(), format!("{}.{domain}", node.name)));
        }
    }
    Ok(out)
}

/// `azctl dns rdns`: the PTR record of every node IP at the provider whose server has it, where
/// that provider sets reverse DNS through its API (a virtual server's name is its own; a server
/// without such a provider is said and skipped). The records set.
pub async fn rdns(api: &Api, ctl: &Ctl) -> anyhow::Result<u32> {
    let all = servers_by_provider(api).await;
    let domain = api.cfg.domain(&api.env);
    let mut n = 0;
    for node in ctl.nodes(None).await? {
        let Some((p, _)) = node.ipv4.as_deref().and_then(|ip| server_at(&all, ip)) else {
            say!(
                "{}: no provider lists its server; its reverse DNS is set by hand",
                node.name
            );
            continue;
        };
        if !p.can(Capability::ReverseDns) {
            say!(
                "{}: provider {} sets no reverse DNS through its API; set it by hand",
                node.name,
                p.name
            );
            continue;
        }
        let a = adapter_of(p)?;
        let ptr = format!("{}.{domain}", node.name);
        for ip in node.ipv4.iter().chain(node.ipv6.iter()) {
            a.set_rdns(api, p, ip, &ptr).await?;
            n += 1;
        }
    }
    Ok(n)
}

// ---- providers status: every server provider's view next to ours --------------------------------

/// One server of a provider, with the node it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerRow {
    #[serde(flatten)]
    pub server: RentedServer,
    /// The node with this IP, if one is ours.
    pub ours: Option<String>,
}

/// One server provider's servers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderServers {
    /// Its name in the environment.
    pub name: String,
    /// Its type and the type's label.
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
    pub servers: Vec<ServerRow>,
    /// Why its servers could not be read (none: they were).
    pub error: Option<String>,
}

/// `azctl providers status`: every server provider's servers next to ours.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusDoc {
    pub providers: Vec<ProviderServers>,
    /// How many API calls it took.
    pub calls: usize,
}

pub async fn status_doc(api: &Api, ctl: &Ctl) -> anyhow::Result<StatusDoc> {
    let nodes = ctl.nodes(None).await?;
    let ours = |ip: &str| {
        nodes
            .iter()
            .find(|n| !ip.is_empty() && n.ipv4.as_deref() == Some(ip))
            .map(|n| n.name.clone())
    };
    let providers = servers_by_provider(api)
        .await
        .into_iter()
        .map(|(p, r)| {
            let (servers, error) = match r {
                Ok(list) => (
                    list.into_iter()
                        .map(|s| ServerRow {
                            ours: ours(&s.ip),
                            server: s,
                        })
                        .collect(),
                    None,
                ),
                Err(e) => (Vec::new(), Some(e)),
            };
            ProviderServers {
                name: p.name.clone(),
                kind: p.kind.id.to_string(),
                label: p.kind.label.to_string(),
                servers,
                error,
            }
        })
        .collect();
    Ok(StatusDoc {
        providers,
        calls: api.calls().len(),
    })
}

pub fn status_text(d: &StatusDoc) -> String {
    let mut out = String::new();
    if d.providers.is_empty() {
        out.push_str("no server provider with an API (`azctl providers list`)\n");
    }
    for p in &d.providers {
        out.push_str(&format!("{} ({}):\n", p.name, p.label));
        if let Some(e) = &p.error {
            out.push_str(&format!("  not read: {e}\n"));
        }
        for r in &p.servers {
            let s = &r.server;
            out.push_str(&format!(
                "  #{:<8} {:<16} {:<14} {:<10} status {:<10}{}  ours: {}\n",
                s.id,
                s.ip,
                s.product,
                s.datacenter.as_deref().unwrap_or(&s.location),
                s.status,
                if s.cancelled { " cancelled" } else { "" },
                r.ours.as_deref().unwrap_or("-")
            ));
        }
    }
    out.push_str(&format!("({} API calls)\n", d.calls));
    out
}

/// `providers status` as text (the providers suite reads it).
pub async fn status(api: &Api, ctl: &Ctl) -> anyhow::Result<String> {
    Ok(status_text(&status_doc(api, ctl).await?))
}

#[cfg(test)]
#[path = "providers_pager_tests.rs"]
mod pager_tests;

#[cfg(test)]
#[path = "providers_lb_tests.rs"]
mod lb_tests;

#[cfg(test)]
#[path = "providers_standin_tests.rs"]
mod standin_tests;

#[cfg(test)]
#[path = "providers_answered_tests.rs"]
mod answered_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const MOCK: &str = "http://127.0.0.1:8099";

    fn node(id: i64, ipv4: Option<&str>, ipv6: Option<&str>) -> Signed<Node> {
        Signed::for_test(Node {
            id,
            block_id: 1,
            slot: id as u32,
            name: format!("n{id}"),
            sign_pubkey: String::new(),
            mesh_id: String::new(),
            box_pubkey: String::new(),
            cluster_addr: String::new(),
            public_url: format!("https://n{id}.s3.example"),
            desired_release: None,
            created_at: 0,
            ipv4: ipv4.map(String::from),
            ipv6: ipv6.map(String::from),
            site: None,
            profile: None,
            datacenter: None,
        })
    }

    fn key(name: &str, typ: &str) -> (String, String) {
        (name.to_string(), typ.to_string())
    }

    #[test]
    fn a_dual_stack_node_keeps_its_a_record_and_gets_no_aaaa_while_nodes_listen_on_ipv4_only() {
        let nodes = [
            node(1, Some("203.0.113.10"), Some("2001:db8::10")),
            node(2, Some("203.0.113.11"), None),
            node(3, None, Some("2001:db8::12")),
        ];
        let r = node_records(&nodes, "s3.example");
        assert_eq!(
            r.get(&key("n1.s3.example", "A")).map(String::as_str),
            Some("203.0.113.10"),
            "the AAAA entry must not replace the A entry"
        );
        assert_eq!(
            r.get(&key("n2.s3.example", "A")).map(String::as_str),
            Some("203.0.113.11")
        );
        const _: () = assert!(!NODES_LISTEN_ON_IPV6);
        assert!(r.keys().all(|(_, t)| t == "A"), "no AAAA: {r:?}");
        assert_eq!(r.len(), 2, "an IPv6-only node gets no record: {r:?}");
    }

    #[test]
    fn records_are_keyed_by_name_and_type_so_both_families_fit_once_nodes_listen_on_ipv6() {
        let r = node_records_with(
            &[node(1, Some("203.0.113.10"), Some("2001:db8::10"))],
            "s3.example",
            true,
        );
        assert_eq!(r.len(), 2, "{r:?}");
        assert_eq!(
            r.get(&key("n1.s3.example", "A")).map(String::as_str),
            Some("203.0.113.10")
        );
        assert_eq!(
            r.get(&key("n1.s3.example", "AAAA")).map(String::as_str),
            Some("2001:db8::10")
        );
    }

    #[test]
    fn lb_sync_removes_a_left_over_aaaa_and_a_decommissioned_node_s_records_only() {
        let wanted = node_records(&[node(1, Some("203.0.113.10"), None)], "s3.example");
        let existing = vec![
            json!({"id": "r1", "name": "n1.s3.example", "type": "A", "content": "203.0.113.10"}),
            json!({"id": "r2", "name": "n1.s3.example", "type": "AAAA", "content": "2001:db8::10"}),
            json!({"id": "r3", "name": "n9.s3.example", "type": "A", "content": "203.0.113.99"}),
            json!({"id": "r4", "name": "b1.s3.example", "type": "A", "content": "203.0.113.10"}),
            json!({"id": "r5", "name": "n1.s3.example", "type": "TXT", "content": "x"}),
            json!({"id": "r6", "name": "n1.other.example", "type": "A", "content": "203.0.113.1"}),
        ];
        let stale: Vec<String> = stale_node_records(&existing, &wanted, "s3.example", false)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(stale, vec!["r2".to_string(), "r3".to_string()]);
    }

    fn block(id: i64, name: &str) -> Signed<Block> {
        Signed::for_test(Block {
            id,
            name: name.into(),
            endpoint: String::new(),
            box_pubkey: String::new(),
            k: 2,
            m: 1,
            backend: "local".into(),
            created_at: 0,
        })
    }

    #[test]
    fn every_name_a_node_serves_gets_its_challenge_cname_into_the_challenge_zone() {
        let r = challenge_records(
            &[block(1, "b1")],
            &[node(1, Some("203.0.113.10"), None), node(2, None, None)],
            "s3.example",
            "acme.example.org",
        );
        assert_eq!(
            r.get(&key("_acme-challenge.n1.s3.example", "CNAME"))
                .map(String::as_str),
            Some("n1.s3.example.acme.example.org")
        );
        assert_eq!(
            r.get(&key("_acme-challenge.b1.s3.example", "CNAME"))
                .map(String::as_str),
            Some("b1.s3.example.acme.example.org"),
            "the block's name once"
        );
        assert!(r.contains_key(&key("_acme-challenge.n2.s3.example", "CNAME")));
        assert_eq!(r.len(), 3, "{r:?}");
        assert_eq!(ttl_of("CNAME"), 300);
        assert_eq!(ttl_of("A"), 86_400);
    }

    #[test]
    fn a_decommissioned_node_s_challenge_cname_goes_only_once_the_zone_is_set_up() {
        let wanted = BTreeMap::from([(
            key("_acme-challenge.n1.s3.example", "CNAME"),
            "n1.s3.example.acme.example.org".to_string(),
        )]);
        let existing = vec![
            json!({"id": "c1", "name": "_acme-challenge.n1.s3.example", "type": "CNAME", "content": "n1.s3.example.acme.example.org"}),
            json!({"id": "c9", "name": "_acme-challenge.n9.s3.example", "type": "CNAME", "content": "n9.s3.example.acme.example.org"}),
            json!({"id": "cx", "name": "_acme-challenge.www.s3.example", "type": "CNAME", "content": "elsewhere.example"}),
        ];
        let stale: Vec<String> = stale_node_records(&existing, &wanted, "s3.example", true)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            stale,
            vec!["c9".to_string()],
            "a name that is no node's stays"
        );
        assert!(
            stale_node_records(&existing, &BTreeMap::new(), "s3.example", false).is_empty(),
            "no challenge zone: the operator's CNAMEs stay"
        );
        assert!(same_name("N1.s3.example.", "n1.s3.example"));
    }

    /// K10-2: `AZLIN_PROVIDER_API` or `AZLIN_PROVIDER_FIXTURES` left in a shell never takes a
    /// live run's calls (and the credentials they carry); trial and dev still take them.
    #[test]
    fn k10_2_a_live_run_never_sends_to_a_stand_in_from_the_shell() {
        azinit::util::install_crypto_provider();
        let io = crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_PROVIDER_API", MOCK)
            .with_var("AZLIN_PROVIDER_FIXTURES", "fx");
        let (_run, _entered) = crate::ctx::begin(io);
        let live = Api::new(CtlConfig::default(), "live".into(), false);
        assert!(
            matches!(live.transport, Transport::Live { .. }),
            "live calls its providers"
        );
        let trial = Api::new(CtlConfig::default(), "trial".into(), false);
        assert!(
            matches!(&trial.transport, Transport::Fixtures { dir } if dir == &PathBuf::from("fx")),
            "trial takes the fixtures"
        );
    }

    #[test]
    fn a_named_stand_in_server_takes_the_calls_even_in_the_dev_environment() {
        assert_eq!(
            pick_transport(None, Some(format!("{MOCK}/")), false, Env::Dev),
            Pick::Mock(MOCK.to_string())
        );
        assert_eq!(
            pick_transport(None, Some(MOCK.to_string()), false, Env::Trial),
            Pick::Mock(MOCK.to_string())
        );
        assert_eq!(
            pick_transport(None, Some(MOCK.to_string()), true, Env::Trial),
            Pick::DryRun,
            "--dry-run still sends nothing"
        );
        assert_eq!(
            pick_transport(Some("fx".into()), Some(MOCK.to_string()), false, Env::Trial),
            Pick::Fixtures(PathBuf::from("fx")),
            "recorded fixtures win"
        );
        assert_eq!(
            pick_transport(None, Some("  ".into()), false, Env::Dev),
            Pick::DryRun
        );
        assert_eq!(pick_transport(None, None, false, Env::Trial), Pick::Live);
    }

    /// K10-2: live never takes a stand-in or recordings, even when they reach the pick; a plan
    /// still sends nothing, and its reads go to the providers themselves.
    #[test]
    fn k10_2_live_refuses_a_provider_stand_in_or_fixtures() {
        let fx = || Some("fx".to_string());
        let mock = || Some(MOCK.to_string());
        assert_eq!(pick_transport(fx(), mock(), false, Env::Live), Pick::Live);
        assert_eq!(pick_transport(None, mock(), false, Env::Live), Pick::Live);
        assert_eq!(pick_transport(fx(), None, false, Env::Live), Pick::Live);
        assert_eq!(pick_transport(fx(), mock(), true, Env::Live), Pick::DryRun);
        assert_eq!(read_through(mock(), Env::Live), Some(Pick::Live));
        // trial still takes them (CI, a stand-in)
        assert_eq!(
            pick_transport(None, mock(), false, Env::Trial),
            Pick::Mock(MOCK.to_string())
        );
    }

    #[test]
    fn a_dry_run_reads_from_the_live_api_or_the_stand_in_but_the_dev_environment_from_the_fixtures()
    {
        assert_eq!(read_through(None, Env::Trial), Some(Pick::Live));
        assert_eq!(
            read_through(Some(format!("{MOCK}/")), Env::Trial),
            Some(Pick::Mock(MOCK.to_string()))
        );
        assert_eq!(
            read_through(Some(MOCK.to_string()), Env::Dev),
            Some(Pick::Mock(MOCK.to_string())),
            "a named stand-in answers the dev environment's reads too"
        );
        assert_eq!(
            read_through(None, Env::Dev),
            None,
            "dev: the fixtures answer"
        );
    }

    #[test]
    fn a_stand_in_server_is_asked_under_the_endpoint_s_fixture_folder() {
        let ep = Endpoint::new("example-type", "https://api.example/v1", Auth::None);
        assert_eq!(
            call_url(&ep, Some(MOCK), "/servers"),
            "http://127.0.0.1:8099/example-type/servers"
        );
        assert_eq!(
            call_url(&cloudflare(), Some(MOCK), "/zones/z/dns_records"),
            "http://127.0.0.1:8099/cloudflare/zones/z/dns_records"
        );
        assert_eq!(
            call_url(&ep, None, "/servers"),
            "https://api.example/v1/servers"
        );
    }

    #[test]
    fn a_missing_provider_secret_names_the_command_that_stores_it() {
        let e = format!("{:#}", missing("trial", "provider-dc1", "token"));
        assert!(e.contains("azctl providers set dc1 --set token=-"), "{e}");
        let e = format!("{:#}", missing("trial", "cloudflare", "token"));
        assert!(
            e.contains("azctl secrets set trial/cloudflare.token"),
            "{e}"
        );
    }

    #[test]
    fn an_order_goes_to_the_wanted_location_as_the_product_spells_it() {
        let p = Product {
            id: "p1".into(),
            name: "Big".into(),
            locations: vec!["DC-A".into(), "DC-B".into()],
            ..Default::default()
        };
        assert_eq!(order_location(&p, &["dc-b".into()]), "DC-B");
        assert_eq!(order_location(&p, &[]), "DC-A");
        assert_eq!(order_location(&p, &["dc-z".into()]), "dc-z");
        assert_eq!(total_of(&["104.00".to_string()], 3), Some("312.00".into()));
        assert_eq!(
            order_rest_command("dc1", "big", &["dc-a".into()], 2, true),
            "azctl block order --provider dc1 --type big --count 2 --locations dc-a --uplink-10g"
        );
    }

    #[test]
    fn a_server_is_found_by_its_address_among_every_provider_s_list() {
        let mut cfg = CtlConfig::default();
        cfg.envs
            .entry("trial".into())
            .or_default()
            .providers
            .insert(
                "hand".into(),
                ProviderConfig {
                    kind: "manual".into(),
                    fields: BTreeMap::new(),
                },
            );
        let p = configured::named(&cfg, "trial", "hand").unwrap();
        let s = |id: &str, ip: &str| RentedServer {
            id: id.into(),
            ip: ip.into(),
            ..Default::default()
        };
        let all: Vec<Listed> = vec![
            (p.clone(), Err("no answer".into())),
            (p, Ok(vec![s("1", "203.0.113.1"), s("2", "203.0.113.2")])),
        ];
        assert_eq!(
            server_at(&all, "203.0.113.2").map(|(_, s)| s.id.as_str()),
            Some("2")
        );
        assert!(server_at(&all, "203.0.113.9").is_none());
        assert!(server_at(&all, "").is_none());
    }
}
