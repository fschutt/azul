//! A JMAP server's push: the event stream (RFC 8620 section 7.3), a connection that stays open and over which the
//! server says, as Server-Sent Events, that the state of mail changed. A window that has the account's folder open
//! hears of new mail within a second, as IMAP's IDLE does ([`crate::imap_watch`]).
//!
//! The stream is a plain `GET` that never ends, so it needs a connection of its own (the HTTP client of the program
//! answers one request with one reply). The reply is read as it comes: the head, then the body, which is cut into
//! chunks ([`Dechunk`]) or runs to the end of the connection, then the events ([`SseParser`]). The sign-in goes only to
//! `https`, or to `http` on this computer. Every line and every event is capped.

use std::{
    io::{Read, Write},
    net::TcpStream,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use azmail_core::jmap::{self, Address, Jmap};
use azul_storage::Transport;
use serde_json::Value;

use crate::{
    account::{Account, Secret},
    imap_client,
    imap_watch::Waiter,
    jmap_source::JmapSource,
    sync::{IdleEvent, SyncError},
};

/// The longest line of the stream, and of the reply's head.
pub const MAX_LINE: usize = 64 * 1024;
/// The most bytes of one event.
pub const MAX_EVENT: usize = 256 * 1024;
/// How often the server is asked to ping, in seconds.
pub const PING_SECONDS: u32 = 30;
/// A stream that has said nothing for this many pings is dead (a connection that a router forgot says nothing, and
/// does not close).
pub const SILENT_PINGS: u32 = 3;
/// The object types the window listens for.
pub const TYPES: [&str; 2] = ["Email", "Mailbox"];

// ==== The chunks of the body ====

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Part {
    /// The line with the size of the next chunk.
    #[default]
    Size,
    /// The bytes of a chunk.
    Data,
    /// The line break after a chunk.
    End,
    /// The last chunk came: the body is over.
    Done,
}

/// The body of a reply that is sent in chunks (`Transfer-Encoding: chunked`), decoded as the bytes come.
#[derive(Debug, Default)]
pub struct Dechunk {
    part: Part,
    line: Vec<u8>,
    left: usize,
}

impl Dechunk {
    /// Whether the last chunk came.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.part == Part::Done
    }

    /// `input` decoded, appended to `out`.
    ///
    /// # Errors
    ///
    /// A size that is no number, or a line that is far too long.
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
        let mut at = 0;
        while at < input.len() {
            match self.part {
                Part::Done => return Ok(()),
                Part::Size => {
                    let byte = input[at];
                    at += 1;
                    if byte == b'\n' {
                        let text = String::from_utf8_lossy(&self.line).into_owned();
                        self.line.clear();
                        let size = text.split(';').next().unwrap_or_default().trim();
                        let size = usize::from_str_radix(size, 16)
                            .map_err(|_| format!("a chunk of the stream has the size {size:?}"))?;
                        if size == 0 {
                            self.part = Part::Done;
                        } else {
                            self.left = size;
                            self.part = Part::Data;
                        }
                    } else if self.line.len() >= 64 {
                        return Err(String::from("a chunk of the stream has a size line that is too long"));
                    } else {
                        self.line.push(byte);
                    }
                }
                Part::Data => {
                    let take = self.left.min(input.len() - at);
                    out.extend_from_slice(&input[at..at + take]);
                    at += take;
                    self.left -= take;
                    if self.left == 0 {
                        self.part = Part::End;
                    }
                }
                Part::End => {
                    let byte = input[at];
                    at += 1;
                    if byte == b'\n' {
                        self.part = Part::Size;
                    }
                }
            }
        }
        Ok(())
    }
}

// ==== The events ====

/// One event of the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// `state`, `ping`; `message` when the server named none.
    pub name: String,
    pub data: String,
}

