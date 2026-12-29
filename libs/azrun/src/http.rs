//! The small HTTP/1.1 of the runner: the head of a request or of an answer, the length of a body, a chunked body, and the text of
//! an answer. Every read has a cap and a diagnostic; a head that is wrong ends in an error value, never in a panic.
//!
//! A line ends with LF or CRLF; a header that continues on the next line (obsolete folding) is refused, so a header cannot hide
//! in another. A name is a token, a value holds no NUL, and the request line has a method, a target and `HTTP/1.0` or `HTTP/1.1`.

use std::{
    io::{self, BufRead, Read, Write},
    time::{Duration, Instant},
};

/// The headers a head may have.
pub const MAX_HEADERS: usize = 100;
/// The hexadecimal digits of the size of a chunk.
const MAX_CHUNK_DIGITS: usize = 12;
/// The bytes of the trailer after the last chunk.
const MAX_TRAILER_BYTES: usize = 8 * 1024;

/// Why a head or a body could not be read.
#[derive(Debug)]
pub enum ReadError {
    /// The other side closed the connection before a byte of the head.
    Closed,
    /// The head or a line of the body was longer than its cap.
    TooLarge,
    /// The body was longer than its cap.
    BodyTooLarge,
    /// The text is not HTTP; the reason is a sentence.
    Bad(&'static str),
    /// The connection failed or the time ran out.
    Io(io::Error),
}

impl From<io::Error> for ReadError {
    fn from(error: io::Error) -> ReadError {
        ReadError::Io(error)
    }
}

impl ReadError {
    /// Whether the time ran out.
    #[must_use]
    pub fn is_timeout(&self) -> bool {
        matches!(self, ReadError::Io(error) if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock))
    }
}

/// The head of a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub target: String,
    pub version: String,
    pub headers: Vec<(String, String)>,
}

/// The head of an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
}

/// The value of the first header of that name (the name compared without regard to case).
#[must_use]
pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(have, _)| have.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
}

impl Request {
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }

    /// The target before the `?`.
    #[must_use]
    pub fn path(&self) -> &str {
        self.target.split_once('?').map_or(self.target.as_str(), |(path, _)| path)
    }

    /// The target after the `?`.
    #[must_use]
    pub fn query(&self) -> &str {
        self.target.split_once('?').map_or("", |(_, query)| query)
    }

    /// The value of a query key (no percent decoding: the calls of the proxy use plain words).
    #[must_use]
    pub fn query_value(&self, key: &str) -> Option<&str> {
        self.query().split('&').find_map(|pair| pair.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')))
    }
}

impl Answer {
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }
}

