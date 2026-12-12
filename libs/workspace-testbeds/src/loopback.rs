//! A `Transport` that speaks real HTTP over a real socket to the loopback, and nothing else.
//!
//! The virtual network ([`crate::net`]) has no sockets: it shows that the app's calls are right.
//! This one shows that the bytes on the wire are right too: the signing service of the local stack
//! is a real server (`azworkspace-signer dev`), and the app's `HttpSigner` reaches it through here.
//! The same type serves the provider simulators when they listen on a port.
//!
//! What it does: HTTP/1.1, one request per connection (`Connection: close`), the limits of the
//! call (the overall time, the cap of the answer). What it does not do, on purpose: TLS, redirects,
//! proxies, a host that is not the loopback. An address with `https` or with a host outside
//! `127.0.0.1`, `[::1]` and `localhost` is refused before a socket is opened, so that a test
//! configuration that points at the real internet cannot be run by mistake.
//!
//! One exception, which is the point of the local stack: a host name that was routed
//! ([`LoopbackTransport::with_route`]) goes to the loopback address it was routed to, over plain
//! http, whatever its scheme says. The app then asks `https://api.cloudflare.com/...` as it does
//! in production, and the call reaches the simulator on a port of this machine; the `Host` header
//! carries the name, so that a simulator that serves several hosts tells them apart.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};

use azul_storage::transport::{HttpCall, HttpReply, Transport};

/// The most bytes of the head (status line and headers) of an answer.
const MAX_HEAD: usize = 32 * 1024;

/// The HTTP client of the local stack.
#[derive(Clone, Debug, Default)]
pub struct LoopbackTransport {
    /// Host names (lower case, no port) and the loopback address each one goes to.
    routes: Vec<(String, SocketAddr)>,
}

impl LoopbackTransport {
    /// A client for the loopback, with no routed names.
    #[must_use]
    pub fn new() -> LoopbackTransport {
        LoopbackTransport::default()
    }

    /// Sends the calls to `host` (a name, as it is written in the address) to `address`, which
    /// must be on the loopback. A second route for a name replaces the first.
    ///
    /// # Errors
    ///
    /// `address` is not a loopback address.
    pub fn with_route(mut self, host: &str, address: SocketAddr) -> Result<LoopbackTransport, String> {
        if !address.ip().is_loopback() {
            return Err(format!("{host} is routed to {address}, which is not the loopback"));
        }
        let host = host.to_ascii_lowercase();
        self.routes.retain(|(h, _)| *h != host);
        self.routes.push((host, address));
        Ok(self)
    }

    fn route(&self, host: &str) -> Option<SocketAddr> {
        let host = host.to_ascii_lowercase();
        self.routes.iter().find(|(h, _)| *h == host).map(|(_, a)| *a)
    }
}

/// Whether `host` (without a port) is a loopback name.
fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "[::1]" | "localhost")
}

/// The `Host` header, the socket address and the request target of an address: a routed name
/// (any scheme), or an `http://` address on the loopback.
fn split_target(url: &str, transport: &LoopbackTransport) -> Result<(String, Vec<SocketAddr>, String), String> {
    let (scheme, rest) = url.split_once("://").ok_or_else(|| format!("not an address: {url}"))?;
    let (authority, target) = match rest.find(['/', '?']) {
        Some(at) => (&rest[..at], rest[at..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err(format!("not an address: {url}"));
    }
    let target = if target.starts_with('?') { format!("/{target}") } else { target };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => (host, Some(port)),
        _ => (authority, None),
    };
    if let Some(address) = transport.route(host) {
        return Ok((authority.to_string(), vec![address], target));
    }
    if scheme != "http" {
        return Err(format!("only http to the loopback, or a routed name: {url}"));
    }
    if !is_loopback_host(&host.to_ascii_lowercase()) {
        return Err(format!("not the loopback and not routed: {host}"));
    }
    let with_port = format!("{host}:{}", port.unwrap_or("80"));
    // `localhost` may be both 127.0.0.1 and ::1: every loopback address is tried, in order.
    let addresses: Vec<SocketAddr> = with_port.to_socket_addrs().map_err(|e| format!("bad address {authority}: {e}"))?.filter(|a| a.ip().is_loopback()).collect();
    if addresses.is_empty() {
        return Err(format!("no loopback address for {authority}"));
    }
    Ok((authority.to_string(), addresses, target))
}

fn find_head_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|w| w == b"\r\n\r\n")
}