/// The lines of a stream of Server-Sent Events as events: a line `event: x`, one or more `data: y`, an empty line to
/// finish. A line that starts with `:` is a comment. Lines end with a line feed (a carriage return before it is
/// dropped).
#[derive(Debug, Default)]
pub struct SseParser {
    line: Vec<u8>,
    name: String,
    data: Vec<String>,
    size: usize,
}

impl SseParser {
    /// The events that `input` finishes.
    ///
    /// # Errors
    ///
    /// A line or an event that is far too long.
    pub fn feed(&mut self, input: &[u8]) -> Result<Vec<SseEvent>, String> {
        let mut events = Vec::new();
        for &byte in input {
            if byte != b'\n' {
                if self.line.len() >= MAX_LINE {
                    return Err(String::from("a line of the stream is too long"));
                }
                self.line.push(byte);
                continue;
            }
            let mut line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).into_owned();
            if line.ends_with('\r') {
                line.pop();
            }
            if line.is_empty() {
                if !self.data.is_empty() {
                    events.push(SseEvent {
                        name: if self.name.is_empty() { String::from("message") } else { std::mem::take(&mut self.name) },
                        data: self.data.join("\n"),
                    });
                }
                self.name.clear();
                self.data.clear();
                self.size = 0;
            } else if !line.starts_with(':') {
                let (field, value) = line.split_once(':').unwrap_or((line.as_str(), ""));
                let value = value.strip_prefix(' ').unwrap_or(value);
                match field {
                    "event" => self.name = value.to_string(),
                    "data" => {
                        self.size += value.len();
                        if self.size > MAX_EVENT {
                            return Err(String::from("an event of the stream is too long"));
                        }
                        self.data.push(value.to_string());
                    }
                    // `id`, `retry` and the fields nobody knows say nothing a mail client needs.
                    _ => {}
                }
            }
        }
        Ok(events)
    }
}

/// Whether the event data `data` says that something of the account `account` changed (RFC 8620 section 7.1: a
/// `StateChange` whose `changed` has the account with at least one type).
#[must_use]
pub fn changes_account(data: &str, account: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return false;
    };
    value.get("@type").and_then(Value::as_str) == Some("StateChange")
        && value
            .get("changed")
            .and_then(|changed| changed.get(account))
            .and_then(Value::as_object)
            .is_some_and(|types| !types.is_empty())
}

// ==== The connection ====

/// The connection to the stream: plain on this computer, TLS elsewhere.
enum Connection {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Connection {
    fn socket(&self) -> &TcpStream {
        match self {
            Connection::Plain(tcp) => tcp,
            Connection::Tls(tls) => &tls.sock,
        }
    }

    fn set_timeout(&self, wait: Duration) {
        // collapse-ok: a timeout that cannot be set leaves the one the connection had: the wait is longer, not wrong.
        let _ = self.socket().set_read_timeout(Some(wait.max(Duration::from_millis(1))));
    }
}

impl Read for Connection {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Connection::Plain(tcp) => tcp.read(buf),
            Connection::Tls(tls) => tls.read(buf),
        }
    }
}

impl Write for Connection {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Connection::Plain(tcp) => tcp.write(buf),
            Connection::Tls(tls) => tls.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Connection::Plain(tcp) => tcp.flush(),
            Connection::Tls(tls) => tls.flush(),
        }
    }
}

/// What a wait on the stream came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    /// The server said that mail of the account changed.
    Changed,
    /// Nothing that matters came in the time.
    Quiet,
}

/// An open event stream.
pub struct EventStream {
    connection: Connection,
    /// The body is in chunks; `None`: it runs to the end of the connection.
    chunks: Option<Dechunk>,
    parser: SseParser,
    /// The account whose changes are looked for.
    account: String,
    /// Events that were read but not looked at yet.
    ready: std::collections::VecDeque<SseEvent>,
    /// When the last bytes came.
    heard: Instant,
    /// How long the stream may say nothing before it is given up.
    silent_after: Duration,
}

fn connect_error(e: &std::io::Error) -> SyncError {
    SyncError::Connect(format!("the event stream: {e}"))
}