fn token_ok(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// One line without its line end; `left` is the bytes the head may still use. `None` at the end of the stream before any byte.
fn read_line<R: BufRead>(reader: &mut R, left: &mut usize) -> Result<Option<String>, ReadError> {
    let mut line: Vec<u8> = Vec::new();
    loop {
        let available = match reader.fill_buf() {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(ReadError::Io(error)),
        };
        if available.is_empty() {
            return if line.is_empty() { Ok(None) } else { Err(ReadError::Bad("the head ends inside a line")) };
        }
        let (take, found) = match available.iter().position(|b| *b == b'\n') {
            Some(at) => (at + 1, true),
            None => (available.len(), false),
        };
        if take > *left {
            return Err(ReadError::TooLarge);
        }
        *left -= take;
        line.extend_from_slice(&available[..take]);
        reader.consume(take);
        if found {
            break;
        }
    }
    line.pop();
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if line.contains(&0) || line.contains(&b'\r') {
        return Err(ReadError::Bad("a line of the head holds a NUL or a bare CR"));
    }
    String::from_utf8(line).map(Some).or_else(|error| Ok(Some(String::from_utf8_lossy(error.as_bytes()).into_owned())))
}

fn read_headers<R: BufRead>(reader: &mut R, left: &mut usize) -> Result<Vec<(String, String)>, ReadError> {
    let mut headers = Vec::new();
    loop {
        let Some(line) = read_line(reader, left)? else { return Err(ReadError::Bad("the head ends before its blank line")) };
        if line.is_empty() {
            return Ok(headers);
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(ReadError::Bad("a header that continues on the next line is not accepted"));
        }
        let Some((name, value)) = line.split_once(':') else { return Err(ReadError::Bad("a header line has no colon")) };
        if !token_ok(name) {
            return Err(ReadError::Bad("a header name is not a token"));
        }
        if headers.len() >= MAX_HEADERS {
            return Err(ReadError::TooLarge);
        }
        headers.push((name.to_string(), value.trim_matches([' ', '\t']).to_string()));
    }
}

/// Reads the head of a request: at most `max_bytes` of it.
///
/// # Errors
///
/// [`ReadError::Closed`] when the stream ends before the first byte, [`ReadError::TooLarge`] over the cap, [`ReadError::Bad`] for text
/// that is no request head, [`ReadError::Io`] when the connection fails or its time runs out.
pub fn read_request<R: BufRead>(reader: &mut R, max_bytes: usize) -> Result<Request, ReadError> {
    let mut left = max_bytes;
    let line = loop {
        match read_line(reader, &mut left)? {
            None => return Err(ReadError::Closed),
            // A client may send an empty line before the request line (RFC 9112, 2.2).
            Some(line) if line.is_empty() => {}
            Some(line) => break line,
        }
    };
    let mut words = line.split(' ');
    let (Some(method), Some(target), Some(version), None) = (words.next(), words.next(), words.next(), words.next()) else {
        return Err(ReadError::Bad("the request line is not METHOD TARGET VERSION"));
    };
    if !token_ok(method) || method.len() > 16 {
        return Err(ReadError::Bad("the method is not a word"));
    }
    if target.is_empty() || !target.starts_with(['/', '*']) || target.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return Err(ReadError::Bad("the target is not a path"));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(ReadError::Bad("the version is not HTTP/1.1 or HTTP/1.0"));
    }
    let headers = read_headers(reader, &mut left)?;
    Ok(Request { method: method.to_string(), target: target.to_string(), version: version.to_string(), headers })
}

/// Reads the head of an answer: at most `max_bytes` of it.
///
/// # Errors
///
/// As [`read_request`].
pub fn read_answer<R: BufRead>(reader: &mut R, max_bytes: usize) -> Result<Answer, ReadError> {
    let mut left = max_bytes;
    let Some(line) = read_line(reader, &mut left)? else { return Err(ReadError::Closed) };
    let mut words = line.splitn(3, ' ');
    let (Some(version), Some(code)) = (words.next(), words.next()) else { return Err(ReadError::Bad("the status line is not VERSION CODE REASON")) };
    if !version.starts_with("HTTP/1.") {
        return Err(ReadError::Bad("the app answers with a version that is not HTTP/1.x"));
    }
    let status: u16 = code.parse().map_err(|_| ReadError::Bad("the status is no number"))?;
    if !(100..=599).contains(&status) {
        return Err(ReadError::Bad("the status is not from 100 to 599"));
    }
    let reason = words.next().unwrap_or("").to_string();
    let headers = read_headers(reader, &mut left)?;
    Ok(Answer { status, reason, headers })
}

/// How the body of a request is framed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    None,
    Fixed(u64),
    Chunked,
}

/// The framing of a request body.
///
/// # Errors
///
/// A sentence when the length is no number, when two lengths differ, or when both a length and chunking are given (the mix that
/// request smuggling uses).
pub fn framing(headers: &[(String, String)]) -> Result<Framing, &'static str> {
    let chunked = headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("transfer-encoding")).collect::<Vec<_>>();
    let lengths: Vec<&str> = headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("content-length")).map(|(_, value)| value.as_str()).collect();
    if !chunked.is_empty() {
        if !lengths.is_empty() {
            return Err("the request has both Content-Length and Transfer-Encoding");
        }
        return if chunked.len() == 1 && chunked[0].1.eq_ignore_ascii_case("chunked") { Ok(Framing::Chunked) } else { Err("the request has a Transfer-Encoding other than chunked") };
    }
    let mut length = None;
    for value in lengths {
        if value.is_empty() || value.len() > 18 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Content-Length is no number");
        }
        let number: u64 = value.parse().map_err(|_| "Content-Length is no number")?;
        if length.is_some_and(|before| before != number) {
            return Err("the request has two different Content-Length headers");
        }
        length = Some(number);
    }
    Ok(length.map_or(Framing::None, Framing::Fixed))
}

