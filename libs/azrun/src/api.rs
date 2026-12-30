//! The calls of the proxy to the runner: JSON over HTTP/1.1 on the unix socket, every path under `/v1/`.
//!
//! - `POST /v1/version` announces a version: `{"site":"blog.example.org","version":3,"dir":"/var/lib/azproxy/versions/3-ab12","mode":"live","secrets":{"WP_SECRET":"..."}}`.
//! - `POST /v1/switch`, `POST /v1/stop` and `POST /v1/restart` take `{"site":"HOST","version":3}`.
//! - `POST /v1/pause-jobs` takes the same: the site is paused, and its jobs on a clock and after the start wait. A new version may still be put there, with its jobs before the switch.
//! - `POST /v1/hold-jobs` takes `{"site":"HOST","seconds":60}`: another server of the network runs the jobs on a clock for that time.
//! - `POST /v1/setup` hands over an order of the owner for the setup step of a version ([`crate::setup`]).
//! - `GET /v1/has-files?site=HOST&folder=NAME` says whether a persistent folder of the site holds a file: `{"files":true}`.
//! - `/v1/files` and `/v1/file` are in [`crate::files`].
//! - `POST /v1/functions` announces the server functions of a version ([`crate::functions::set::FunctionSet`]), `POST /v1/functions/stop` ends them, and
//!   `POST /v1/call` runs one call ([`crate::functions::wire`]).
//! - `GET /v1/state` (with `?site=HOST` for one site) is the state of the runner, its sites and versions.
//! - `GET /v1/logs?site=HOST&lines=N` is the last lines of the log of a site as text.
//! - `GET /v1/health` answers `{"ok":true}` while the runner takes calls.
//!
//! - `POST /v1/bring` takes `{"site":"HOST","from":"NETWORK"}`: the files of the site come over from an earlier network of this server
//!   ([`crate::networks::Networks::bring`]).
//!
//! Each call says in the header `X-Azrun-Network` which network it means, and only `/v1/health` and `/v1/state` can be asked without it: then
//! `/v1/state` has the state of every network. A call without the name is refused, never answered for some network.
//!
//! An answer is JSON; a call that could not be done answers `{"error":"a sentence"}` with the status.

use std::{
    io::{BufRead, Write},
    sync::Arc,
};

use serde_json::{json, Value};

use crate::{
    files,
    functions::{set::FunctionSet, wire},
    http::{self, Framing, ReadError, Request},
    network::{Network, HEADER},
    networks::Networks,
    plan::{host_ok, Announce},
    runner::{ApiError, Runner},
    setup::Order,
};

fn write_json(writer: &mut dyn Write, status: u16, value: &Value) {
    let _ = http::write_answer(writer, status, &[("Content-Type", "application/json".to_string())], format!("{value}\n").as_bytes());
}

fn fail(writer: &mut dyn Write, error: &ApiError) {
    write_json(writer, error.status, &json!({ "error": error.text }));
}

/// The body of a call: at most `max` bytes.
fn read_body<R: BufRead>(request: &Request, reader: &mut R, max: usize) -> Result<String, ApiError> {
    String::from_utf8(read_bytes(request, reader, max)?).map_err(|_| ApiError::new(400, "the body of a call is UTF-8 text"))
}

fn read_bytes<R: BufRead>(request: &Request, reader: &mut R, max: usize) -> Result<Vec<u8>, ApiError> {
    let length = match http::framing(&request.headers) {
        Ok(Framing::Fixed(length)) => length,
        Ok(Framing::None) => return Ok(Vec::new()),
        Ok(Framing::Chunked) => return Err(ApiError::new(411, "a call has its length in Content-Length")),
        Err(why) => return Err(ApiError::new(400, why)),
    };
    if length > max as u64 {
        return Err(ApiError::new(413, format!("a call is at most {} KiB", max / 1024)));
    }
    let mut bytes = Vec::new();
    match http::copy_fixed(reader, length, &mut bytes) {
        Ok(()) => {}
        Err(ReadError::Bad(why)) => return Err(ApiError::new(400, why)),
        Err(_) => return Err(ApiError::new(408, "the body of the call did not arrive")),
    }
    Ok(bytes)
}

