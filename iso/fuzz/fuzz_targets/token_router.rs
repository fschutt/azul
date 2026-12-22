#![no_main]
//! The token server's router (`Service::handle`): any method, path, query, headers and body - the
//! routes' own words and ids mixed with the fuzzer's text, JSON bodies with the fields the routes
//! read, the dev provider's webhook signed or not, the client's hello - over a control database
//! that answers every statement with no rows. Every request gets an answer with an HTTP status,
//! never a panic (the Worker would drop its isolate).
use std::future::Future;
use std::pin::Pin;

use arbitrary::Arbitrary;
use azlin_proto::hrana::{Client, HttpPost};
use azlin_token::{Config, Request, Service};
use libfuzzer_sys::fuzz_target;
use serde_json::{json, Value};

const NOW: i64 = 1_791_255_600;
const WEBHOOK_SECRET: &str = "fuzz-webhook-secret";

const WORDS: &[&str] = &[
    "v1",
    "tiers",
    "health",
    "drives",
    "recovery",
    "challenge",
    "lookup",
    "checkout",
    "options",
    "pay",
    "surface",
    "abandon",
    "cancel",
    "action",
    "return",
    "fields",
    "stripe",
    "v1.js",
    "_bridge",
    "webhook",
    "provider",
    "tokens",
    "issue",
    "keys",
    "vouchers",
    "redeem",
    "credentials",
    "claim",
    "members",
    "lockdown",
    "shares",
    "accept",
    "restore",
    "read_only",
    "ban",
    "unban",
    "archive",
    "proof",
    "device_keys",
    "recovery_keys",
    "diagnostics",
    "dev",
    "fail-next-debit",
    "tick",
];
const IDS: &[&str] = &[
    "d_x",
    "ck_1",
    "s_1",
    "rk_legacy",
    "AKLLFUZZ",
    "owner",
    "%2e%2e",
    "",
];
const FIELDS: &[&str] = &[
    "perms",
    "expires_days",
    "nonce",
    "signature",
    "key_id",
    "tier",
    "months",
    "method",
    "code",
    "name",
    "on",
    "member",
    "prefix",
    "as_of",
    "checkout",
    "claim_key",
    "messages",
    "drive_id",
    "pubkey",
    "label",
    "statement",
    "country",
    "currency",
    "provider",
    "surface",
    "token",
    "reason",
    "idempotency_key",
    "created_at",
    "kind",
    "checkout_id",
    "amount_cents",
    "id",
    "type",
    "status",
    "mandate_ref",
    "event_id",
];
const METHODS: &[&str] = &["GET", "POST", "DELETE", "PUT", "HEAD", "OPTIONS", "get", ""];

#[derive(Arbitrary, Debug)]
enum Seg {
    Word(u8),
    Id(u8),
    Raw(String),
}

#[derive(Arbitrary, Debug)]
enum Val {
    Null,
    Bool(bool),
    Int(i64),
    Text(String),
    Id(u8),
    List(Vec<String>),
    Object(Vec<(u8, String)>),
}

#[derive(Arbitrary, Debug)]
enum Body {
    Raw(Vec<u8>),
    Json(Vec<(u8, Val)>),
}

#[derive(Arbitrary, Debug)]
struct Call {
    method: u8,
    segs: Vec<Seg>,
    query: Option<String>,
    bearer: Option<String>,
    hello: Option<String>,
    headers: Vec<(String, String)>,
    body: Body,
    ip: Option<String>,
    dev: bool,
    affected: bool,
    signed: bool,
}

fn pick<'a>(list: &[&'a str], i: u8) -> &'a str {
    list[usize::from(i) % list.len()]
}

fn value(v: &Val) -> Value {
    match v {
        Val::Null => Value::Null,
        Val::Bool(b) => json!(b),
        Val::Int(n) => json!(n),
        Val::Text(s) => json!(s),
        Val::Id(i) => json!(pick(IDS, *i)),
        Val::List(l) => json!(l),
        Val::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| (pick(FIELDS, *k).to_string(), json!(v)))
                .collect(),
        ),
    }
}