/// The bytes that earn a visitor one more second of waiting: 8 KiB a second (64 kbit/s) is the slowest upload that comes to its end, whatever its
/// size is.
pub const LEAST_BYTES_PER_SECOND: u64 = 8 * 1024;
/// How long a body is waited for. It begins with a first time, each byte adds the time that it may take at the slowest pace, and it is never more
/// than the first time: a body of N bytes is waited for at most that time and N / [`LEAST_BYTES_PER_SECOND`] seconds in all, no pause is longer than
/// the first time, and what came fast does not pay for a trickle behind it. The timeout of a connection alone starts again with each byte.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    most: Duration,
    left: Duration,
}

impl Pace {
    #[must_use]
    pub fn new(first: Duration) -> Pace {
        Pace { most: first, left: first }
    }

    /// The first time: the longest pause that a body may make.
    #[must_use]
    pub fn first(&self) -> Duration {
        self.most
    }

    /// The time that is left to wait for the next bytes.
    #[must_use]
    pub fn left(&self) -> Duration {
        self.left
    }

    /// `bytes` came after a wait of `waited`. A wait that used up the time that was left ends the body. Bytes that come later earn no new time.
    pub fn came(&mut self, waited: Duration, bytes: usize) {
        let earned = Duration::from_nanos((bytes as u64).saturating_mul(1_000_000_000 / LEAST_BYTES_PER_SECOND));
        self.left = if waited < self.left { (self.left - waited).saturating_add(earned).min(self.most) } else { Duration::ZERO };
    }
}

/// The body of a visitor with a [`Pace`]: one that falls behind ends with a timeout. Only the time in which a read waits for him counts. What the
/// other side does meanwhile, such as an app that starts, is not his time.
///
/// `now` is the clock, `Instant::now` for a real visitor. A test gives a clock of its own, on which 45 seconds of silence pass at once.
pub struct Paced<'a, R, C> {
    inner: &'a mut R,
    pace: Pace,
    /// The wait for bytes that were looked at and not taken yet.
    waited: Duration,
    now: C,
}

impl<'a, R: BufRead, C: Fn() -> Instant> Paced<'a, R, C> {
    pub fn new(inner: &'a mut R, first: Duration, now: C) -> Paced<'a, R, C> {
        Paced { inner, pace: Pace::new(first), waited: Duration::ZERO, now }
    }

    fn in_time(&self) -> io::Result<()> {
        if self.waited >= self.pace.left() {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        Ok(())
    }

    fn took(&mut self, bytes: usize) {
        self.pace.came(std::mem::take(&mut self.waited), bytes);
    }
}

impl<R: BufRead, C: Fn() -> Instant> Read for Paced<'_, R, C> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.in_time()?;
        let began = (self.now)();
        let read = self.inner.read(buffer);
        self.waited += (self.now)().saturating_duration_since(began);
        if let Ok(count) = &read {
            self.took(*count);
        }
        read
    }
}

impl<R: BufRead, C: Fn() -> Instant> BufRead for Paced<'_, R, C> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.in_time()?;
        let began = (self.now)();
        let filled = self.inner.fill_buf();
        self.waited += (self.now)().saturating_duration_since(began);
        filled
    }

    fn consume(&mut self, count: usize) {
        self.took(count);
        self.inner.consume(count);
    }
}

