//! The token / account server (§10.1, D37, D54): the same code runs natively (`azctl token`) and as a
//! Cloudflare Worker. It speaks JSON over HTTP, keeps its records in the control database (Hrana) and
//! never sees a payer next to a drive.
//!
//! The HTTP layer is abstract (`Request` / `Response`); the host maps hyper or `worker::Request` to it.

#![forbid(unsafe_code)]
#![allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::large_enum_variant
)]

pub mod blind;
pub mod drives;
pub mod payments;
pub mod tiers;

use std::collections::BTreeMap;
use std::sync::Mutex;

use azlin_proto::hrana::{Client, HttpPost};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const SCHEMA_SQL: &str = include_str!("../../../schema/control.sql");

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub client_ip: Option<String>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    pub fn bearer(&self) -> Option<&str> {
        self.header("authorization").and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })
    }
    pub fn json(&self) -> Value {
        if self.body.is_empty() {
            return json!({});
        }
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
    pub fn query_param(&self, name: &str) -> Option<String> {
        self.query.as_deref()?.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == name).then(|| azlin_proto::sigv4::uri_decode(v).unwrap_or_default())
        })
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(status: u16, v: Value) -> Response {
        Response {
            status,
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("cache-control".into(), "no-store".into()),
            ],
            body: serde_json::to_vec(&v).expect("json"),
        }
    }
    pub fn error(status: u16, code: &str, message: impl Into<String>) -> Response {
        Response::json(status, json!({"error": code, "message": message.into()}))
    }
    pub fn text(status: u16, body: &str, content_type: &str) -> Response {
        Response {
            status,
            headers: vec![("content-type".into(), content_type.into())],
            body: body.as_bytes().to_vec(),
        }
    }
}

pub type ApiResult = Result<Response, Response>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Derives the block secrets (§4.9); from the secrets repo via `ctl secrets push`, or the dev state.
    pub token_master: [u8; 32],
    /// Dev mode: the fake payment provider, `POST /v1/drives` without payment, test vouchers.
    pub dev: bool,
    /// Return long-lived keys for today's AzDrive (`{"type": "keyring"}`), §10.1.
    pub long_lived: bool,
    /// Blind-RSA issuer keys per tier: PEM private keys (one per tier and year, D37).
    #[serde(default)]
    pub issuer_keys: BTreeMap<String, String>,
    /// The public base URL of this server (for `pay_url`).
    #[serde(default)]
    pub base_url: String,
    /// Where the fake provider writes its state when running natively (none in a Worker).
    #[serde(default)]
    pub state_dir: Option<String>,
    /// The issuer year used for new keys.
    #[serde(default = "default_year")]
    pub year: i64,
}

fn default_year() -> i64 {
    2026
}

