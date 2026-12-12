//! A small HTTP/1.1 client for the loopback address of Stalwart: one request, one connection,
//! plain text. It reads what a server sends as untrusted bytes: every size is capped before
//! memory is reserved, every read has a timeout, and no byte of a head or a chunk is indexed by a
//! number that was read from the wire.
//!
//! It refuses every address that is not on this computer: a password goes over this connection.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream},
    time::Duration,
};

/// The head of an answer (status line and headers) may be this long.
pub const MAX_HEAD_BYTES: usize = 64 * 1024;
/// How long a connection may take to come up.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Why a request did not get an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpError {
    /// The URL is not `http://<loopback address>[:port]/...`.
    NotLoopback,
    /// The address could not be reached.
    Connect(String),
    /// The connection broke or timed out while sending or reading.
    Io(String),
    /// The server's answer is not HTTP/1.x as this client reads it (the reason).
    Protocol(&'static str),
    /// The answer is over its cap (the cap).
    TooLarge(usize),
}

impl HttpError {
    /// A stable code.
    #[must_use]
    pub fn code(&self) -> String {
        match self {
            HttpError::NotLoopback => "not-loopback".to_string(),
            HttpError::Connect(_) => "connect".to_string(),
            HttpError::Io(_) => "io".to_string(),
            HttpError::Protocol(why) => format!("protocol:{why}"),
            HttpError::TooLarge(max) => format!("too-large:{max}"),
        }
    }
}

/// The answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    /// The first header of this name (compared without case).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// A URL split into what a request needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub addr: SocketAddr,
    /// The `Host` header value.
    pub host: String,
    /// The path and query, starting with `/`.
    pub path: String,
}

/// Splits `http://127.0.0.1:8080/path?q`. Only a loopback IP address or `localhost` is accepted.
///
/// # Errors
///
/// [`HttpError::NotLoopback`] for anything else.
pub fn parse_url(url: &str) -> Result<Target, HttpError> {
    let rest = url.strip_prefix("http://").ok_or(HttpError::NotLoopback)?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let tail = tail.split('#').next().unwrap_or("");
    let path = if tail.is_empty() {
        "/".to_string()
    } else if tail.starts_with('?') {
        format!("/{tail}")
    } else {
        tail.to_string()
    };
    if authority.contains('@') || authority.is_empty() {
        return Err(HttpError::NotLoopback);
    }
    let (host_text, port) = if let Some(inner) = authority.strip_prefix('[') {
        let (host, after) = inner.split_once(']').ok_or(HttpError::NotLoopback)?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse::<u16>().map_err(|_| HttpError::NotLoopback)?,
            None if after.is_empty() => 80,
            None => return Err(HttpError::NotLoopback),
        };
        (host, port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        (
            host,
            port.parse::<u16>().map_err(|_| HttpError::NotLoopback)?,
        )
    } else {
        (authority, 80)
    };
    let ip: IpAddr = if host_text.eq_ignore_ascii_case("localhost") {
        IpAddr::from([127, 0, 0, 1])
    } else {
        host_text.parse().map_err(|_| HttpError::NotLoopback)?
    };
    if !ip.is_loopback() {
        return Err(HttpError::NotLoopback);
    }
    Ok(Target {
        addr: SocketAddr::new(ip, port),
        host: authority.to_string(),
        path,
    })
}

/// Whether `url` names a loopback address (for the rule file's check).
#[must_use]
pub fn is_loopback_url(url: &str) -> bool {
    parse_url(url).is_ok()
}

fn io_error(e: &std::io::Error) -> HttpError {
    HttpError::Io(e.to_string())
}

