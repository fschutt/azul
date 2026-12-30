//! A small HTTP/1.1 server on the standard library, for the signer and for the simulators of the
//! testbeds. It does what these services need and nothing else: one request per connection
//! (`Connection: close`), `Content-Length` bodies, no chunked bodies, no TLS (production puts a
//! TLS terminator in front, the local stack is plain http on the loopback), no keep-alive.
//!
//! Every input has a cap and a clock: the head of a request is at most 8 KiB with at most 64
//! headers, the body at most [`ServerConfig::max_body`], a connection is read for at most the
//! I/O timeout per read and three times that overall, and at most [`ServerConfig::max_connections`]
//! connections are served at once (the next gets a 503). A slow or hostile client costs one
//! thread for a few seconds, not the service.

use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The head of a request: the request line and the headers.
const MAX_HEAD_BYTES: usize = 8 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_TARGET_BYTES: usize = 2048;

/// One request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// `GET`, `POST`, ...
    pub method: String,
    /// The path, without the query.
    pub path: String,
    /// The text after `?`, may be empty.
    pub query: String,
    /// The headers, names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Who sent it: the address of the peer, or what the configured header of a front proxy says.
    pub client: String,
}

impl Request {
    /// The first header of this name (compared without case).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// One answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// An answer with a body of this type.
    #[must_use]
    pub fn bytes(status: u16, content_type: &str, body: Vec<u8>) -> Response {
        Response { status, headers: vec![("Content-Type".to_string(), content_type.to_string())], body }
    }

    /// A JSON answer.
    #[must_use]
    pub fn json(status: u16, value: &serde_json::Value) -> Response {
        Response::bytes(status, "application/json", value.to_string().into_bytes())
    }

    /// This answer with one more header.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: &str) -> Response {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

/// What answers the requests.
pub trait Handler: Send + Sync {
    /// The answer to `request`; `now_secs` is the time in seconds since the epoch.
    fn handle(&self, request: &Request, now_secs: u64) -> Response;
}

/// The knobs of the server.
#[derive(Clone, Debug)]
pub struct ServerConfig {
    /// The most bytes of a body: 16 KiB.
    pub max_body: usize,
    /// The most connections served at the same time: 64.
    pub max_connections: usize,
    /// The time one read or write may take: 5 seconds.
    pub io_timeout: Duration,
    /// The header in which a proxy in front puts the address of the client (`Fly-Client-IP`);
    /// `None`: the peer address is the client. A value that is no address, or a header that is there twice, counts for the peer: a proxy
    /// that only adds to the header of the client would else let the client choose the name it is counted by.
    pub client_header: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> ServerConfig {
        ServerConfig { max_body: 16 * 1024, max_connections: 64, io_timeout: Duration::from_secs(5), client_header: None }
    }
}

/// Why a request could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// The peer was too slow or went away.
    Closed,
    /// The head is not a request, or a number in it is not a number: 400.
    Malformed,
    /// The head is longer than 8 KiB or has more than 64 headers: 431.
    HeadTooLarge,
    /// The body is longer than the cap: 413.
    BodyTooLarge,
    /// A body that is not `Content-Length` (chunked, ...): 501.
    NotSupported,
}

impl ReadError {
    /// The status of the answer, `None` when nobody is listening any more.
    #[must_use]
    pub fn status(self) -> Option<u16> {
        match self {
            ReadError::Closed => None,
            ReadError::Malformed => Some(400),
            ReadError::HeadTooLarge => Some(431),
            ReadError::BodyTooLarge => Some(413),
            ReadError::NotSupported => Some(501),
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Reads one request from `reader`. `deadline` is the moment after which the read gives up.
///
/// # Errors
///
/// See [`ReadError`].
pub fn read_request(reader: &mut impl Read, config: &ServerConfig, peer: &str, deadline: Instant) -> Result<Request, ReadError> {
    let mut buffer: Vec<u8> = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 2048];
    let head_end = loop {
        if let Some(at) = find(&buffer, b"\r\n\r\n") {
            break at;
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return Err(ReadError::HeadTooLarge);
        }
        if Instant::now() >= deadline {
            return Err(ReadError::Closed);
        }
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(ReadError::Closed),
            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
        }
    };
    if head_end > MAX_HEAD_BYTES {
        return Err(ReadError::HeadTooLarge);
    }
    let head = std::str::from_utf8(&buffer[..head_end]).map_err(|_| ReadError::Malformed)?;
    let mut lines = head.split("\r\n");
    let request_line = lines.next().ok_or(ReadError::Malformed)?;
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(ReadError::Malformed);
    };
    if !version.starts_with("HTTP/1.") || method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(ReadError::Malformed);
    }
    if target.len() > MAX_TARGET_BYTES || !target.starts_with('/') || !target.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(ReadError::Malformed);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));

    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if headers.len() >= MAX_HEADERS {
            return Err(ReadError::HeadTooLarge);
        }
        let (name, value) = line.split_once(':').ok_or(ReadError::Malformed)?;
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err(ReadError::Malformed);
        }
        headers.push((name.to_ascii_lowercase(), value.trim().to_string()));
    }
    if headers.iter().any(|(n, _)| n == "transfer-encoding") {
        return Err(ReadError::NotSupported);
    }
    let length = match headers.iter().find(|(n, _)| n == "content-length") {
        None => 0,
        Some((_, value)) => value.parse::<usize>().map_err(|_| ReadError::Malformed)?,
    };
    if length > config.max_body {
        return Err(ReadError::BodyTooLarge);
    }

    let mut body: Vec<u8> = buffer[head_end + 4..].to_vec();
    if body.len() > length {
        body.truncate(length);
    }
    while body.len() < length {
        if Instant::now() >= deadline {
            return Err(ReadError::Closed);
        }
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(ReadError::Closed),
            Ok(n) => {
                let take = n.min(length - body.len());
                body.extend_from_slice(&chunk[..take]);
            }
        }
    }

    let client = config.client_header.as_deref().and_then(|name| client_in(&headers, name)).unwrap_or_else(|| peer.to_string());
    Ok(Request { method: method.to_string(), path: path.to_string(), query: query.to_string(), headers, body, client })
}