impl Config {
    /// Native: `state/token.json` holds everything; keys are generated lazily per tier.
    pub fn load_or_create(
        dir: &std::path::Path,
        token_master: [u8; 32],
        dev: bool,
        long_lived: bool,
    ) -> Result<Config, String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let p = dir.join("token.json");
        let mut cfg = if p.exists() {
            serde_json::from_slice::<Config>(&std::fs::read(&p).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?
        } else {
            Config {
                token_master,
                dev,
                long_lived,
                issuer_keys: BTreeMap::new(),
                base_url: String::new(),
                state_dir: None,
                year: default_year(),
            }
        };
        cfg.token_master = token_master;
        cfg.dev = dev;
        cfg.long_lived = long_lived;
        cfg.state_dir = Some(dir.to_string_lossy().to_string());
        cfg.save()?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(d) = &self.state_dir {
            std::fs::write(
                std::path::Path::new(d).join("token.json"),
                serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// Mutable in-memory state: the fake provider's switches and pending checkouts, the issuer keys.
#[derive(Default)]
pub struct State {
    pub fail_next_debit: bool,
    pub issuer_keys: BTreeMap<String, blind::Issuer>,
    /// Checkouts approved after a delay (bank transfer 5 s, non-test IBAN 2 s): `checkout_id -> approve at`.
    pub pending_approvals: BTreeMap<String, i64>,
    pub rate: BTreeMap<String, (i64, u32)>,
}

pub struct Service<H: HttpPost> {
    pub db: Client<H>,
    pub cfg: Mutex<Config>,
    pub state: Mutex<State>,
}

impl<H: HttpPost> Service<H> {
    pub fn new(db: Client<H>, cfg: Config) -> Service<H> {
        let mut st = State::default();
        for (tier, pem) in &cfg.issuer_keys {
            if let Ok(i) = blind::Issuer::from_pem(pem) {
                st.issuer_keys.insert(tier.clone(), i);
            }
        }
        Service {
            db,
            cfg: Mutex::new(cfg),
            state: Mutex::new(st),
        }
    }

    pub fn config(&self) -> Config {
        self.cfg.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub async fn ensure_schema(&self) -> Result<(), String> {
        self.db
            .apply_schema(SCHEMA_SQL)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Periodic work: delayed checkout approvals, recovery-key lockdowns past 48 h.
    pub async fn tick(&self, now: i64) {
        let due: Vec<String> = {
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let due: Vec<String> = st
                .pending_approvals
                .iter()
                .filter(|(_, t)| **t <= now)
                .map(|(id, _)| id.clone())
                .collect();
            for id in &due {
                st.pending_approvals.remove(id);
            }
            due
        };
        for id in due {
            if let Err(e) = payments::approve(self, &id, now).await {
                log_err(&format!(
                    "approve {id}: {}",
                    String::from_utf8_lossy(&e.body)
                ));
            }
        }
        if let Err(e) = drives::finish_pending_lockdowns(self, now).await {
            log_err(&format!("lockdowns: {}", String::from_utf8_lossy(&e.body)));
        }
    }

    /// Signup rate limit per client IP (S1): 20 per 10 minutes.
    fn rate_limited(&self, ip: Option<&str>, now: i64) -> bool {
        let Some(ip) = ip else { return false };
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let e = st.rate.entry(ip.to_string()).or_insert((now, 0));
        if now - e.0 > 600 {
            *e = (now, 0);
        }
        e.1 += 1;
        e.1 > 20
    }

    /// The router (§10.1).
    pub async fn handle(&self, req: Request, now: i64) -> Response {
        let segs: Vec<&str> = req.path.trim_matches('/').split('/').collect();
        let r: ApiResult = match (req.method.as_str(), segs.as_slice()) {
            ("GET", ["v1", "tiers"]) => Ok(Response::json(200, tiers::ladder())),
            ("GET", ["health"]) | ("GET", ["v1", "health"]) => {
                Ok(Response::text(200, "ok\n", "text/plain"))
            }
            ("POST", ["v1", "drives"]) => {
                if self.rate_limited(req.client_ip.as_deref(), now) {
                    Err(Response::error(
                        429,
                        "rate_limited",
                        "too many signups from this address",
                    ))
                } else {
                    drives::create_dev(self, &req, now).await
                }
            }
            ("POST", ["v1", "checkout"]) => payments::create_checkout(self, &req, now).await,
            ("GET", ["v1", "checkout", id]) => payments::get_checkout(self, id, now).await,
            ("POST", ["v1", "checkout", id, "pay"]) => payments::pay(self, id, &req, now).await,
            ("GET", ["v1", "pay", id]) => Ok(payments::pay_page(id)),
            ("POST", ["v1", "webhook", "provider"]) => payments::webhook(self, &req, now).await,
            ("POST", ["v1", "tokens", "issue"]) => blind::issue(self, &req, now).await,
            ("GET", ["v1", "tokens", "keys"]) => blind::keys(self).await,
            ("POST", ["v1", "vouchers", "redeem"]) => {
                payments::redeem_voucher(self, &req, now).await
            }
            ("POST", ["v1", "drives", id, "credentials"]) => {
                drives::refresh(self, id, &req, now).await
            }
            ("GET", ["v1", "drives", id]) => drives::info(self, id, &req, now).await,
            ("POST", ["v1", "drives", id, "members"]) => {
                drives::add_member(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "keys"]) => drives::create_key(self, id, &req, now).await,
            ("DELETE", ["v1", "drives", id, "keys", key]) => {
                drives::revoke_key(self, id, key, &req, now).await
            }
            ("POST", ["v1", "drives", id, "lockdown"]) => {
                drives::lockdown(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "lockdown", "cancel"]) => {
                drives::lockdown_cancel(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "restore"]) => drives::restore(self, id, &req, now).await,
            ("GET", ["v1", "drives", id, "restore", rid]) => {
                drives::restore_status(self, id, rid, &req, now).await
            }
            ("POST", ["v1", "drives", id, "read_only"]) => {
                drives::set_read_only(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "redeem"]) => blind::redeem(self, id, &req, now).await,
            ("POST", ["v1", "drives", id, "recovery"]) => {
                drives::set_recovery(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "diagnostics"]) => {
                drives::diagnostics(self, id, &req, now).await
            }
            ("POST", ["v1", "dev", "fail-next-debit"]) if self.config().dev => {
                let on = req
                    .json()
                    .get("on")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                self.state
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .fail_next_debit = on;
                Ok(Response::json(200, json!({"fail_next_debit": on})))
            }
            ("POST", ["v1", "dev", "tick"]) if self.config().dev => {
                self.tick(now).await;
                Ok(Response::json(200, json!({"ok": true})))
            }
            _ => Err(Response::error(
                404,
                "not_found",
                format!("no route for {} {}", req.method, req.path),
            )),
        };
        match r {
            Ok(r) => r,
            Err(e) => e,
        }
    }
}

pub fn log_err(msg: &str) {
    #[cfg(not(target_family = "wasm"))]
    eprintln!("token: {msg}");
    #[cfg(target_family = "wasm")]
    let _ = msg;
}

pub fn db_err(e: azlin_proto::hrana::HranaError) -> Response {
    log_err(&format!("db: {e}"));
    Response::error(
        503,
        "unavailable",
        "the account database is not reachable; try again",
    )
}

/// The drive token format: `dt_<family>.<generation>.<random>`; only `blake3(token)` is stored.
pub fn token_hash(token: &str) -> String {
    blake3::hash(token.as_bytes()).to_hex().to_string()
}