/// The reply's head: its status line and headers (names in lower case), and the bytes of the body that came with it.
struct Head {
    status: String,
    headers: Vec<(String, String)>,
    rest: Vec<u8>,
}

fn read_head(connection: &mut Connection) -> Result<Head, SyncError> {
    let mut head = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = connection.read(&mut buf).map_err(|e| connect_error(&e))?;
        if n == 0 {
            return Err(SyncError::Connect(String::from("the event stream: the server closed the connection")));
        }
        head.extend_from_slice(&buf[..n]);
        if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = head.split_off(end + 4);
            let text = String::from_utf8_lossy(&head).into_owned();
            let mut lines = text.split("\r\n");
            let status = lines.next().unwrap_or_default().to_string();
            let headers = lines
                .filter_map(|line| line.split_once(':'))
                .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
                .collect();
            return Ok(Head { status, headers, rest });
        }
        if head.len() > MAX_LINE {
            return Err(SyncError::Protocol(String::from("the event stream: the reply's head is too long")));
        }
    }
}

impl EventStream {
    /// Opens the stream at `address` for the changes of `account`, signing in with `authorization`.
    ///
    /// # Errors
    ///
    /// The server cannot be reached, refuses the sign-in, or answers with something that is no event stream.
    pub fn open(
        address: &Address,
        authorization: &str,
        account: &str,
        roots: Option<&[String]>,
        extra_ca: Option<&Path>,
    ) -> Result<EventStream, SyncError> {
        let clean = |text: &str| !text.chars().any(char::is_control);
        if !clean(authorization) || !clean(&address.target) || !clean(&address.host) {
            return Err(SyncError::Protocol(String::from("the event stream: an address or a sign-in with a control character")));
        }
        let tcp = imap_client::connect_tcp(&address.host, address.port)?;
        let mut connection = if address.tls {
            Connection::Tls(Box::new(imap_client::tls_stream(&address.host, tcp, roots, extra_ca)?))
        } else {
            Connection::Plain(tcp)
        };
        let host = if address.host.contains(':') { format!("[{}]", address.host) } else { address.host.clone() };
        let request = format!(
            "GET {} HTTP/1.1\r\nHost: {host}:{}\r\nAuthorization: {authorization}\r\nAccept: text/event-stream\r\n\
             Cache-Control: no-cache\r\nConnection: keep-alive\r\nUser-Agent: {}\r\n\r\n",
            address.target,
            address.port,
            crate::USER_AGENT,
        );
        connection.write_all(request.as_bytes()).map_err(|e| connect_error(&e))?;
        connection.flush().map_err(|e| connect_error(&e))?;
        let Head { status, headers, rest } = read_head(&mut connection)?;
        let code = status.split_whitespace().nth(1).unwrap_or_default();
        match code {
            "200" => {}
            "401" | "403" => return Err(SyncError::Auth(format!("the event stream: {status}"))),
            _ => return Err(SyncError::Protocol(format!("the event stream: {status}"))),
        }
        let header = |name: &str| headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.to_ascii_lowercase());
        if !header("content-type").is_some_and(|v| v.contains("text/event-stream")) {
            return Err(SyncError::Protocol(String::from("the event stream: the server sent something else")));
        }
        let chunks = header("transfer-encoding").filter(|v| v.contains("chunked")).map(|_| Dechunk::default());
        let mut stream = EventStream {
            connection,
            chunks,
            parser: SseParser::default(),
            account: account.to_string(),
            ready: std::collections::VecDeque::new(),
            heard: Instant::now(),
            silent_after: Duration::from_secs(u64::from(PING_SECONDS * SILENT_PINGS)),
        };
        stream.take(&rest)?;
        Ok(stream)
    }

    /// Bytes of the body: decoded, and cut into events.
    fn take(&mut self, input: &[u8]) -> Result<(), SyncError> {
        let mut body = Vec::new();
        match self.chunks.as_mut() {
            Some(chunks) => {
                chunks.feed(input, &mut body).map_err(SyncError::Protocol)?;
                if chunks.is_done() {
                    return Err(SyncError::Connect(String::from("the event stream: the server ended it")));
                }
            }
            None => body.extend_from_slice(input),
        }
        let events = self.parser.feed(&body).map_err(SyncError::Protocol)?;
        self.ready.extend(events);
        Ok(())
    }

    /// Waits at most `slice` for the server to say that mail of the account changed. Pings are no change.
    ///
    /// # Errors
    ///
    /// The connection broke, the server ended the stream, or it has said nothing for too long.
    pub fn wait(&mut self, slice: Duration) -> Result<Said, SyncError> {
        let deadline = Instant::now() + slice;
        loop {
            while let Some(event) = self.ready.pop_front() {
                if event.name == "state" && changes_account(&event.data, &self.account) {
                    return Ok(Said::Changed);
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(Said::Quiet);
            }
            self.connection.set_timeout(deadline - now);
            let mut buf = [0u8; 4096];
            match self.connection.read(&mut buf) {
                Ok(0) => return Err(SyncError::Connect(String::from("the event stream: the server closed the connection"))),
                Ok(n) => {
                    self.heard = Instant::now();
                    self.take(&buf[..n])?;
                }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    if self.heard.elapsed() > self.silent_after {
                        return Err(SyncError::Connect(String::from("the event stream: the server has said nothing for too long")));
                    }
                    return Ok(Said::Quiet);
                }
                Err(e) => return Err(connect_error(&e)),
            }
        }
    }
}