/// The client that the header `name` gives: an IPv4 address as it is, an IPv6 address by its /64, which one connection at home has whole.
fn client_in(headers: &[(String, String)], name: &str) -> Option<String> {
    let mut values = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim());
    let (Some(value), None) = (values.next(), values.next()) else { return None };
    match value.parse::<IpAddr>().ok()?.to_canonical() {
        IpAddr::V4(ip) => Some(ip.to_string()),
        IpAddr::V6(ip) => {
            let [a, b, c, d, ..] = ip.segments();
            Some(format!("{}/64", Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0)))
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

/// Writes `response`. `head_only`: the answer to a HEAD request (the headers say how long the
/// body would be, and no body follows).
///
/// # Errors
///
/// The peer is gone.
pub fn write_response(writer: &mut impl Write, response: &Response, head_only: bool) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {} {}\r\n", response.status, reason(response.status));
    for (name, value) in &response.headers {
        // A header with a line break would split the answer: drop it.
        if name.contains(['\r', '\n']) || value.contains(['\r', '\n']) {
            continue;
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", response.body.len()));
    writer.write_all(head.as_bytes())?;
    if !head_only {
        writer.write_all(&response.body)?;
    }
    writer.flush()
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn serve_one(mut stream: TcpStream, peer: SocketAddr, handler: &dyn Handler, config: &ServerConfig) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(config.io_timeout));
    let _ = stream.set_write_timeout(Some(config.io_timeout));
    let deadline = Instant::now() + config.io_timeout * 3;
    let peer_text = peer.ip().to_string();
    match read_request(&mut stream, config, &peer_text, deadline) {
        Ok(request) => {
            let response = handler.handle(&request, now_secs());
            let _ = write_response(&mut stream, &response, request.method == "HEAD");
        }
        Err(why) => {
            if let Some(status) = why.status() {
                let _ = write_response(&mut stream, &Response::bytes(status, "text/plain", Vec::new()), false);
            }
        }
    }
}

/// A running server. Dropping it stops it.
pub struct Server {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Server {
    /// Serves `handler` on `listener` in a thread of its own.
    ///
    /// # Errors
    ///
    /// The listener has no local address, or cannot be made non-blocking.
    pub fn start(listener: TcpListener, handler: Arc<dyn Handler>, config: ServerConfig) -> io::Result<Server> {
        let address = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let flag = stop.clone();
        let join = thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, peer)) => {
                        if active.fetch_add(1, Ordering::SeqCst) >= config.max_connections {
                            active.fetch_sub(1, Ordering::SeqCst);
                            let mut stream = stream;
                            let _ = stream.set_write_timeout(Some(config.io_timeout));
                            let _ = write_response(&mut stream, &Response::bytes(503, "text/plain", Vec::new()).with_header("Retry-After", "1"), false);
                            continue;
                        }
                        let handler = handler.clone();
                        let config = config.clone();
                        let active = active.clone();
                        thread::spawn(move || {
                            serve_one(stream, peer, &*handler, &config);
                            active.fetch_sub(1, Ordering::SeqCst);
                        });
                    }
                    Err(_) => thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Ok(Server { address, stop, join: Some(join) })
    }

    /// The address it listens on (the port when it was started with port 0).
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Stops accepting; the connections in flight finish.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}
