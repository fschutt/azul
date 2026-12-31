//! What the tests of the server ask with, and how they read what it answers and what it sent to its database.

use azlin_contract::IDEMPOTENCY_HEADER;
use serde_json::Value;

use crate::tests::Probe;
use crate::{Request, Response};

/// The time of these tests: 6 October 2026, 03:00 UTC.
pub(crate) const T: i64 = 1_791_255_600;

/// An idempotency key, the one of the contract's fixtures.
pub(crate) const KEY: &str = "AAECAwQFBgcICQoLDA0ODw";

pub(crate) fn call(method: &str, path: &str, body: &str) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        query: None,
        headers: Vec::new(),
        body: body.as_bytes().to_vec(),
        client_ip: None,
    }
}

/// The request `r`, named by the key `key`: asked again, it gets the answer of the first time.
pub(crate) fn keyed(mut r: Request, key: &str) -> Request {
    r.headers.push((IDEMPOTENCY_HEADER.into(), key.into()));
    r
}

pub(crate) fn body_of(r: &Response) -> Value {
    serde_json::from_slice(&r.body).unwrap_or_default()
}

/// The first statement that was sent whose SQL starts with `prefix`.
pub(crate) fn statement(probe: &Probe, prefix: &str) -> Option<Value> {
    let begins = |s: &Value| s["sql"].as_str().is_some_and(|sql| sql.starts_with(prefix));
    probe.sent().into_iter().find(begins)
}
