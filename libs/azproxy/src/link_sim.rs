//! A simulator of the public-link endpoint the proxy follows (`fetch.rs` says what the proxy asks and takes).
//!
//! It is written from `fetch.rs` and from the sources the storage design gives, because there is no storage server
//! yet: RFC 9110 (conditional requests, `ETag`, `If-None-Match`, `If-Match`, `Range`, `206`, `304`, `412`, `416`) and
//! `planning/architecture.md` 5.12 (`/l/<id or slug>`). It has two faces over one set of rules: [`LinkSim`] is a
//! `Transport` that answers in memory, and [`HttpSim`] is a real HTTP/1.1 server on a loopback socket, so the same
//! client code runs against both.
//!
//! **What it does.** Objects by id, with a strong ETag (the first 16 bytes of the SHA-256 of the content). An object
//! that changes (`put` again, or a file that is read on every request). `404` for an id it does not hold and for a
//! removed one. A fault for one id: a status (`429`, `503`, `403`, `410`...), a redirect, no ETag, a weak ETag, a server
//! that ignores `Range`, an object that changes after N requests.
//!
//! **Known deviations from the real server** (the real one does not exist yet; each is a guess to check then):
//! 1. No TLS: the proxy accepts plain `http` for a loopback host only, for this.
//! 2. The answer for a paused or revoked link is unknown: the proxy treats `404` and `410` the same, and the
//!    simulator gives `404` for a removed object and `410` as a fault.
//! 3. A public link (audience `anyone`) needs no credential and no password: assumed.
//! 4. The real ETag may be the version id of the object and not a hash of the content: the proxy treats it as opaque.
//! 5. The real server may cut ranges at its own block size and may count each request against the link's download
//!    budget (`max_downloads`, `bytes_cap`): a poll every 60 s is a 304 and counts nothing, a new file counts once.
//! 6. No `Last-Modified`, no `Accept-Ranges`, no `Retry-After` use (the proxy waits by its own backoff).
//! 7. One request at a time on the loopback server, no keep-alive.

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use azul_crypto::compat::sha256;
use azul_storage::{HttpCall, HttpReply, Transport};

/// What the simulator does wrong on purpose for one id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Answers this status to every request (with `Retry-After: 1` for 429 and 503).
    Status(u16),
    /// The same, with these words as the body (a real server says why: a plan limit, a link that is not for you yet).
    StatusText(u16, String),
    /// Answers `302` with a `Location`.
    Redirect,
    /// Leaves the `ETag` out.
    NoEtag,
    /// Sends a weak `ETag` (`W/"..."`).
    WeakEtag,
    /// Ignores `Range` and sends the whole object with `200`.
    IgnoreRange,
    /// Sends the wrong bytes for a range (a shifted `Content-Range`).
    BadRange,
}

enum Content {
    Bytes(Vec<u8>),
    /// A file that is read on every request: the content changes when the file does.
    File(PathBuf),
}

struct Object {
    content: Content,
    /// After this many more requests with a `Range` the content changes to `then`.
    change_after: Option<(usize, Vec<u8>)>,
}

/// One request as the simulator saw it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub id: String,
    pub range: Option<String>,
    pub if_none_match: Option<String>,
    pub if_match: Option<String>,
    pub status: u16,
}

#[derive(Default)]
struct World {
    objects: BTreeMap<String, Object>,
    faults: BTreeMap<String, Fault>,
    seen: Vec<Seen>,
}

/// The endpoint, in memory.
#[derive(Default)]
pub struct LinkSim {
    world: Mutex<World>,
}

fn etag_of(bytes: &[u8]) -> String {
    let digest = sha256(bytes);
    format!("\"{}\"", azlin_sdt::text::hex(&digest[..16]))
}

/// A request as the rules read it.
struct Req {
    path: String,
    headers: Vec<(String, String)>,
}