/// The site and the version of a switch, stop or restart call.
fn target(text: &str) -> Result<(String, u64), ApiError> {
    let value: Value = serde_json::from_str(text).map_err(|error| ApiError::new(400, format!("the call is not JSON: {error}")))?;
    let site = value.get("site").and_then(Value::as_str).ok_or_else(|| ApiError::new(400, "the call needs \"site\": the host of the site"))?;
    if !host_ok(site) {
        return Err(ApiError::new(400, format!("site {site:?} is a host name of lower-case letters, digits, - and .")));
    }
    let version = value.get("version").and_then(Value::as_u64).ok_or_else(|| ApiError::new(400, "the call needs \"version\": the number of the version"))?;
    Ok((site.to_string(), version))
}

fn route<R: BufRead>(runner: &Arc<Runner>, request: &Request, reader: &mut R) -> Result<Result<Value, String>, ApiError> {
    let path = request.path();
    let is_post = request.method == "POST";
    let is_get = request.method == "GET" || request.method == "HEAD";
    let max = runner.context().limits.call_bytes;
    match path {
        "/v1/state" if is_get => runner.state(request.query_value("site")).map(Ok),
        "/v1/logs" if is_get => {
            let site = request.query_value("site").ok_or_else(|| ApiError::new(400, "the call needs ?site=HOST"))?;
            let lines = request.query_value("lines").map_or(Ok(100), |text| text.parse::<usize>().map_err(|_| ApiError::new(400, "lines is a number")))?.clamp(1, 1000);
            runner.logs(site, lines).map(|list| Err(list.join("\n")))
        }
        "/v1/version" if is_post => {
            let text = read_body(request, reader, max)?;
            let announce = Announce::from_json(&text).map_err(|why| ApiError::new(400, why))?;
            runner.announce(&announce).map(Ok)
        }
        "/v1/hold-jobs" | "/v1/pause-jobs" if is_post => {
            let text = read_body(request, reader, max)?;
            let value: Value = serde_json::from_str(&text).map_err(|error| ApiError::new(400, format!("the call is not JSON: {error}")))?;
            let site = value.get("site").and_then(Value::as_str).ok_or_else(|| ApiError::new(400, "the call needs \"site\": the host of the site"))?;
            let seconds = value.get("seconds").and_then(Value::as_u64).ok_or_else(|| ApiError::new(400, "the call needs \"seconds\""))?;
            if path == "/v1/pause-jobs" {
                return Ok(Ok(runner.pause_jobs(site, seconds)));
            }
            runner.hold_jobs(site, seconds).map(Ok)
        }
        "/v1/setup" if is_post => {
            let text = read_body(request, reader, max)?;
            runner.set_up(Order::from_json(&text).map_err(|why| ApiError::new(400, why))?).map(Ok)
        }
        "/v1/functions" if is_post => {
            let text = read_body(request, reader, max)?;
            runner.announce_functions(FunctionSet::from_json(&text).map_err(|why| ApiError::new(400, why))?).map(Ok)
        }
        "/v1/switch" | "/v1/stop" | "/v1/restart" | "/v1/functions/stop" if is_post => {
            let text = read_body(request, reader, max)?;
            let (site, version) = target(&text)?;
            match path {
                "/v1/functions/stop" => runner.stop_functions(&site, version),
                "/v1/switch" => runner.switch(&site, version),
                "/v1/stop" => runner.stop_version(&site, version),
                _ => runner.restart_version(&site, version),
            }
            .map(Ok)
        }
        "/v1/has-files" if is_get => {
            let (site, folder) = request.query_value("site").zip(request.query_value("folder")).ok_or_else(|| ApiError::new(400, "the call needs site= and folder="))?;
            runner.has_files(site, folder).map(Ok)
        }
        "/v1/health" | "/v1/state" | "/v1/logs" | "/v1/has-files" => Err(ApiError::new(405, format!("{path} is called with GET"))),
        "/v1/version" | "/v1/switch" | "/v1/stop" | "/v1/restart" | "/v1/hold-jobs" | "/v1/pause-jobs" | "/v1/setup" | "/v1/functions" | "/v1/functions/stop" | "/v1/call" => Err(ApiError::new(405, format!("{path} is called with POST"))),
        _ => Err(ApiError::new(404, format!("{path} is no call of azrun: the calls are /v1/version, /v1/switch, /v1/stop, /v1/restart, /v1/hold-jobs, /v1/pause-jobs, /v1/setup, /v1/has-files, /v1/files, /v1/file, /v1/bring, /v1/functions, /v1/functions/stop, /v1/call, /v1/state, /v1/logs and /v1/health"))),
    }
}