// ==== The window's wait ====

/// What the window waits on for a JMAP account: its own session, and the stream once it is asked to open it.
pub struct JmapPush {
    client: Jmap,
    roots: Option<Vec<String>>,
    extra_ca: Option<PathBuf>,
    stream: Option<EventStream>,
    /// The server has no event stream.
    unsupported: bool,
}

impl JmapPush {
    /// Signs in at the account's server. The stream is opened by [`Waiter::open`].
    ///
    /// # Errors
    ///
    /// The connection or the sign-in failed, or the server has no mail.
    pub fn connect(
        account: &Account,
        secret: &Secret,
        transport: Arc<dyn Transport>,
        roots: Option<&[String]>,
        extra_ca: Option<&Path>,
    ) -> Result<JmapPush, SyncError> {
        Ok(JmapPush {
            client: JmapSource::connect_client(account, secret, transport)?,
            roots: roots.map(<[String]>::to_vec),
            extra_ca: extra_ca.map(Path::to_path_buf),
            stream: None,
            unsupported: false,
        })
    }
}

impl Waiter for JmapPush {
    fn open(&mut self, _server_name: &str) -> Result<(), SyncError> {
        // The stream is the account's, not a folder's: every change of mail comes over it.
        let Some((url, authorization)) = self.client.event_source(&TYPES, PING_SECONDS) else {
            self.unsupported = true;
            return Ok(());
        };
        let address = jmap::parse_address(&url).map_err(|e| SyncError::Protocol(e.to_string()))?;
        self.stream = Some(EventStream::open(
            &address,
            &authorization,
            &self.client.session.mail_account,
            self.roots.as_deref(),
            self.extra_ca.as_deref(),
        )?);
        Ok(())
    }

    fn wait(&mut self, slice: Duration) -> Result<IdleEvent, SyncError> {
        if self.unsupported {
            return Ok(IdleEvent::Unsupported);
        }
        let Some(stream) = self.stream.as_mut() else {
            return Ok(IdleEvent::Unsupported);
        };
        Ok(match stream.wait(slice)? {
            Said::Changed => IdleEvent::Changed,
            Said::Quiet => IdleEvent::Quiet,
        })
    }
}

#[cfg(test)]
#[path = "event_stream_test.rs"]
mod event_stream_test;