/// The headers of the head: `(name, value)` pairs, the name as sent.
fn parse_head(head: &str) -> Result<(u16, Vec<(String, String)>), String> {
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().unwrap_or_default();
    if !version.starts_with("HTTP/1.") {
        return Err(format!("not an HTTP/1 answer: {}", status_line.chars().take(40).collect::<String>()));
    }
    let status: u16 = parts.next().and_then(|s| s.parse().ok()).ok_or_else(|| "no status in the answer".to_string())?;
    let headers = lines.filter_map(|line| line.split_once(':').map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))).collect();
    Ok((status, headers))
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// Decodes a chunked body that is complete in `raw`.
fn decode_chunked(raw: &[u8], max: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        let line_end = raw[at..].windows(2).position(|w| w == b"\r\n").ok_or("the chunked answer ends early")? + at;
        let size_text = std::str::from_utf8(&raw[at..line_end]).map_err(|_| "a chunk size is not text")?;
        let size = usize::from_str_radix(size_text.split(';').next().unwrap_or_default().trim(), 16).map_err(|_| "a chunk size is not a number")?;
        at = line_end + 2;
        if size == 0 {
            return Ok(out);
        }
        if out.len() as u64 + size as u64 > max {
            return Err(format!("the answer is longer than the allowed {max} bytes"));
        }
        let end = at.checked_add(size).filter(|e| *e <= raw.len()).ok_or("the chunked answer ends early")?;
        out.extend_from_slice(&raw[at..end]);
        at = end + 2;
        if at > raw.len() {
            return Err("the chunked answer ends early".to_string());
        }
    }
}

fn remaining(deadline: Instant) -> Result<Duration, String> {
    deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or_else(|| "timed out".to_string())
}

impl Transport for LoopbackTransport {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let (authority, addresses, target) = split_target(&call.url, self)?;
        let budget = call.budget();
        let deadline = Instant::now() + budget.overall;
        let mut last = String::new();
        let mut connected = None;
        for address in &addresses {
            match TcpStream::connect_timeout(address, remaining(deadline)?) {
                Ok(stream) => {
                    connected = Some(stream);
                    break;
                }
                Err(e) => last = e.to_string(),
            }
        }
        let mut stream = connected.ok_or_else(|| format!("connect failed: {last}"))?;

        let mut request = format!("{} {target} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n", call.method.as_str());
        for (name, value) in &call.headers {
            // A name or value with a line break would add a header of the caller's choosing.
            if name.bytes().chain(value.bytes()).any(|b| b == b'\r' || b == b'\n') {
                return Err("a header with a line break".to_string());
            }
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        if !call.body.is_empty() {
            request.push_str(&format!("Content-Type: {}\r\n", call.content_type));
        }
        request.push_str(&format!("Content-Length: {}\r\n\r\n", call.body.len()));

        stream.set_write_timeout(Some(remaining(deadline)?)).map_err(|e| e.to_string())?;
        stream.write_all(request.as_bytes()).and_then(|()| stream.write_all(&call.body)).map_err(|e| format!("send failed: {e}"))?;

        let cap = budget.max_answer;
        let mut raw = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            stream.set_read_timeout(Some(remaining(deadline)?)).map_err(|e| e.to_string())?;
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => raw.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Err("timed out".to_string()),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset && find_head_end(&raw).is_some() => break,
                Err(e) => return Err(format!("read failed: {e}")),
            }
            if find_head_end(&raw).is_none() && raw.len() > MAX_HEAD {
                return Err("the head of the answer is too long".to_string());
            }
            if raw.len() as u64 > cap.saturating_add(MAX_HEAD as u64) {
                return Err(format!("the answer is longer than the allowed {cap} bytes"));
            }
        }

        let head_end = find_head_end(&raw).ok_or("the answer has no head")?;
        let head = std::str::from_utf8(&raw[..head_end]).map_err(|_| "the head of the answer is not text")?;
        let (status, headers) = parse_head(head)?;
        let body_raw = &raw[head_end + 4..];
        let body = if header(&headers, "transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked")) {
            decode_chunked(body_raw, cap)?
        } else if let Some(length) = header(&headers, "content-length") {
            let length: usize = length.parse().map_err(|_| "a Content-Length that is not a number")?;
            if length as u64 > cap {
                return Err(format!("the answer is longer than the allowed {cap} bytes"));
            }
            if body_raw.len() < length {
                return Err("the answer ends before its Content-Length".to_string());
            }
            body_raw[..length].to_vec()
        } else {
            body_raw.to_vec()
        };
        if body.len() as u64 > cap {
            return Err(format!("the answer is longer than the allowed {cap} bytes"));
        }
        Ok(HttpReply { status, headers, body })
    }
}
