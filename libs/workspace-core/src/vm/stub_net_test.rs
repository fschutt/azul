//! A stand-in transport for the tests of the four providers: it records every call and answers
//! what the test says. The providers' answers here are small documents written from the public API
//! descriptions; the full simulators that keep a ledger are in `azlin-workspace-testbeds`.

use std::sync::Mutex;

use azul_storage::transport::{HttpCall, HttpReply, Method, Transport};
use serde_json::Value;

/// What a test answers for a call.
pub type Answer = Box<dyn Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync>;

/// The stand-in.
pub struct Stub {
    calls: Mutex<Vec<HttpCall>>,
    answer: Answer,
}

impl Stub {
    pub fn new(answer: impl Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync + 'static) -> Stub {
        Stub { calls: Mutex::new(Vec::new()), answer: Box::new(answer) }
    }

    /// Every call so far, oldest first.
    pub fn calls(&self) -> Vec<HttpCall> {
        self.calls.lock().unwrap().clone()
    }

    /// How many calls had this method and this path (without the query).
    pub fn count(&self, method: Method, path: &str) -> usize {
        self.calls().iter().filter(|c| c.method == method && path_of(c) == path).count()
    }

    /// The methods and paths of the calls, in order: `POST /v1/servers`.
    pub fn trail(&self) -> Vec<String> {
        self.calls().iter().map(|c| format!("{} {}", method_name(c.method), path_of(c))).collect()
    }
}

impl Transport for Stub {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        (self.answer)(call)
    }
}

fn method_name(method: Method) -> &'static str {
    match method {
        Method::Get => "GET",
        Method::Post => "POST",
        Method::Put => "PUT",
        Method::Delete => "DELETE",
        Method::Patch => "PATCH",
        _ => "OTHER",
    }
}

/// The path of a call's address: no scheme, no host, no query: `/v1/servers`.
pub fn path_of(call: &HttpCall) -> String {
    let rest = call.url.split_once("://").map_or(call.url.as_str(), |(_, rest)| rest);
    let path = rest.find('/').map_or("", |at| &rest[at..]);
    path.split('?').next().unwrap_or_default().to_string()
}

/// The query of a call's address, without the `?`.
pub fn query_of(call: &HttpCall) -> String {
    call.url.split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default()
}

/// The JSON body of a call, `Null` for none.
pub fn body_of(call: &HttpCall) -> Value {
    serde_json::from_slice(&call.body).unwrap_or(Value::Null)
}

/// One header of a call.
pub fn header_of<'a>(call: &'a HttpCall, name: &str) -> Option<&'a str> {
    call.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// An answer with a JSON body.
pub fn reply(status: u16, body: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: body.to_string().into_bytes() })
}

/// An answer with headers and a JSON body.
pub fn reply_with(status: u16, headers: &[(&str, &str)], body: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: headers.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(), body: body.to_string().into_bytes() })
}

/// An answer with no body.
pub fn empty(status: u16) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: Vec::new() })
}

/// A transport that has no answer at all, as a lost connection.
pub fn lost() -> Result<HttpReply, String> {
    Err("connection reset".to_string())
}