/// The network that a request names.
///
/// # Errors
///
/// 400 for a request without the header, or with one that is no name of a network.
pub fn network_of(request: &Request) -> Result<Network, ApiError> {
    let name = request.header(HEADER).ok_or_else(|| ApiError::new(400, format!("the request has no {HEADER} header: it says which network of this server the site is in")))?;
    Network::parse(name).ok_or_else(|| ApiError::new(400, format!("{HEADER} is the name of the folder of a network, as azrun state shows it")))
}

/// Answers one call, for the network that it names. Returns whether the body of the call was read to its end.
pub fn handle<R: BufRead>(networks: &Arc<Networks>, request: &Request, reader: &mut R, writer: &mut dyn Write) -> bool {
    let is_get = request.method == "GET" || request.method == "HEAD";
    let of_all = match request.path() {
        "/v1/health" if is_get => Some(Ok(json!({ "ok": true, "program": "azrun", "version": crate::VERSION }))),
        "/v1/state" if is_get && request.header(HEADER).is_none() && request.query_value("site").is_none() => Some(networks.state()),
        "/v1/bring" => Some(if request.method == "POST" { bring(networks, request, reader) } else { Err(ApiError::new(405, "/v1/bring is called with POST")) }),
        _ => None,
    };
    let done = match of_all {
        Some(done) => done,
        None => match network_of(request).and_then(|network| networks.of(&network)) {
            Ok(runner) => return in_network(&runner, request, reader, writer),
            Err(error) => Err(error),
        },
    };
    match done {
        Ok(value) => {
            write_json(writer, 200, &value);
            true
        }
        Err(error) => {
            fail(writer, &error);
            false
        }
    }
}

fn bring<R: BufRead>(networks: &Arc<Networks>, request: &Request, reader: &mut R) -> Result<Value, ApiError> {
    let to = network_of(request)?;
    let text = read_body(request, reader, networks.limits().call_bytes)?;
    let value: Value = serde_json::from_str(&text).map_err(|error| ApiError::new(400, format!("the call is not JSON: {error}")))?;
    let site = value["site"].as_str().ok_or_else(|| ApiError::new(400, "the call needs \"site\": the host of the site"))?;
    let from = value["from"].as_str().and_then(Network::parse).ok_or_else(|| ApiError::new(400, "the call needs \"from\": the name of the folder of the network that the files are in"))?;
    networks.bring(&to, &from, site).map(|stands| stands.to_json())
}

/// Answers a call for one network.
fn in_network<R: BufRead>(runner: &Arc<Runner>, request: &Request, reader: &mut R, writer: &mut dyn Write) -> bool {
    if request.path() == "/v1/call" && request.method == "POST" {
        let asked = read_bytes(request, reader, wire::MOST_CALL).and_then(|bytes| wire::Asked::read(&bytes).map_err(|why| ApiError::new(400, why)));
        return match asked {
            Ok(asked) => {
                let result = runner.call_function(&asked.call());
                let _ = http::write_answer(writer, 200, &[("Content-Type", "application/octet-stream".to_string())], &wire::write_result(&result));
                true
            }
            Err(error) => {
                fail(writer, &error);
                false
            }
        };
    }
    if files::is_call(request.path()) {
        return files::handle(runner, request, reader, writer, runner.file_numbers());
    }
    match route(runner, request, reader) {
        Ok(Ok(value)) => {
            write_json(writer, 200, &value);
            true
        }
        Ok(Err(text)) => {
            let _ = http::write_answer(writer, 200, &[("Content-Type", "text/plain; charset=utf-8".to_string())], format!("{text}\n").as_bytes());
            true
        }
        Err(error) => {
            fail(writer, &error);
            false
        }
    }
}

#[cfg(test)]
#[path = "api_test.rs"]
mod tests;
