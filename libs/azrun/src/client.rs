//! The caller side of the socket: one request, one answer. The command line of azrun uses it for `state`, `logs` and the calls, the
//! tests use it for the requests of visitors, and the proxy calls the runner with it.

use std::{
    io::{BufReader, ErrorKind, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

use serde_json::Value;

use crate::{
    http::{self, Framing},
    network::{Network, HEADER},
};

/// The most bytes of an answer that this client reads.
const MAX_ANSWER_BYTES: u64 = 16 * 1024 * 1024;

/// The answer to a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    /// The first header of that name.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        http::header(&self.headers, name)
    }

    /// The body as text (bytes that are no UTF-8 are replaced).
    #[must_use]
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// The body as JSON.
    ///
    /// # Errors
    ///
    /// A sentence when the body is no JSON.
    pub fn json(&self) -> Result<Value, String> {
        serde_json::from_slice(&self.body).map_err(|error| format!("the answer is not JSON: {error}"))
    }
}

/// Sends one request over the socket and reads the whole answer.
///
/// # Errors
///
/// A sentence when the socket cannot be reached, the answer is no HTTP, or the time runs out.
pub fn call(socket: &Path, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8], timeout: Duration) -> Result<Reply, String> {
    call_on(connect(socket)?, socket, method, target, headers, body, timeout)
}

/// Connects to the socket of the runner.
///
/// # Errors
///
/// A sentence when nobody listens there.
pub fn connect(socket: &Path) -> Result<UnixStream, String> {
    UnixStream::connect(socket).map_err(|error| format!("{}: {error} (is azrun running, and are you in its group?)", socket.display()))
}

/// [`call`] on a connection that is there.
///
/// # Errors
///
/// As [`call`]; the request may have arrived.
pub fn call_on(mut stream: UnixStream, socket: &Path, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8], timeout: Duration) -> Result<Reply, String> {
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let mut head = format!("{method} {target} HTTP/1.1\r\nHost: azrun\r\nConnection: close\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() || method == "POST" {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    // A runner that is full answers before it has read the request, and closes: its answer is there all the same.
    let closed = match stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body)) {
        Ok(()) => None,
        Err(error) if matches!(error.kind(), ErrorKind::BrokenPipe | ErrorKind::ConnectionReset) => Some(error),
        Err(error) => return Err(format!("{}: {error}", socket.display())),
    };
    let mut reader = BufReader::new(stream);
    let answer = http::read_answer(&mut reader, 64 * 1024).map_err(|error| match closed {
        Some(closed) => format!("{}: {closed}", socket.display()),
        None => format!("the answer of azrun cannot be read: {error:?}"),
    })?;
    let mut bytes = Vec::new();
    if method != "HEAD" {
        let read = match http::framing(&answer.headers) {
            Ok(Framing::Fixed(length)) if length <= MAX_ANSWER_BYTES => http::copy_fixed(&mut reader, length, &mut bytes),
            Ok(Framing::Fixed(_)) => return Err(format!("the answer is over {} MiB", MAX_ANSWER_BYTES / (1024 * 1024))),
            Ok(Framing::Chunked) => http::read_chunked(&mut reader, MAX_ANSWER_BYTES, &mut bytes).map(|_| ()),
            Ok(Framing::None) => reader.by_ref().take(MAX_ANSWER_BYTES).read_to_end(&mut bytes).map(|_| ()).map_err(http::ReadError::Io),
            Err(why) => return Err(format!("the answer of azrun is not readable: {why}")),
        };
        read.map_err(|error| format!("the body of the answer cannot be read: {error:?}"))?;
    }
    Ok(Reply { status: answer.status, headers: answer.headers, body: bytes })
}

/// A call with a JSON body about a site of `network`.
///
/// # Errors
///
/// As [`call`].
pub fn post_json(socket: &Path, network: &Network, target: &str, body: &str) -> Result<Reply, String> {
    call(socket, "POST", target, &[("Content-Type", "application/json"), (HEADER, network.as_str())], body.as_bytes(), Duration::from_secs(600))
}

/// A GET call about the sites of `network`.
///
/// # Errors
///
/// As [`call`].
pub fn get(socket: &Path, network: &Network, target: &str) -> Result<Reply, String> {
    call(socket, "GET", target, &[(HEADER, network.as_str())], &[], Duration::from_secs(60))
}

/// A GET call about the whole runner: `/v1/health`, or `/v1/state` of every network.
///
/// # Errors
///
/// As [`call`].
pub fn get_of_all(socket: &Path, target: &str) -> Result<Reply, String> {
    call(socket, "GET", target, &[], &[], Duration::from_secs(60))
}

#[cfg(test)]
#[path = "client_test.rs"]
mod tests;