/// One line, without its line end, at most `max` bytes long.
fn read_line(reader: &mut impl BufRead, max: usize) -> Result<Option<String>, HttpError> {
    let mut line = Vec::new();
    loop {
        let (done, used) = {
            let buf = reader.fill_buf().map_err(|e| io_error(&e))?;
            if buf.is_empty() {
                return if line.is_empty() {
                    Ok(None)
                } else {
                    Err(HttpError::Protocol("eof-in-line"))
                };
            }
            match buf.iter().position(|b| *b == b'\n') {
                Some(at) => {
                    line.extend_from_slice(buf.get(..at).unwrap_or(&[]));
                    (true, at + 1)
                }
                None => {
                    line.extend_from_slice(buf);
                    (false, buf.len())
                }
            }
        };
        reader.consume(used);
        if line.len() > max {
            return Err(HttpError::TooLarge(max));
        }
        if done {
            break;
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    String::from_utf8(line)
        .map(Some)
        .map_err(|_| HttpError::Protocol("head-not-utf8"))
}

/// `count` bytes into `out`, at most `limit` in total.
fn read_exact_capped(
    reader: &mut impl Read,
    count: usize,
    out: &mut Vec<u8>,
    limit: usize,
) -> Result<(), HttpError> {
    if out.len().saturating_add(count) > limit {
        return Err(HttpError::TooLarge(limit));
    }
    let before = out.len();
    let mut taken = reader
        .by_ref()
        .take(u64::try_from(count).unwrap_or(u64::MAX));
    taken.read_to_end(out).map_err(|e| io_error(&e))?;
    if out.len() - before != count {
        return Err(HttpError::Protocol("short-body"));
    }
    Ok(())
}

/// Sends `method path` with `headers` and `body` to the loopback `target` and reads the answer,
/// at most `max_body` bytes of body. `timeout` is the limit of each read and write.
///
/// # Errors
///
/// [`HttpError`].
pub fn send(
    target: &Target,
    method: &str,
    headers: &[(String, String)],
    body: &[u8],
    max_body: usize,
    timeout: Duration,
) -> Result<Reply, HttpError> {
    let mut stream = TcpStream::connect_timeout(&target.addr, CONNECT_TIMEOUT)
        .map_err(|e| HttpError::Connect(e.to_string()))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| io_error(&e))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| io_error(&e))?;
    let mut head = format!(
        "{method} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: */*\r\n",
        target.path, target.host
    );
    for (name, value) in headers {
        if name.contains(['\r', '\n', ':']) || value.contains(['\r', '\n']) {
            return Err(HttpError::Protocol("bad-request-header"));
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if !body.is_empty() || method == "POST" || method == "PUT" {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    stream
        .write_all(head.as_bytes())
        .map_err(|e| io_error(&e))?;
    stream.write_all(body).map_err(|e| io_error(&e))?;
    stream.flush().map_err(|e| io_error(&e))?;
    let mut reader = BufReader::new(stream);
    read_reply(&mut reader, method == "HEAD", max_body)
}

/// Reads one answer from `reader`.
///
/// # Errors
///
/// [`HttpError`].
pub fn read_reply(
    reader: &mut impl BufRead,
    head_only: bool,
    max_body: usize,
) -> Result<Reply, HttpError> {
    let mut used = 0usize;
    let status_line = read_line(reader, MAX_HEAD_BYTES)?.ok_or(HttpError::Protocol("no-answer"))?;
    used += status_line.len();
    let mut parts = status_line.split_whitespace();
    let version = parts.next().ok_or(HttpError::Protocol("status-line"))?;
    if !version.starts_with("HTTP/1.") {
        return Err(HttpError::Protocol("not-http"));
    }
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or(HttpError::Protocol("status-code"))?;
    let mut headers = Vec::new();
    loop {
        let line = read_line(reader, MAX_HEAD_BYTES)?.ok_or(HttpError::Protocol("eof-in-head"))?;
        if line.is_empty() {
            break;
        }
        used += line.len();
        if used > MAX_HEAD_BYTES {
            return Err(HttpError::TooLarge(MAX_HEAD_BYTES));
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let mut reply = Reply {
        status,
        headers,
        body: Vec::new(),
    };
    if head_only || status == 204 || status == 304 || (100..200).contains(&status) {
        return Ok(reply);
    }
    let chunked = reply
        .header("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    if chunked {
        loop {
            let size_line = read_line(reader, 1024)?.ok_or(HttpError::Protocol("eof-in-chunks"))?;
            let size_text = size_line.split(';').next().unwrap_or("").trim();
            let size = usize::from_str_radix(size_text, 16)
                .map_err(|_| HttpError::Protocol("chunk-size"))?;
            if size == 0 {
                // The trailers, up to the empty line.
                while let Some(trailer) = read_line(reader, MAX_HEAD_BYTES)? {
                    if trailer.is_empty() {
                        break;
                    }
                }
                break;
            }
            read_exact_capped(reader, size, &mut reply.body, max_body)?;
            let end = read_line(reader, 8)?.ok_or(HttpError::Protocol("eof-in-chunks"))?;
            if !end.is_empty() {
                return Err(HttpError::Protocol("chunk-end"));
            }
        }
    } else if let Some(length) = reply.header("content-length") {
        let length: usize = length
            .trim()
            .parse()
            .map_err(|_| HttpError::Protocol("content-length"))?;
        read_exact_capped(reader, length, &mut reply.body, max_body)?;
    } else {
        // No length: the answer ends where the connection ends.
        let mut limited = reader.by_ref().take(
            u64::try_from(max_body)
                .unwrap_or(u64::MAX)
                .saturating_add(1),
        );
        limited
            .read_to_end(&mut reply.body)
            .map_err(|e| io_error(&e))?;
        if reply.body.len() > max_body {
            return Err(HttpError::TooLarge(max_body));
        }
    }
    Ok(reply)
}