impl Req {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

impl LinkSim {
    #[must_use]
    pub fn new() -> Arc<LinkSim> {
        Arc::new(LinkSim::default())
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Holds `bytes` at `/l/<id>`; a second call is a new version of the object.
    pub fn put(&self, id: &str, bytes: &[u8]) {
        self.world().objects.insert(id.to_string(), Object { content: Content::Bytes(bytes.to_vec()), change_after: None });
    }

    /// Holds the file at `path` at `/l/<id>`; the content is read on every request.
    pub fn put_file(&self, id: &str, path: PathBuf) {
        self.world().objects.insert(id.to_string(), Object { content: Content::File(path), change_after: None });
    }

    /// The object changes to `bytes` after `requests` more requests that carry a `Range`: a file that changes while
    /// it is read.
    pub fn change_after(&self, id: &str, requests: usize, bytes: &[u8]) {
        if let Some(object) = self.world().objects.get_mut(id) {
            object.change_after = Some((requests, bytes.to_vec()));
        }
    }

    pub fn remove(&self, id: &str) {
        self.world().objects.remove(id);
    }

    pub fn fault(&self, id: &str, fault: Fault) {
        self.world().faults.insert(id.to_string(), fault);
    }

    pub fn clear_fault(&self, id: &str) {
        self.world().faults.remove(id);
    }

    /// Every request so far, oldest first.
    #[must_use]
    pub fn seen(&self) -> Vec<Seen> {
        self.world().seen.clone()
    }

    /// How many requests answered this status.
    #[must_use]
    pub fn count(&self, status: u16) -> usize {
        self.world().seen.iter().filter(|seen| seen.status == status).count()
    }

    fn reply(&self, request: &Req) -> HttpReply {
        let mut world = self.world();
        let id = request.path.strip_prefix("/l/").unwrap_or("").to_string();
        let mut seen = Seen { id: id.clone(), range: request.header("range").map(str::to_string), if_none_match: request.header("if-none-match").map(str::to_string), if_match: request.header("if-match").map(str::to_string), status: 0 };
        let reply = Self::answer(&mut world, &id, request);
        seen.status = reply.status;
        world.seen.push(seen);
        reply
    }

    fn answer(world: &mut World, id: &str, request: &Req) -> HttpReply {
        let plain = |status: u16| HttpReply { status, headers: Vec::new(), body: Vec::new() };
        if !request.path.starts_with("/l/") || id.is_empty() {
            return plain(404);
        }
        let fault = world.faults.get(id).cloned();
        match &fault {
            Some(Fault::Status(status)) => {
                let mut reply = plain(*status);
                if matches!(status, 429 | 503) {
                    reply.headers.push(("Retry-After".to_string(), "1".to_string()));
                }
                return reply;
            }
            Some(Fault::StatusText(status, text)) => {
                let mut reply = plain(*status);
                reply.body = text.clone().into_bytes();
                return reply;
            }
            Some(Fault::Redirect) => {
                let mut reply = plain(302);
                reply.headers.push(("Location".to_string(), format!("/elsewhere/{id}")));
                return reply;
            }
            _ => {}
        }
        let Some(object) = world.objects.get_mut(id) else { return plain(404) };
        if request.header("range").is_some() {
            if let Some((left, _)) = object.change_after.as_mut() {
                if *left == 0 {
                    if let Some((_, bytes)) = object.change_after.take() {
                        object.content = Content::Bytes(bytes);
                    }
                } else {
                    *left -= 1;
                }
            }
        }
        let bytes = match &object.content {
            Content::Bytes(bytes) => bytes.clone(),
            Content::File(path) => match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(_) => return plain(404),
            },
        };
        let strong = etag_of(&bytes);
        let shown = match &fault {
            Some(Fault::WeakEtag) => Some(format!("W/{strong}")),
            Some(Fault::NoEtag) => None,
            _ => Some(strong.clone()),
        };
        let with_etag = |mut reply: HttpReply| {
            if let Some(etag) = &shown {
                reply.headers.push(("ETag".to_string(), etag.clone()));
            }
            reply
        };
        if request.header("if-none-match").is_some_and(|tag| tag == strong) {
            return with_etag(plain(304));
        }
        if request.header("if-match").is_some_and(|tag| tag != strong) {
            return with_etag(plain(412));
        }
        let total = bytes.len() as u64;
        let range = request.header("range").and_then(|text| text.strip_prefix("bytes=")).and_then(|text| text.split_once('-')).and_then(|(first, last)| {
            let first: u64 = first.trim().parse().ok()?;
            let last: u64 = if last.trim().is_empty() { total.saturating_sub(1) } else { last.trim().parse().ok()? };
            Some((first, last.min(total.saturating_sub(1))))
        });
        match range {
            Some((first, last)) if fault != Some(Fault::IgnoreRange) => {
                if first >= total || first > last {
                    let mut reply = plain(416);
                    reply.headers.push(("Content-Range".to_string(), format!("bytes */{total}")));
                    return with_etag(reply);
                }
                let shift = u64::from(fault == Some(Fault::BadRange));
                let mut reply = plain(206);
                reply.headers.push(("Content-Range".to_string(), format!("bytes {}-{}/{total}", first + shift, last + shift)));
                reply.body = bytes[usize::try_from(first).unwrap_or(0)..=usize::try_from(last).unwrap_or(0)].to_vec();
                with_etag(reply)
            }
            _ => {
                let mut reply = plain(200);
                reply.body = bytes;
                with_etag(reply)
            }
        }
    }
}

impl Transport for LinkSim {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let rest = call.url.split_once("://").map(|(_, rest)| rest).ok_or("not a URL")?;
        let path = rest.find('/').map_or("/", |at| &rest[at..]).to_string();
        let reply = self.reply(&Req { path, headers: call.headers.clone() });
        // A transport refuses an answer over the cap of its call, as the real one does.
        let max = call.budget().max_answer;
        if reply.body.len() as u64 > max {
            return Err(format!("the answer is bigger than the {max} bytes the call allows"));
        }
        Ok(reply)
    }
}

