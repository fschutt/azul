//! One call over the socket of the runner: `POST /v1/call`, from the proxy. The body, and the one of the answer, is the length of a JSON
//! object as four bytes (the largest first), the object, and after it the raw bytes of a webhook, which are no text.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::pool::{Call, Done, Failure};

/// The most bytes of the JSON of a call, and of the raw body of a webhook.
pub const MOST_INPUT: usize = 1024 * 1024;
/// The most bytes of a whole call.
pub const MOST_CALL: usize = 2 * MOST_INPUT + 64 * 1024;

fn join(value: &Value, raw: &[u8]) -> Vec<u8> {
    let text = value.to_string();
    let mut out = Vec::with_capacity(4 + text.len() + raw.len());
    out.extend_from_slice(&u32::try_from(text.len()).unwrap_or(u32::MAX).to_be_bytes());
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(raw);
    out
}

fn split(bytes: &[u8]) -> Result<(Value, &[u8]), String> {
    let (head, rest) = bytes.split_first_chunk::<4>().ok_or("the call is too short")?;
    let length = u32::from_be_bytes(*head) as usize;
    if length > rest.len() {
        return Err("the call is shorter than it says".to_string());
    }
    let (text, raw) = rest.split_at(length);
    Ok((serde_json::from_slice(text).map_err(|error| format!("the call is not JSON: {error}"))?, raw))
}

/// A call as the runner has read it.
pub struct Asked {
    pub site: String,
    pub version: u64,
    pub name: String,
    pub input: Value,
    pub identity: Value,
    pub headers: Option<Value>,
    pub body: Vec<u8>,
    pub until: Instant,
}

impl Asked {
    /// Reads the body of `POST /v1/call`.
    ///
    /// # Errors
    ///
    /// A sentence for a body that is none.
    pub fn read(bytes: &[u8]) -> Result<Asked, String> {
        let (mut value, raw) = split(bytes)?;
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("the call needs \"{key}\""));
        let (site, name) = (text("site")?, text("name")?);
        let version = value.get("version").and_then(Value::as_u64).ok_or("the call needs \"version\"")?;
        let wait = value.get("wait_ms").and_then(Value::as_u64).unwrap_or(0).min(600_000);
        Ok(Asked {
            site,
            version,
            name,
            input: value.get_mut("input").map_or_else(|| json!({}), Value::take),
            identity: value.get_mut("identity").map_or_else(|| json!({}), Value::take),
            headers: value.get_mut("headers").map(Value::take),
            body: raw.to_vec(),
            until: Instant::now() + Duration::from_millis(wait),
        })
    }

    #[must_use]
    pub fn call(&self) -> Call<'_> {
        Call { site: &self.site, version: self.version, name: &self.name, input: &self.input, identity: &self.identity, hook: self.headers.as_ref().map(|headers| (headers, self.body.as_slice())), until: self.until }
    }
}

/// The body of `POST /v1/call` for a call.
#[must_use]
pub fn write_call(call: &Call<'_>) -> Vec<u8> {
    let wait = u64::try_from(call.until.saturating_duration_since(Instant::now()).as_millis()).unwrap_or(u64::MAX);
    let mut value = json!({ "site": call.site, "version": call.version, "name": call.name, "input": call.input, "identity": call.identity, "wait_ms": wait });
    if let Some((headers, _)) = call.hook {
        value["headers"] = headers.clone();
    }
    join(&value, call.hook.map_or(&[], |(_, body)| body))
}

/// The answer to `POST /v1/call`.
#[must_use]
pub fn write_result(result: &Result<Done, Failure>) -> Vec<u8> {
    match result {
        Ok(done) => join(&json!({ "answer": done.answer, "cold": done.cold, "waited_ms": done.waited_ms, "ran_ms": done.ran_ms }), &done.body),
        Err(failure) => {
            let mut value = json!({ "error": failure.word() });
            match failure {
                Failure::Busy { retry_after_s } => value["retry_after"] = json!(retry_after_s),
                Failure::No(text) | Failure::Failed(text) => value["message"] = json!(text),
                _ => {}
            }
            join(&value, &[])
        }
    }
}

/// Reads what [`write_result`] wrote.
///
/// # Errors
///
/// A sentence for bytes that are no answer.
pub fn read_result(bytes: &[u8]) -> Result<Result<Done, Failure>, String> {
    let (mut value, raw) = split(bytes)?;
    let number = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
    let message = || value.get("message").and_then(Value::as_str).unwrap_or_default().to_string();
    let failure = match value.get("error").and_then(Value::as_str) {
        None => {
            let (waited_ms, ran_ms) = (number("waited_ms"), number("ran_ms"));
            let cold = value.get("cold").and_then(Value::as_bool).unwrap_or(false);
            return Ok(Ok(Done { answer: value.get_mut("answer").map_or(Value::Null, Value::take), body: raw.to_vec(), cold, waited_ms, ran_ms }));
        }
        Some("gone") => Failure::Gone,
        Some("busy") => Failure::Busy { retry_after_s: number("retry_after").max(1) },
        Some("timeout") => Failure::Timeout,
        Some("memory") => Failure::Memory,
        Some("too-large") => Failure::TooLarge,
        Some("no") => Failure::No(message()),
        Some("secret") => Failure::Secret,
        Some(_) => Failure::Failed(message()),
    };
    Ok(Err(failure))
}

#[cfg(test)]
#[path = "wire_test.rs"]
mod tests;