/// Copies exactly `len` bytes from `reader` to `sink`.
///
/// # Errors
///
/// [`ReadError::Io`] when the connection ends early or fails.
pub fn copy_fixed<R: Read>(reader: &mut R, len: u64, sink: &mut dyn Write) -> Result<(), ReadError> {
    let mut left = len;
    let mut buffer = [0u8; 16 * 1024];
    while left > 0 {
        let want = buffer.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        match reader.read(&mut buffer[..want]) {
            Ok(0) => return Err(ReadError::Io(io::Error::from(io::ErrorKind::UnexpectedEof))),
            Ok(count) => {
                sink.write_all(&buffer[..count])?;
                left -= count as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(ReadError::Io(error)),
        }
    }
    Ok(())
}

/// Reads a chunked body into `sink`, at most `max` bytes of data. Returns the bytes of data.
///
/// # Errors
///
/// [`ReadError::BodyTooLarge`] over the cap, [`ReadError::Bad`] for a size that is no hexadecimal number or a chunk that is not
/// closed, [`ReadError::Io`] for the connection.
pub fn read_chunked<R: BufRead>(reader: &mut R, max: u64, sink: &mut dyn Write) -> Result<u64, ReadError> {
    let mut total = 0u64;
    loop {
        let mut left = 1024;
        let Some(line) = read_line(reader, &mut left)? else { return Err(ReadError::Bad("the chunked body ends early")) };
        let digits = line.split(';').next().unwrap_or("").trim();
        if digits.is_empty() || digits.len() > MAX_CHUNK_DIGITS || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(ReadError::Bad("a chunk size is no hexadecimal number"));
        }
        let size = u64::from_str_radix(digits, 16).map_err(|_| ReadError::Bad("a chunk size is no hexadecimal number"))?;
        if size == 0 {
            break;
        }
        total = total.checked_add(size).filter(|total| *total <= max).ok_or(ReadError::BodyTooLarge)?;
        copy_fixed(reader, size, sink)?;
        let mut left = 4;
        match read_line(reader, &mut left)? {
            Some(end) if end.is_empty() => {}
            _ => return Err(ReadError::Bad("a chunk is not closed by a line end")),
        }
    }
    // The trailer: lines until the blank one, read and dropped.
    let mut left = MAX_TRAILER_BYTES;
    loop {
        match read_line(reader, &mut left)? {
            Some(line) if line.is_empty() => return Ok(total),
            Some(_) => {}
            None => return Err(ReadError::Bad("the chunked body ends early")),
        }
    }
}

/// Writes what it is given as the chunks of a chunked body. [`Chunks::end`] writes the last chunk: a body without it was cut off.
pub struct Chunks<'a> {
    inner: &'a mut dyn Write,
}

impl<'a> Chunks<'a> {
    pub fn new(inner: &'a mut dyn Write) -> Chunks<'a> {
        Chunks { inner }
    }

    /// The body is whole.
    ///
    /// # Errors
    ///
    /// The error of the writer.
    pub fn end(self) -> io::Result<()> {
        self.inner.write_all(b"0\r\n\r\n")?;
        self.inner.flush()
    }
}

impl Write for Chunks<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if !buffer.is_empty() {
            write!(self.inner, "{:x}\r\n", buffer.len())?;
            self.inner.write_all(buffer)?;
            self.inner.write_all(b"\r\n")?;
        }
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// The reason phrase of a status.
#[must_use]
pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        304 => "Not Modified",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        507 => "Insufficient Storage",
        _ => "Status",
    }
}

/// Writes a whole answer with a body, `Connection: close` and the length.
///
/// # Errors
///
/// The error of the writer.
pub fn write_answer(writer: &mut dyn Write, status: u16, headers: &[(&str, String)], body: &[u8]) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} {}\r\nConnection: close\r\nContent-Length: {}\r\n", reason(status), body.len());
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    writer.write_all(head.as_bytes())?;
    writer.write_all(body)?;
    writer.flush()
}

/// The head of an answer alone, with `Connection: close` and the given headers (no `Content-Length`: the caller writes it, and a 304 has
/// none). The body, if there is one, follows.
///
/// # Errors
///
/// The error of the writer.
pub fn write_head(writer: &mut dyn Write, status: u16, headers: &[(&str, String)]) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} {}\r\nConnection: close\r\n", reason(status));
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    writer.write_all(head.as_bytes())?;
    writer.flush()
}

/// A path with its percent escapes decoded. `None` for an escape that is cut short or is no hexadecimal pair, for a NUL, and for bytes
/// that are no UTF-8.
#[must_use]
pub fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let pair = bytes.get(at + 1..at + 3)?;
            let value = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
            if !pair.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(value);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    if out.contains(&0) {
        return None;
    }
    String::from_utf8(out).ok()
}

/// A plain-text answer. `retry_after` adds the header.
///
/// # Errors
///
/// The error of the writer.
pub fn write_text(writer: &mut dyn Write, status: u16, text: &str, retry_after: Option<u64>) -> io::Result<()> {
    let mut headers = vec![("Content-Type", "text/plain; charset=utf-8".to_string())];
    if let Some(seconds) = retry_after {
        headers.push(("Retry-After", seconds.to_string()));
    }
    write_answer(writer, status, &headers, format!("{text}\n").as_bytes())
}

#[cfg(test)]
#[path = "http_test.rs"]
mod tests;