/// The endpoint on a loopback socket.
pub struct HttpSim {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        206 => "Partial Content",
        302 => "Found",
        304 => "Not Modified",
        403 => "Forbidden",
        404 => "Not Found",
        410 => "Gone",
        412 => "Precondition Failed",
        416 => "Range Not Satisfiable",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

fn read_head(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 || stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    Some(head)
}

fn handle_connection(sim: &LinkSim, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Some(head) = read_head(&mut stream) else { return };
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/").to_string();
    let headers: Vec<(String, String)> = lines.filter_map(|line| line.split_once(':')).map(|(name, value)| (name.trim().to_string(), value.trim().to_string())).collect();
    let reply = if method == "GET" || method == "HEAD" { sim.reply(&Req { path, headers }) } else { HttpReply { status: 405, headers: Vec::new(), body: Vec::new() } };
    let mut out = format!("HTTP/1.1 {} {}\r\nConnection: close\r\nContent-Length: {}\r\n", reply.status, reason(reply.status), reply.body.len());
    for (name, value) in &reply.headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    let _ = stream.write_all(out.as_bytes());
    if method != "HEAD" && reply.status != 304 {
        let _ = stream.write_all(&reply.body);
    }
    let _ = stream.flush();
}

impl HttpSim {
    /// Starts the endpoint on `127.0.0.1` at a free port.
    ///
    /// # Panics
    ///
    /// When no loopback socket can be opened (a test bed without a network stack).
    #[must_use]
    pub fn start(sim: &Arc<LinkSim>) -> HttpSim {
        Self::start_on(sim, "127.0.0.1:0")
    }

    /// Starts the endpoint on `bind`.
    ///
    /// # Panics
    ///
    /// When the socket cannot be opened.
    #[must_use]
    pub fn start_on(sim: &Arc<LinkSim>, bind: &str) -> HttpSim {
        let listener = TcpListener::bind(bind).expect("a loopback socket");
        let addr = listener.local_addr().expect("its address");
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (sim, stop) = (Arc::clone(sim), Arc::clone(&stop));
            thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Ok(stream) = stream {
                        handle_connection(&sim, stream);
                    }
                }
            })
        };
        HttpSim { addr, stop, thread: Some(thread) }
    }

    /// The link the proxy follows: `http://127.0.0.1:PORT/l/<id>`.
    #[must_use]
    pub fn link(&self, id: &str) -> String {
        format!("http://{}/l/{id}", self.addr)
    }
}

impl Drop for HttpSim {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[path = "link_sim_test.rs"]
mod tests;
