//! `POST /_azl/fn/NAME`, for the listener: a call of a server function from a page that has no line, and the address of a webhook.
//!
//! A call comes from a page of the site itself (its `Origin`, as for the statements of the database), its body is the JSON object with the
//! fields, and the token of a visitor who is signed in stands in `Authorization`. `Azl-Version` names the version the page is of (the 64
//! hexadecimal digits of its root); without it the live one answers. A webhook comes from anywhere, with any body: the function checks its
//! signature.

use std::{
    io::Read,
    time::{Duration, Instant},
};

use azrun::functions::set::name_ok;
use serde_json::json;

use super::{CallError, Functions};
use crate::{
    relay::{
        route::{same_origin, Head},
        RelayHttpResponse, VisitorClaims,
    },
    server::Shared,
};

/// The folder of the functions on every site that has some.
pub static PATH: &str = "/_azl/fn/";
/// How long a request may wait for its answer. The function has its own time, which is shorter.
const WAIT: Duration = Duration::from_secs(120);
/// The most bytes of one header that a webhook gets.
const MOST_HEADER: usize = 8 * 1024;

fn respond(status: u16, kind: &str, retry_after_s: Option<u64>, body: Vec<u8>) -> RelayHttpResponse {
    let mut headers = vec![("Content-Type".to_string(), kind.to_string()), ("Cache-Control".to_string(), "no-store".to_string()), ("X-Content-Type-Options".to_string(), "nosniff".to_string())];
    if let Some(seconds) = retry_after_s {
        headers.push(("Retry-After".to_string(), seconds.max(1).to_string()));
    }
    RelayHttpResponse { status, headers, body }
}

fn refuse(status: u16, code: &str, message: &str) -> RelayHttpResponse {
    respond(status, "application/json", None, json!({ "error": code, "message": message }).to_string().into_bytes())
}

fn failed(error: &CallError) -> RelayHttpResponse {
    let mut value = json!({ "error": error.code(), "message": error.message() });
    if let Some(seconds) = error.retry_after_s() {
        value["retry_after"] = json!(seconds);
    }
    respond(error.status(), "application/json", error.retry_after_s(), value.to_string().into_bytes())
}

/// The one value of a header; `None` when it is not there, or there twice.
fn header<'a>(head: &Head<'a>, name: &str) -> Option<&'a str> {
    let mut found = head.headers.iter().filter(|(have, _)| have.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim());
    let first = found.next();
    if found.next().is_some() { None } else { first }
}

fn read_body(head: &Head<'_>, body: &mut dyn Read, most: usize) -> Result<Vec<u8>, RelayHttpResponse> {
    let chunked = head.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("Transfer-Encoding"));
    let length = match (chunked, header(head, "Content-Length").and_then(|text| text.parse::<usize>().ok())) {
        (false, Some(length)) if length <= most => length,
        (false, Some(_)) => return Err(failed(&CallError::TooLarge)),
        _ => return Err(refuse(411, "AZ_BAD_REQUEST", "the length of the body is needed")),
    };
    let mut bytes = Vec::with_capacity(length.min(16 * 1024));
    if body.take(length as u64).read_to_end(&mut bytes).is_err() || bytes.len() != length {
        return Err(refuse(408, "AZ_BAD_REQUEST", "the body did not arrive"));
    }
    Ok(bytes)
}

fn root_of(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut root = [0u8; 32];
    for (at, byte) in root.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Some(root)
}

/// The answer to a request below [`PATH`]. `claims` verifies the token of the `Authorization` header, as for the statements.
pub fn answer(shared: &Shared, head: &Head<'_>, body: &mut dyn Read, claims: &dyn Fn(Option<&str>) -> Result<VisitorClaims, (u16, String, String)>) -> RelayHttpResponse {
    let name = head.path.strip_prefix(PATH).filter(|name| name_ok(name));
    let (Some(functions), Some(name)) = (shared.functions(), name) else { return refuse(404, "AZ_NOT_FOUND", "not found") };
    if head.method != "POST" {
        let mut answer = refuse(405, "AZ_METHOD_NOT_ALLOWED", "use POST");
        answer.headers.push(("Allow".to_string(), "POST".to_string()));
        return answer;
    }
    if let Some((wanted, most)) = functions.hook_of(name) {
        return hook(&functions, name, &wanted, most, head, body);
    }
    if !same_origin(head) {
        return refuse(403, "AZ_DENIED_ORIGIN", "the request does not come from a page of this site");
    }
    if !header(head, "Content-Type").is_some_and(|kind| kind.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))) {
        return refuse(415, "AZ_BAD_REQUEST", "the body is JSON");
    }
    let bearer = match header(head, "Authorization") {
        Some(text) => match text.split_once(' ') {
            Some((word, token)) if word.eq_ignore_ascii_case("Bearer") && !token.trim().is_empty() => Some(token.trim()),
            _ => return refuse(401, "AZ_TOKEN", "the token cannot be read"),
        },
        None => None,
    };
    let root = match header(head, "Azl-Version") {
        None => None,
        Some(text) => match root_of(text) {
            Some(root) => Some(root),
            None => return refuse(400, "AZ_BAD_REQUEST", "Azl-Version is no version"),
        },
    };
    let bytes = match read_body(head, body, super::MOST_INPUT) {
        Ok(bytes) => bytes,
        Err(answer) => return answer,
    };
    // A token that does not hold is an error and never a visitor without one: the page then asks for a new one.
    let mut visitor = match claims(bearer) {
        Ok(visitor) => visitor,
        Err((status, code, message)) => return refuse(status, &code, &message),
    };
    visitor.address = head.address;
    match functions.call(root, name, &bytes, &visitor, Instant::now() + WAIT) {
        Ok(answer) => respond(200, "application/json", None, answer),
        Err(error) => failed(&error),
    }
}

fn hook(functions: &Functions, name: &str, wanted: &[String], most: usize, head: &Head<'_>, body: &mut dyn Read) -> RelayHttpResponse {
    let bytes = match read_body(head, body, most) {
        Ok(bytes) => bytes,
        Err(answer) => return answer,
    };
    let headers: Vec<(String, String)> = wanted.iter().filter_map(|wanted| header(head, wanted).filter(|value| value.len() <= MOST_HEADER).map(|value| (wanted.to_ascii_lowercase(), value.to_string()))).collect();
    match functions.hook(name, &headers, &bytes, head.address, Instant::now() + WAIT) {
        Ok(answer) => respond(answer.status, &answer.kind, None, answer.body),
        // The sender tries again after a status of 500 and above; it learns nothing but the status.
        Err(error) => respond(error.status(), "text/plain; charset=utf-8", error.retry_after_s(), error.code().as_bytes().to_vec()),
    }
}

#[cfg(test)]
#[path = "route_test.rs"]
mod tests;
