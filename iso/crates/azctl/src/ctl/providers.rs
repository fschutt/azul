//! Hetzner (Robot, Cloud, DNS) and Cloudflare from `ctl` (§7.9, §7.12, D31). Every call goes through a
//! `Transport`: the live API (never in tests), a `--dry-run` that prints what would be sent, or
//! recorded fixtures (`iso/fixtures/<provider>/<METHOD> <path>.json`) that the tests replay. Anything
//! that costs money or deletes something asks for confirmation (`--yes` only against test accounts).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use serde_json::{json, Value};

use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::out::{self, Action, Progress};
use super::secrets;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Robot,
    Cloud,
    /// The DNS Console's API (`dns.hetzner.com`, `hetzner.dns_api = legacy`).
    HetznerDns,
    /// The Cloud API's DNS zones (`api.hetzner.cloud/v1/zones`, `hetzner.dns_api = cloud`): the
    /// same host as [`Provider::Cloud`], its own fixtures folder and token (`hetzner.dns_token`,
    /// else `hetzner.cloud_token`).
    HetznerCloudDns,
    Cloudflare,
}

impl Provider {
    pub fn base(&self) -> &'static str {
        match self {
            Provider::Robot => "https://robot-ws.your-server.de",
            Provider::Cloud => "https://api.hetzner.cloud/v1",
            Provider::HetznerDns => "https://dns.hetzner.com/api/v1",
            Provider::HetznerCloudDns => "https://api.hetzner.cloud/v1",
            Provider::Cloudflare => "https://api.cloudflare.com/client/v4",
        }
    }
    fn dir(&self) -> &'static str {
        match self {
            Provider::Robot => "hetzner-robot",
            Provider::Cloud => "hetzner-cloud",
            Provider::HetznerDns => "hetzner-dns",
            Provider::HetznerCloudDns => "hetzner-cloud-dns",
            Provider::Cloudflare => "cloudflare",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Call {
    pub provider: Provider,
    pub method: String,
    pub path: String,
    pub body: Option<Value>,
}

pub enum Transport {
    /// The real APIs, with credentials from the secrets repo. Never used by tests.
    Live { http: reqwest::Client },
    /// A stand-in server for every provider (`AZLIN_PROVIDER_API=<base>`, a local mock): each call
    /// goes to `<base>/<provider folder><path>` (`/hetzner-robot/server`, the fixtures' folder
    /// names), with the environment's credentials when it has them. Never the real APIs.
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
/// `--dry-run` and whether the environment is the dev one.
fn pick_transport(
    fixtures: Option<String>,
    mock: Option<String>,
    dry_run: bool,
    dev: bool,
) -> Pick {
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

/// Where a call goes: the stand-in server's `<base>/<provider folder><path>` when one is named
/// (`mock`), else the provider's own API.
pub(crate) fn call_url(p: Provider, mock: Option<&str>, path: &str) -> String {
    match mock {
        Some(base) => format!("{}/{}{path}", base.trim_end_matches('/'), p.dir()),
        None => format!("{}{path}", p.base()),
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
fn read_through(mock: Option<String>, dev: bool) -> Option<Pick> {
    let mock = mock
        .map(|m| m.trim().trim_end_matches('/').to_string())
        .filter(|m| !m.is_empty());
    match mock {
        Some(base) => Some(Pick::Mock(base)),
        None if dev => None,
        None => Some(Pick::Live),
    }
}

impl Api {
    pub fn new(cfg: CtlConfig, env: String, dry_run: bool) -> Api {
        let fixtures = crate::ctx::var("AZLIN_PROVIDER_FIXTURES").ok();
        let mock = crate::ctx::var("AZLIN_PROVIDER_API").ok();
        let dev = super::dev::is_dev(&env);
        let pick = pick_transport(fixtures, mock.clone(), dry_run, dev);
        let reads = if pick == Pick::DryRun && dry_run {
            read_through(mock, dev).map(transport_of)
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

    fn fixture(&self, p: Provider, method: &str, path: &str) -> Option<Value> {
        let name = format!(
            "{method} {}.json",
            path.trim_start_matches('/').replace(['/', '?'], "_")
        );
        let f = self.fixtures_dir().join(p.dir()).join(name);
        std::fs::read(&f)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
    }

    fn auth(&self, p: Provider) -> anyhow::Result<(Option<(String, String)>, Option<String>)> {
        let env = self.env.clone();
        match p {
            Provider::Robot => {
                let u = secrets::provider(&self.cfg, &env, "hetzner", "robot_user")
                    .ok_or_else(|| missing(&env, "hetzner.robot_user"))?;
                let pw = secrets::provider(&self.cfg, &env, "hetzner", "robot_password")
                    .ok_or_else(|| missing(&env, "hetzner.robot_password"))?;
                Ok((Some((u, pw)), None))
            }
            Provider::Cloud => Ok((
                None,
                Some(
                    secrets::provider(&self.cfg, &env, "hetzner", "cloud_token")
                        .ok_or_else(|| missing(&env, "hetzner.cloud_token"))?,
                ),
            )),
            Provider::HetznerDns => Ok((
                None,
                Some(
                    secrets::provider(&self.cfg, &env, "hetzner", "dns_token")
                        .ok_or_else(|| missing(&env, "hetzner.dns_token"))?,
                ),
            )),
            // a Cloud project token for the project that holds the zone: the DNS token when one
            // is set, else the servers' token (one project for both)
            Provider::HetznerCloudDns => Ok((
                None,
                Some(
                    secrets::provider(&self.cfg, &env, "hetzner", "dns_token")
                        .filter(|t| !t.is_empty())
                        .or_else(|| secrets::provider(&self.cfg, &env, "hetzner", "cloud_token"))
                        .filter(|t| !t.is_empty())
                        .ok_or_else(|| missing(&env, "hetzner.dns_token"))?,
                ),
            )),
            Provider::Cloudflare => Ok((
                None,
                Some(
                    secrets::provider(&self.cfg, &env, "cloudflare", "token")
                        .ok_or_else(|| missing(&env, "cloudflare.token"))?,
                ),
            )),
        }
    }

    pub async fn call(
        &self,
        p: Provider,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> anyhow::Result<Value> {
        let described = describe(p, method, path, body.as_ref());
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(Call {
                provider: p,
                method: method.into(),
                path: path.into(),
                body: body.clone(),
            });
        }
        let r = self.dispatch(p, method, path, body).await;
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
        p: Provider,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> anyhow::Result<Value> {
        match &self.transport {
            Transport::DryRun => {
                if method == "GET" {
                    if let Some(reads) = &self.reads {
                        return self.send(reads, p, method, path, body).await;
                    }
                }
                say!(
                    "[dry-run] {method} {}{path}{}",
                    p.base(),
                    body.as_ref().map(|b| format!(" {b}")).unwrap_or_default()
                );
                Ok(self.fixture(p, method, path).unwrap_or_else(|| json!({})))
            }
            Transport::Fixtures { .. } => self.fixture(p, method, path).ok_or_else(|| {
                anyhow::anyhow!(
                    "no fixture for {method} {path} under {}",
                    self.fixtures_dir().join(p.dir()).display()
                )
            }),
            live_or_mock => self.send(live_or_mock, p, method, path, body).await,
        }
    }

    /// One call over the live API or the stand-in server. GET / PUT / DELETE are tried three
    /// times on a dropped connection, a 429 or a 5xx ([`retryable`], [`retry_wait`]); a POST
    /// once (an order or a create may have been done).
    async fn send(
        &self,
        transport: &Transport,
        p: Provider,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> anyhow::Result<Value> {
        let (http, mock) = match transport {
            Transport::Live { http } => (http, None),
            Transport::Mock { base, http } => (http, Some(base.as_str())),
            _ => anyhow::bail!("{method} {path}: not a sending transport"),
        };
        // A stand-in server gets the environment's credentials when it has them.
        let (basic, bearer) = match mock {
            Some(_) => self.auth(p).unwrap_or((None, None)),
            None => self.auth(p)?,
        };
        let url = call_url(p, mock, path);
        let verb = reqwest::Method::from_bytes(method.as_bytes())?;
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            let mut req = http.request(verb.clone(), &url);
            if let Some((u, pw)) = &basic {
                req = req.basic_auth(u, Some(pw));
            }
            if let Some(t) = &bearer {
                if p == Provider::HetznerDns {
                    req = req.header("Auth-API-Token", t);
                } else {
                    req = req.bearer_auth(t);
                }
            }
            if let Some(b) = &body {
                req = if p == Provider::Robot {
                    req.form(&flatten_form(b))
                } else {
                    req.json(b)
                };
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
            let v = body_value(&r.bytes().await?);
            if matches!(st.as_u16(), 401 | 403) {
                return Err(out::err(out::DENIED, format!("{method} {path}: {st} {v}")));
            }
            if st.is_success() {
                return Ok(v);
            }
            if retryable(method, Some(st.as_u16())) && attempt < RETRY_TRIES {
                say!("{method} {path}: {st}; trying again");
                tokio::time::sleep(retry_wait(attempt, retry_after.as_deref())).await;
                continue;
            }
            anyhow::bail!("{method} {path}: {st} {v}");
        }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().map(|c| c.clone()).unwrap_or_default()
    }
}

/// How many tries a retryable provider call gets.
const RETRY_TRIES: u32 = 3;

/// Whether a provider call that failed (`status`: its answer; `None`: no answer) is tried again:
/// only an idempotent one (GET, PUT, DELETE, HEAD), and only when the failure may pass (no
/// answer, 429, 5xx).
pub fn retryable(method: &str, status: Option<u16>) -> bool {
    let idempotent = matches!(method, "GET" | "PUT" | "DELETE" | "HEAD");
    idempotent && status.is_none_or(|s| s == 429 || (500..=599).contains(&s))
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
fn describe(p: Provider, method: &str, path: &str, body: Option<&Value>) -> String {
    let fields: Vec<String> = ["type", "name", "content", "value"]
        .iter()
        .filter_map(|k| body.and_then(|b| b[*k].as_str()).map(String::from))
        .collect();
    if fields.is_empty() {
        format!("{method} {} {path}", p.dir())
    } else {
        format!("{method} {} {path} ({})", p.dir(), fields.join(" "))
    }
}

impl Api {
    /// A read-only `GET` that reports what came back instead of failing on it (`dns check`): the
    /// status (none: no answer, or no credential to send), the body and the error. A fixture
    /// answers 200 when it exists; a dry run reads through like [`Api::call`].
    pub async fn probe(&self, p: Provider, path: &str) -> Probe {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Call {
                provider: p,
                method: "GET".into(),
                path: path.into(),
                body: None,
            });
        let transport = match (&self.transport, &self.reads) {
            (Transport::DryRun, Some(reads)) => reads,
            (t, _) => t,
        };
        match transport {
            Transport::DryRun | Transport::Fixtures { .. } => match self.fixture(p, "GET", path) {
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
                let (basic, bearer) = match self.auth(p) {
                    Ok(creds) => creds,
                    Err(e) if mock.is_none() => {
                        return Probe {
                            status: None,
                            body: Value::Null,
                            error: Some(format!("{e:#}")),
                        }
                    }
                    Err(_) => (None, None),
                };
                // a probe answers within 15 s whatever the client's own timeout is
                let mut req = http
                    .get(call_url(p, mock, path))
                    .timeout(std::time::Duration::from_secs(15));
                if let Some((u, pw)) = basic {
                    req = req.basic_auth(u, Some(pw));
                }
                if let Some(t) = bearer {
                    req = if p == Provider::HetznerDns {
                        req.header("Auth-API-Token", t)
                    } else {
                        req.bearer_auth(t)
                    };
                }
                match req.send().await {
                    Ok(r) => {
                        let status = r.status().as_u16();
                        let body: Value = r.json().await.unwrap_or(Value::Null);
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

/// A provider credential the secrets repo lacks.
fn missing(env: &str, what: &str) -> anyhow::Error {
    out::err(
        out::NOT_CONFIGURED,
        format!("no {env}/{what} in the secrets repo (`azctl secrets set {env}/{what} <value>`)"),
    )
}

/// Robot takes form bodies; lists become `key[]=v`.
fn flatten_form(v: &Value) -> Vec<(String, String)> {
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

// ---- Hetzner Robot: ordering, rescue, reset, rDNS ----------------------------------------------------

/// Robot's products matching `server_type` (`ex-hdd12` matches "EX-HDD12") that are sold in one of
/// `locations` (any case; none: everywhere).
pub async fn order_products(
    api: &Api,
    server_type: &str,
    locations: &[String],
) -> anyhow::Result<Vec<Value>> {
    let products = api
        .call(Provider::Robot, "GET", "/order/server/product", None)
        .await?;
    let wanted = server_type.to_ascii_uppercase().replace('-', "");
    Ok(products
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.get("product").cloned().unwrap_or(p))
        .filter(|p| {
            p["name"]
                .as_str()
                .map(|n| {
                    n.to_ascii_uppercase()
                        .replace(['-', ' '], "")
                        .contains(&wanted)
                })
                .unwrap_or(false)
        })
        .filter(|p| {
            locations.is_empty()
                || p["location"]
                    .as_array()
                    .map(|l| {
                        l.iter().any(|x| {
                            locations.iter().any(|w| {
                                x.as_str()
                                    .map(|x| x.eq_ignore_ascii_case(w))
                                    .unwrap_or(false)
                            })
                        })
                    })
                    .unwrap_or(true)
        })
        .collect())
}

/// Where an order of `product` goes: the first wanted location as the product spells it, else the
/// product's first location.
fn order_location(product: &Value, locations: &[String]) -> String {
    let sold: Vec<String> = product["location"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    match locations.first() {
        Some(w) => sold
            .iter()
            .find(|x| x.eq_ignore_ascii_case(w))
            .cloned()
            .unwrap_or_else(|| w.clone()),
        None => sold.first().cloned().unwrap_or_default(),
    }
}

/// The net amount of a Robot price (`{"net": "104.00", "gross": ...}`, or a plain amount).
pub fn price_of(v: &Value) -> Option<String> {
    v["net"].as_str().or_else(|| v.as_str()).map(String::from)
}

/// `count` times the first of `prices`, two decimals.
pub fn total_of(prices: &[String], count: u32) -> Option<String> {
    let p: f64 = prices.first()?.parse().ok()?;
    Some(format!("{:.2}", p * count as f64))
}

fn product_row(p: &Value) -> Value {
    json!({
        "id": p["id"].as_str().unwrap_or(""),
        "name": p["name"].as_str().unwrap_or(""),
        "price_monthly_net": price_of(&p["price"]),
        "price_setup_net": price_of(&p["price_setup"]),
        "locations": p["location"]
            .as_array()
            .map(|l| l.iter().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>())
            .unwrap_or_default(),
    })
}

/// `block order` as an action: the matching products with their prices, the product and location
/// the order takes, what it costs a month. Reads only (`dry_run`: the plan).
pub async fn block_order_plan(
    api: &Api,
    server_type: &str,
    locations: &[String],
    count: u32,
    uplink_10g: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let matching = order_products(api, server_type, locations).await?;
    let Some(product) = matching.first() else {
        return Err(out::err(
            out::NOT_FOUND,
            format!("no product matches {server_type} in {locations:?}"),
        ));
    };
    let location = order_location(product, locations);
    let name = product["name"].as_str().unwrap_or("").to_string();
    let monthly = price_of(&product["price"]);
    let total = monthly
        .as_ref()
        .and_then(|m| total_of(std::slice::from_ref(m), count));
    let mut a = Action::new(
        "block order",
        dry_run,
        format!(
            "Order {count} x {name} in {location}{} at Hetzner{}",
            if uplink_10g {
                " with the 10G uplink"
            } else {
                ""
            },
            total
                .as_ref()
                .map(|t| format!(", EUR {t} a month net"))
                .unwrap_or_default()
        ),
    );
    a.costs_money = true;
    a.steps.push(format!(
        "{count} Robot order transaction(s) for product {} in {location}, delivered into the rescue system",
        product["id"].as_str().unwrap_or("")
    ));
    a.steps.push(
        "wait for delivery: `azctl hetzner status` lists the servers when they are ready".into(),
    );
    a.steps.push(
        "provision each into a slot of the new block: `azctl node provision <server> --block <b> --slot <n>`"
            .into(),
    );
    if let Some(setup) = price_of(&product["price_setup"]).filter(|p| p != "0.00") {
        a.warnings
            .push(format!("a setup fee of EUR {setup} net per server"));
    }
    a.warnings
        .push("dedicated servers are billed monthly from delivery; cancel with notice".into());
    a.details = json!({
        "server_type": server_type,
        "count": count,
        "locations": locations,
        "uplink_10g": uplink_10g,
        "products": matching.iter().map(product_row).collect::<Vec<_>>(),
        "chosen": {
            "id": product["id"].as_str().unwrap_or(""),
            "name": name,
            "location": location,
            "price_monthly_net": monthly,
        },
        "total_monthly_net": total,
    });
    Ok(a)
}

pub async fn block_order(
    api: &Api,
    server_type: &str,
    locations: &[String],
    count: u32,
    uplink_10g: bool,
    ssh_key: Option<&str>,
    yes: bool,
) -> anyhow::Result<Vec<String>> {
    Ok(
        block_order_tx(api, server_type, locations, count, uplink_10g, ssh_key, yes)
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .collect(),
    )
}

/// Orders `count` servers (after a confirmation): the transactions' ids and statuses.
pub async fn block_order_tx(
    api: &Api,
    server_type: &str,
    locations: &[String],
    count: u32,
    uplink_10g: bool,
    ssh_key: Option<&str>,
    yes: bool,
) -> anyhow::Result<Vec<(String, String)>> {
    let matching = order_products(api, server_type, locations).await?;
    anyhow::ensure!(
        !matching.is_empty(),
        "no product matches {server_type} in {locations:?}"
    );
    say!("{:<12} {:<40} {:<10} locations", "id", "name", "price/mo");
    for p in &matching {
        say!(
            "{:<12} {:<40} {:<10} {}",
            p["id"].as_str().unwrap_or(""),
            p["name"].as_str().unwrap_or(""),
            p["price"]["net"]
                .as_str()
                .unwrap_or(&p["price"].to_string()),
            p["location"]
                .as_array()
                .map(|l| l
                    .iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(","))
                .unwrap_or_default()
        );
    }
    let product = &matching[0];
    let location = order_location(product, locations);
    let addons: Vec<&str> = if uplink_10g {
        vec!["10G_uplink"]
    } else {
        vec![]
    };
    anyhow::ensure!(
        confirm(
            &format!(
                "order {count} x {} in {location}{} (costs money)?",
                product["name"].as_str().unwrap_or(""),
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
    // POST, never retried; a timeout does not say whether Robot placed it)
    let mut p = Progress::new();
    let mut out = Vec::new();
    for i in 1..=count {
        let mut body = json!({"product_id": product["id"], "location": location, "dist": "Rescue system", "lang": "en"});
        if let Some(k) = ssh_key {
            body["authorized_key"] = json!([k]);
        }
        if !addons.is_empty() {
            body["addon"] = json!(addons);
        }
        let r = match api
            .call(
                Provider::Robot,
                "POST",
                "/order/server/transaction",
                Some(body),
            )
            .await
        {
            Ok(r) => r,
            Err(e) => {
                p.next(order_rest_command(
                    server_type,
                    locations,
                    count - i + 1,
                    uplink_10g,
                ));
                return Err(p.fail(order_failed(i, count, e)));
            }
        };
        let Some(id) = r["transaction"]["id"].as_str().map(String::from) else {
            p.next(order_rest_command(
                server_type,
                locations,
                count - i,
                uplink_10g,
            ));
            let e = anyhow::anyhow!("Robot answered without a transaction id: {r}");
            return Err(p.fail(order_failed(i, count, e)));
        };
        let status = r["transaction"]["status"]
            .as_str()
            .unwrap_or("?")
            .to_string();
        say!("transaction {id}: {status}");
        p.did(format!(
            "ordered server {i} of {count}: transaction {id} ({status})"
        ));
        out.push((id, status));
    }
    Ok(out)
}

/// The order for the servers a stopped `block order` did not place.
pub fn order_rest_command(
    server_type: &str,
    locations: &[String],
    left: u32,
    uplink_10g: bool,
) -> String {
    let mut c = format!("azctl block order --type {server_type} --count {left}");
    if !locations.is_empty() {
        c.push_str(&format!(" --locations {}", locations.join(",")));
    }
    if uplink_10g {
        c.push_str(" --uplink-10g");
    }
    c
}

/// The error of order `i` of `count`: it may have been placed (a timeout does not say), so the
/// transactions are looked at before anything is ordered again.
pub fn order_failed(i: u32, count: u32, e: anyhow::Error) -> anyhow::Error {
    e.context(format!(
        "order {i} of {count} failed and may have been placed: look at the transactions (`azctl hetzner status`) before ordering again"
    ))
}

pub async fn transaction_wait(api: &Api, ids: &[String]) -> anyhow::Result<Vec<Value>> {
    let mut out = Vec::new();
    for id in ids {
        let r = api
            .call(
                Provider::Robot,
                "GET",
                &format!("/order/server/transaction/{id}"),
                None,
            )
            .await?;
        out.push(r["transaction"].clone());
    }
    Ok(out)
}

pub async fn robot_servers(api: &Api) -> anyhow::Result<Vec<Value>> {
    let r = api.call(Provider::Robot, "GET", "/server", None).await?;
    Ok(r.as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.get("server").cloned().unwrap_or(s))
        .collect())
}

/// Robot's view of an IP (`GET /ip/{ip}`): its gateway, mask and server.
pub async fn robot_ip(api: &Api, ip: &str) -> anyhow::Result<Value> {
    api.call(Provider::Robot, "GET", &format!("/ip/{ip}"), None)
        .await
}

pub async fn rescue(
    api: &Api,
    server: &str,
    ssh_key_fingerprint: Option<&str>,
) -> anyhow::Result<String> {
    let mut body = json!({"os": "linux"});
    if let Some(k) = ssh_key_fingerprint {
        body["authorized_key"] = json!([k]);
    }
    let r = api
        .call(
            Provider::Robot,
            "POST",
            &format!("/boot/{server}/rescue"),
            Some(body),
        )
        .await?;
    Ok(r["rescue"]["password"].as_str().unwrap_or("").to_string())
}

pub async fn reset(api: &Api, server: &str, hard: bool) -> anyhow::Result<()> {
    let kind = if hard { "hw" } else { "sw" };
    api.call(
        Provider::Robot,
        "POST",
        &format!("/reset/{server}"),
        Some(json!({"type": kind})),
    )
    .await?;
    Ok(())
}

pub async fn rdns_set(api: &Api, ip: &str, ptr: &str) -> anyhow::Result<()> {
    api.call(
        Provider::Robot,
        "PUT",
        &format!("/rdns/{ip}"),
        Some(json!({"ptr": ptr})),
    )
    .await?;
    Ok(())
}

pub async fn cancel_server(api: &Api, server: &str, date: &str) -> anyhow::Result<()> {
    api.call(
        Provider::Robot,
        "POST",
        &format!("/server/{server}/cancellation"),
        Some(json!({"cancellation_date": date})),
    )
    .await?;
    Ok(())
}

// ---- Hetzner Cloud -------------------------------------------------------------------------------------

pub async fn cloud_servers(api: &Api) -> anyhow::Result<Vec<Value>> {
    let r = api.call(Provider::Cloud, "GET", "/servers", None).await?;
    Ok(r["servers"].as_array().cloned().unwrap_or_default())
}

pub async fn cloud_create(
    api: &Api,
    name: &str,
    server_type: &str,
    location: &str,
    image: &str,
    user_data: &str,
) -> anyhow::Result<Value> {
    api.call(Provider::Cloud, "POST", "/servers", Some(json!({"name": name, "server_type": server_type, "location": location, "image": image, "user_data": user_data, "start_after_create": true}))).await
}

pub async fn cloud_reset(api: &Api, id: i64, hard: bool) -> anyhow::Result<()> {
    api.call(
        Provider::Cloud,
        "POST",
        &format!(
            "/servers/{id}/actions/{}",
            if hard { "reset" } else { "reboot" }
        ),
        Some(json!({})),
    )
    .await?;
    Ok(())
}

pub async fn cloud_rescue(api: &Api, id: i64, ssh_keys: &[String]) -> anyhow::Result<String> {
    let r = api
        .call(
            Provider::Cloud,
            "POST",
            &format!("/servers/{id}/actions/enable_rescue"),
            Some(json!({"type": "linux64", "ssh_keys": ssh_keys})),
        )
        .await?;
    api.call(
        Provider::Cloud,
        "POST",
        &format!("/servers/{id}/actions/reset"),
        Some(json!({})),
    )
    .await?;
    Ok(r["root_password"].as_str().unwrap_or("").to_string())
}

// ---- Cloudflare: pools, monitors, load balancers, DNS; Hetzner DNS for the failover domain ------------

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
    block: &azlin_proto::control::Block,
    nodes: &[azlin_proto::control::Node],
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

/// The failover domain's zone at Hetzner DNS: `hetzner.failover_zone_id`; a secrets repo from
/// before has it as `cloudflare.failover_zone_id` (the old template's place), still read, with a
/// warning. None: the failover domain is not configured.
pub fn failover_zone(cfg: &CtlConfig, env: &str) -> Option<String> {
    if let Some(z) =
        secrets::provider(cfg, env, "hetzner", "failover_zone_id").filter(|z| !z.is_empty())
    {
        return Some(z);
    }
    let old =
        secrets::provider(cfg, env, "cloudflare", "failover_zone_id").filter(|z| !z.is_empty())?;
    say!(
        "warning: {env}/cloudflare.failover_zone_id is read for now; move it: `azctl secrets set \
         {env}/hetzner.failover_zone_id {old}`"
    );
    Some(old)
}

/// Whether the nodes answer on IPv6. No: s3d binds IPv4 only (`0.0.0.0`, s3d/mod.rs) and the Robot
/// firewall is IPv4 (firewall.rs). Until they do, `lb sync` publishes no AAAA record for a node - a
/// client that prefers IPv6 would dial an address nothing listens on - and removes one left from
/// before. Future work: bind `[::]` too, open the firewall for IPv6, then flip this.
pub const NODES_LISTEN_ON_IPV6: bool = false;

/// The node records `lb sync` wants: `(name, type) -> address`, an A record per node with an IPv4
/// and, once [`NODES_LISTEN_ON_IPV6`], an AAAA per node with an IPv6.
pub fn node_records(
    nodes: &[azlin_proto::control::Node],
    domain: &str,
) -> BTreeMap<(String, String), String> {
    node_records_with(nodes, domain, NODES_LISTEN_ON_IPV6)
}

/// [`node_records`] with the IPv6 switch given.
pub fn node_records_with(
    nodes: &[azlin_proto::control::Node],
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
/// `(record id, "<type> <name>")`. Only A and AAAA records of node names (`n<ID>.<domain>`).
pub fn stale_node_records(
    existing: &[Value],
    wanted: &BTreeMap<(String, String), String>,
    domain: &str,
) -> Vec<(String, String)> {
    existing
        .iter()
        .filter_map(|r| {
            let name = r["name"].as_str()?;
            let typ = r["type"].as_str()?;
            let id = r["id"].as_str()?;
            let ours = matches!(typ, "A" | "AAAA") && is_node_name(name, domain);
            let wanted = wanted.contains_key(&(name.to_string(), typ.to_string()));
            (ours && !wanted).then(|| (id.to_string(), format!("{typ} {name}")))
        })
        .collect()
}

/// `azctl lb sync`: Cloudflare matches Turso. One pool per block (origins = the block's nodes, health
/// check `/health` every 60 s), one DNS-only load balancer `b<N>.s3.<zone>` per block (TTL 30), one A
/// record `n<ID>.s3.<zone>` per node (TTL 1 day; no AAAA, [`NODES_LISTEN_ON_IPV6`]), and the same node records on the failover domain at
/// Hetzner DNS when `failover_zone_id` is set. Decommissioned nodes and blocks are removed.
pub async fn lb_sync(api: &Api, ctl: &Ctl, yes: bool) -> anyhow::Result<LbPlan> {
    let zone = secrets::provider(&api.cfg, &api.env, "cloudflare", "zone_id")
        .or_else(|| {
            api.cfg
                .envs
                .get(&api.env)
                .and_then(|e| e.cloudflare_zone.clone())
        })
        .unwrap_or_else(|| "zone".into());
    let account = secrets::provider(&api.cfg, &api.env, "cloudflare", "account_id")
        .unwrap_or_else(|| "account".into());
    let domain = api.cfg.domain(&api.env);
    let blocks = ctl.blocks().await?;
    let nodes = ctl.nodes(None).await?;
    let mut plan = LbPlan {
        creates: vec![],
        updates: vec![],
        deletes: vec![],
    };
    let monitors = api
        .call(
            Provider::Cloudflare,
            "GET",
            &format!("/accounts/{account}/load_balancers/monitors"),
            None,
        )
        .await?;
    let monitor_id = match monitors["result"]
        .as_array()
        .and_then(|a| a.iter().find(|m| m["description"] == "azlin /health"))
    {
        Some(m) => m["id"].as_str().unwrap_or("").to_string(),
        None => {
            plan.creates.push("monitor azlin /health".into());
            let path = format!("/accounts/{account}/load_balancers/monitors");
            let r = api
                .call(Provider::Cloudflare, "POST", &path, Some(monitor_body()))
                .await?;
            r["result"]["id"].as_str().unwrap_or("new").to_string()
        }
    };
    let pools = api
        .call(
            Provider::Cloudflare,
            "GET",
            &format!("/accounts/{account}/load_balancers/pools"),
            None,
        )
        .await?;
    let existing_pools: Vec<Value> = pools["result"].as_array().cloned().unwrap_or_default();
    let records = api
        .call(
            Provider::Cloudflare,
            "GET",
            &format!("/zones/{zone}/dns_records?per_page=500"),
            None,
        )
        .await?;
    let existing_records: Vec<Value> = records["result"].as_array().cloned().unwrap_or_default();
    let lbs = api
        .call(
            Provider::Cloudflare,
            "GET",
            &format!("/zones/{zone}/load_balancers"),
            None,
        )
        .await?;
    let existing_lbs: Vec<Value> = lbs["result"].as_array().cloned().unwrap_or_default();
    let mut wanted_pools = Vec::new();
    // (name, type) -> address: an A record per node (no AAAA while nodes listen on IPv4 only)
    let wanted_records = node_records(&nodes, &domain);
    for b in &blocks {
        let origins = pool_origins(b, &nodes, &domain);
        let pool_name = format!("azlin-{}-{}", api.env, b.name);
        wanted_pools.push(pool_name.clone());
        let body = json!({"name": pool_name, "origins": origins, "monitor": monitor_id, "enabled": true, "minimum_origins": 1, "description": format!("block {}", b.name)});
        match existing_pools.iter().find(|p| p["name"] == pool_name) {
            Some(p) if p["origins"] != body["origins"] => {
                plan.updates.push(format!("pool {pool_name}"));
                api.call(
                    Provider::Cloudflare,
                    "PUT",
                    &format!(
                        "/accounts/{account}/load_balancers/pools/{}",
                        p["id"].as_str().unwrap_or("")
                    ),
                    Some(body),
                )
                .await?;
            }
            Some(_) => {}
            None => {
                plan.creates.push(format!("pool {pool_name}"));
                let r = api
                    .call(
                        Provider::Cloudflare,
                        "POST",
                        &format!("/accounts/{account}/load_balancers/pools"),
                        Some(body),
                    )
                    .await?;
                let pool_id = r["result"]["id"].as_str().unwrap_or("new").to_string();
                let lb_name = format!("{}.{domain}", b.name);
                if !existing_lbs.iter().any(|l| l["name"] == lb_name) {
                    plan.creates.push(format!("load balancer {lb_name}"));
                    api.call(Provider::Cloudflare, "POST", &format!("/zones/{zone}/load_balancers"), Some(json!({"name": lb_name, "default_pools": [pool_id], "fallback_pool": pool_id, "proxied": false, "ttl": 30, "steering_policy": "random"}))).await?;
                }
            }
        }
    }
    for ((name, typ), content) in &wanted_records {
        match existing_records
            .iter()
            .find(|r| r["name"] == *name && r["type"] == *typ)
        {
            Some(r) if r["content"] != *content => {
                plan.updates.push(format!("{typ} {name} -> {content}"));
                api.call(Provider::Cloudflare, "PUT", &format!("/zones/{zone}/dns_records/{}", r["id"].as_str().unwrap_or("")), Some(json!({"type": typ, "name": name, "content": content, "ttl": 86400, "proxied": false}))).await?;
            }
            Some(_) => {}
            None => {
                plan.creates.push(format!("{typ} {name} -> {content}"));
                api.call(Provider::Cloudflare, "POST", &format!("/zones/{zone}/dns_records"), Some(json!({"type": typ, "name": name, "content": content, "ttl": 86400, "proxied": false}))).await?;
            }
        }
    }
    // decommissioned nodes' records, and AAAA records from before NODES_LISTEN_ON_IPV6
    for (id, what) in stale_node_records(&existing_records, &wanted_records, &domain) {
        if confirm(
            &format!("delete DNS record {what} (no node in Turso wants it)?"),
            yes,
        )? {
            plan.deletes.push(format!("record {what}"));
            api.call(
                Provider::Cloudflare,
                "DELETE",
                &format!("/zones/{zone}/dns_records/{id}"),
                None,
            )
            .await?;
        }
    }
    for p in existing_pools.iter().filter(|p| {
        p["name"]
            .as_str()
            .map(|n| {
                n.starts_with(&format!("azlin-{}-", api.env))
                    && !wanted_pools.iter().any(|w| w == n)
            })
            .unwrap_or(false)
    }) {
        let name = p["name"].as_str().unwrap_or("").to_string();
        if confirm(
            &format!("delete pool {name} (block no longer in Turso)?"),
            yes,
        )? {
            plan.deletes.push(format!("pool {name}"));
            api.call(
                Provider::Cloudflare,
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
    // the failover domain at Hetzner DNS (§7.12): node records only, skipped until configured
    if let Some(fz) = failover_zone(&api.cfg, &api.env) {
        let fdomain = failover_domain(&api.cfg, &api.env);
        sync_failover_records(api, &fz, &fdomain, &domain, &wanted_records, &mut plan).await?;
    } else {
        say!(
            "failover domain: not configured ({}/hetzner.failover_zone_id empty); skipped (§7.12)",
            api.env
        );
    }
    Ok(plan)
}

/// A node record's name in the failover zone: `n1.<domain>` is `n1` there.
fn failover_short(name: &str, domain: &str) -> String {
    name.trim_end_matches(&format!(".{domain}")).to_string()
}

/// How many of `wanted` (node records in `domain`, [`node_records`]) the failover zone has with
/// the same address (`dns failover status`), through the configured Hetzner DNS API.
pub async fn failover_records_present(
    api: &Api,
    zone_id: &str,
    domain: &str,
    wanted: &BTreeMap<(String, String), String>,
) -> anyhow::Result<usize> {
    let sets = super::hetzner_dns::zone(api, zone_id).record_sets().await?;
    let have = super::hetzner_dns::by_key(&sets);
    Ok(wanted
        .iter()
        .filter(|((name, typ), content)| {
            have.get(&(failover_short(name, domain), typ.clone()))
                .is_some_and(|s| s.values.iter().any(|v| v == *content))
        })
        .count())
}

/// The node records on the failover domain at Hetzner DNS (§7.12): each of `wanted` (names in
/// `domain`) as `n<ID>` in the zone `zone_id` of `fdomain`, TTL 1 day, one address per name;
/// through the API `hetzner.dns_api` names (legacy or the Cloud API's zones); changes
/// go into `plan`.
pub async fn sync_failover_records(
    api: &Api,
    zone_id: &str,
    fdomain: &str,
    domain: &str,
    wanted: &BTreeMap<(String, String), String>,
    plan: &mut LbPlan,
) -> anyhow::Result<()> {
    let zone = super::hetzner_dns::zone(api, zone_id);
    let sets = zone.record_sets().await?;
    let have = super::hetzner_dns::by_key(&sets);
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

/// `azctl dns rdns`: PTR records for every node IP (Robot for dedicated servers; Cloud servers carry
/// theirs in the server object).
pub async fn rdns(api: &Api, ctl: &Ctl) -> anyhow::Result<u32> {
    let mut n = 0;
    for (ip, ptr) in rdns_records(api, ctl).await? {
        rdns_set(api, &ip, &ptr).await?;
        n += 1;
    }
    Ok(n)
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

/// `azctl hetzner status`: Robot's and Cloud's view next to ours.
#[derive(Debug, Clone, Serialize)]
pub struct StatusDoc {
    pub robot: Vec<RobotServer>,
    pub cloud: Vec<CloudServer>,
    pub robot_error: Option<String>,
    pub cloud_error: Option<String>,
    pub calls: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RobotServer {
    pub server_number: i64,
    pub ip: String,
    pub product: String,
    pub dc: String,
    pub status: String,
    pub cancelled: bool,
    /// The node with this IP, if one is ours.
    pub ours: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CloudServer {
    pub id: i64,
    pub ip: String,
    #[serde(rename = "type")]
    pub server_type: String,
    pub location: String,
    pub status: String,
    pub ours: Option<String>,
}

pub async fn status_doc(api: &Api, ctl: &Ctl) -> anyhow::Result<StatusDoc> {
    let nodes = ctl.nodes(None).await?;
    let ours = |ip: &str| {
        nodes
            .iter()
            .find(|n| n.ipv4.as_deref() == Some(ip))
            .map(|n| n.name.clone())
    };
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let (robot, robot_error) = match robot_servers(api).await {
        Ok(servers) => (
            servers
                .iter()
                .map(|x| RobotServer {
                    server_number: x["server_number"].as_i64().unwrap_or(0),
                    ip: s(&x["server_ip"]),
                    product: s(&x["product"]),
                    dc: s(&x["dc"]),
                    status: s(&x["status"]),
                    cancelled: x["cancelled"].as_bool().unwrap_or(false),
                    ours: ours(x["server_ip"].as_str().unwrap_or("")),
                })
                .collect(),
            None,
        ),
        Err(e) => (Vec::new(), Some(format!("{e:#}"))),
    };
    let (cloud, cloud_error) = match cloud_servers(api).await {
        Ok(servers) => (
            servers
                .iter()
                .map(|x| CloudServer {
                    id: x["id"].as_i64().unwrap_or(0),
                    ip: s(&x["public_net"]["ipv4"]["ip"]),
                    server_type: s(&x["server_type"]["name"]),
                    location: s(&x["datacenter"]["location"]["name"]),
                    status: s(&x["status"]),
                    ours: ours(x["public_net"]["ipv4"]["ip"].as_str().unwrap_or("")),
                })
                .collect(),
            None,
        ),
        Err(e) => (Vec::new(), Some(format!("{e:#}"))),
    };
    Ok(StatusDoc {
        robot,
        cloud,
        robot_error,
        cloud_error,
        calls: api.calls().len(),
    })
}

pub fn status_text(d: &StatusDoc) -> String {
    let mut out = String::new();
    let ours = |o: &Option<String>| o.clone().unwrap_or_else(|| "-".into());
    if d.robot_error.is_none() {
        out.push_str("dedicated (Robot):\n");
        for s in &d.robot {
            out.push_str(&format!(
                "  #{:<8} {:<16} {:<14} {:<8} status {:<10} cancelled {}  ours: {}\n",
                s.server_number,
                s.ip,
                s.product,
                s.dc,
                s.status,
                s.cancelled,
                ours(&s.ours)
            ));
        }
    }
    if d.cloud_error.is_none() {
        out.push_str("cloud:\n");
        for s in &d.cloud {
            out.push_str(&format!(
                "  #{:<8} {:<16} {:<14} {:<8} status {:<10}  ours: {}\n",
                s.id,
                s.ip,
                s.server_type,
                s.location,
                s.status,
                ours(&s.ours)
            ));
        }
    }
    out.push_str(&format!("({} API calls)\n", d.calls));
    out
}

/// `hetzner status` as text (the providers suite reads it).
pub async fn status(api: &Api, ctl: &Ctl) -> anyhow::Result<String> {
    Ok(status_text(&status_doc(api, ctl).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOCK: &str = "http://127.0.0.1:8099";

    fn node(id: i64, ipv4: Option<&str>, ipv6: Option<&str>) -> azlin_proto::control::Node {
        azlin_proto::control::Node {
            id,
            block_id: 1,
            slot: id as u32,
            name: format!("n{id}"),
            sign_pubkey: String::new(),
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
        }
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
        let stale: Vec<String> = stale_node_records(&existing, &wanted, "s3.example")
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(stale, vec!["r2".to_string(), "r3".to_string()]);
    }

    #[test]
    fn a_named_stand_in_server_takes_the_calls_even_in_the_dev_environment() {
        assert_eq!(
            pick_transport(None, Some(format!("{MOCK}/")), false, true),
            Pick::Mock(MOCK.to_string())
        );
        assert_eq!(
            pick_transport(None, Some(MOCK.to_string()), false, false),
            Pick::Mock(MOCK.to_string())
        );
        assert_eq!(
            pick_transport(None, Some(MOCK.to_string()), true, false),
            Pick::DryRun,
            "--dry-run still sends nothing"
        );
        assert_eq!(
            pick_transport(Some("fx".into()), Some(MOCK.to_string()), false, false),
            Pick::Fixtures(PathBuf::from("fx")),
            "recorded fixtures win"
        );
        assert_eq!(
            pick_transport(None, Some("  ".into()), false, true),
            Pick::DryRun
        );
        assert_eq!(pick_transport(None, None, false, false), Pick::Live);
    }

    #[test]
    fn a_dry_run_reads_from_the_live_api_or_the_stand_in_but_the_dev_environment_from_the_fixtures()
    {
        assert_eq!(read_through(None, false), Some(Pick::Live));
        assert_eq!(
            read_through(Some(format!("{MOCK}/")), false),
            Some(Pick::Mock(MOCK.to_string()))
        );
        assert_eq!(
            read_through(Some(MOCK.to_string()), true),
            Some(Pick::Mock(MOCK.to_string())),
            "a named stand-in answers the dev environment's reads too"
        );
        assert_eq!(read_through(None, true), None, "dev: the fixtures answer");
    }

    #[test]
    fn a_robot_price_is_read_from_its_net_amount() {
        assert_eq!(
            price_of(&json!({"net": "104.00", "gross": "123.76"})),
            Some("104.00".into())
        );
        assert_eq!(price_of(&json!("39.00")), Some("39.00".into()));
        assert_eq!(price_of(&Value::Null), None);
        assert_eq!(total_of(&["104.00".to_string()], 3), Some("312.00".into()));
    }

    #[test]
    fn a_stand_in_server_is_asked_under_the_providers_fixture_folder() {
        assert_eq!(
            call_url(Provider::Robot, Some(MOCK), "/order/server/product"),
            "http://127.0.0.1:8099/hetzner-robot/order/server/product"
        );
        assert_eq!(
            call_url(Provider::Cloudflare, Some(MOCK), "/zones/z/dns_records"),
            "http://127.0.0.1:8099/cloudflare/zones/z/dns_records"
        );
        assert_eq!(
            call_url(Provider::Cloud, None, "/servers"),
            "https://api.hetzner.cloud/v1/servers"
        );
    }
}