type Reply<'a> = Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>>;

/// A control database that has no rows: every statement succeeds, an update changes one row or
/// none as the input says.
struct EmptyDb {
    affected: u64,
}

impl EmptyDb {
    fn result(&self) -> Value {
        json!({"cols": [], "rows": [], "affected_row_count": self.affected})
    }
}

impl HttpPost for EmptyDb {
    fn post_json<'a>(&'a self, _: &'a str, _: Option<&'a str>, body: Vec<u8>) -> Reply<'a> {
        let v: Value = serde_json::from_slice(&body).unwrap_or_default();
        let results: Vec<Value> = v["requests"]
            .as_array()
            .map(|reqs| {
                reqs.iter()
                    .map(|r| {
                        let response = match r["type"].as_str() {
                            Some("execute") => json!({"type": "execute", "result": self.result()}),
                            Some("batch") => {
                                let n = r["batch"]["steps"].as_array().map_or(0, Vec::len);
                                let out: Vec<Value> = (0..n).map(|_| self.result()).collect();
                                let errors = vec![Value::Null; n];
                                json!({"type": "batch", "result": {"step_results": out, "step_errors": errors}})
                            }
                            _ => json!({"type": "close"}),
                        };
                        json!({"type": "ok", "response": response})
                    })
                    .collect()
            })
            .unwrap_or_default();
        let answer = serde_json::to_vec(&json!({ "results": results })).unwrap_or_default();
        Box::pin(async move { Ok((200, answer)) })
    }
}

/// Runs a future that never waits (the database answers at once); one that does is dropped.
fn run<F: Future>(f: F) -> Option<F::Output> {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match f.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(v) => Some(v),
        std::task::Poll::Pending => None,
    }
}

fuzz_target!(|call: Call| {
    let cfg = Config {
        token_master: azlin_proto::Secret::new([7u8; 32]),
        token_masters: vec![],
        dev: call.dev,
        long_lived: false,
        drive_mac_required: false,
        money_seal_required: false,
        issuer_keys: Default::default(),
        base_url: "http://127.0.0.1:8081".into(),
        state_dir: None,
        year: 2026,
        webhook_secret: Some(WEBHOOK_SECRET.into()),
        cash: None,
        credits: None,
        credits_ticket_key: None,
    };
    let db = EmptyDb {
        affected: u64::from(call.affected),
    };
    let svc = Service::new(Client::new(db, "http://127.0.0.1:1", None), cfg);
    let path: String = call
        .segs
        .iter()
        .map(|s| match s {
            Seg::Word(i) => pick(WORDS, *i).to_string(),
            Seg::Id(i) => pick(IDS, *i).to_string(),
            Seg::Raw(t) => t.clone(),
        })
        .fold(String::new(), |p, s| p + "/" + &s);
    let body = match &call.body {
        Body::Raw(b) => b.clone(),
        Body::Json(fields) => {
            let o: serde_json::Map<String, Value> = fields
                .iter()
                .map(|(k, v)| (pick(FIELDS, *k).to_string(), value(v)))
                .collect();
            serde_json::to_vec(&Value::Object(o)).unwrap_or_default()
        }
    };
    let mut headers = call.headers.clone();
    if let Some(b) = &call.bearer {
        headers.push(("authorization".into(), format!("Bearer {b}")));
    }
    if let Some(h) = &call.hello {
        headers.push((azlin_contract::CLIENT_HEADER.into(), h.clone()));
    }
    if call.signed {
        let sig = azlin_token::payments::webhook_signature(WEBHOOK_SECRET, &body);
        headers.push((azlin_token::payments::SIGNATURE_HEADER.into(), sig));
    }
    let req = Request {
        method: pick(METHODS, call.method).to_string(),
        path,
        query: call.query.clone(),
        headers,
        body,
        client_ip: call.ip.clone(),
    };
    if let Some(r) = run(svc.handle(req, NOW)) {
        assert!((100..600).contains(&r.status), "status {}", r.status);
    }
});
