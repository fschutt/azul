//! One request of a visitor, passed to the app and back.
//!
//! The proxy sends the request over the unix socket with `X-Azrun-Site` (and `X-Azrun-Version` for a preview). This module reads the
//! body first, within the `body_mb` of the site (kept in memory up to a cap, in a file of the runner above it), so that a slow
//! upload never holds a place of the gate. The files of one site, and of all sites, have only so much of the disk ([`crate::bodies::Space`]):
//! the visitor who would take more gets a 507. It then takes a place at the gate of the site (a database file is touched by one
//! request at a time), opens a connection to the loopback port of the app and sends the request with the headers an app behind a
//! proxy needs: `Host` as the visitor wrote it, `X-Forwarded-Proto`, `X-Forwarded-Host`, `X-Forwarded-For` as the proxy set it and an
//! `X-Request-Id`. Hop-by-hop headers and the `X-Azrun-` headers stay behind.
//!
//! The answer goes back with `Connection: close`: a body with a length keeps it, any other goes in chunks, so the proxy can tell a
//! whole answer from one that the app broke off (the last chunk is missing then). `Server` and `X-Powered-By` of the app are dropped.
//!
//! The app has its place for as long as it writes its answer, and not for as long as the visitor reads it ([`crate::ahead`]).
//!
//! A request has `request_seconds`, whatever it does with them: compute, write or wait for a database. Then the visitor gets a 504, or an
//! answer that ends early, and the process is restarted, because a thread of PHP cannot be interrupted.
//!
//! The log gets one line for each request: the id, the method, the path (never the query, a cookie or an address), the status, the
//! milliseconds, the bytes of the body and the version.
//!
//! A `GET` or `HEAD` for a path under a static route that reads a persistent folder (`from = "mount:NAME"`) is answered here, from the
//! file, without a place at the gate and without the app: a plain file of the folder, found without a dotfile, a `..`, a link that
//! leaves the folder or a name that PHP would run. What is not served this way goes to the app as it came.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    net::TcpStream,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use azlin_sdt::rng::{OsRng, Rng};
use azul_storage::beneath::Stat;

use crate::{
    ahead::{self, Ahead, End, Next, Pace},
    bodies::{NoSpace, Space},
    files,
    gate::{Denied, Permit, Rank},
    http::{self, Framing, ReadError, Request},
    instance::{Entered, Instance, Reached},
    logs,
    mounts,
    runner::{Entry, Runner},
    stands::Stands,
    words::runs_as_code,
};

/// The answers of an app may have a longer head than the requests of a visitor.
const ANSWER_HEAD_FACTOR: usize = 4;
/// The most seconds that somebody who writes or is signed in waits for a place.
const PATIENCE: u64 = 30;
/// How many times the queue of the readers who writes, buys or is signed in may wait in.
pub(crate) const PERSONS: usize = 2;
/// Interim answers (`100 Continue`) that are skipped before the real one.
const MAX_INTERIM: usize = 4;

/// Why the runner does not keep a body.
enum NotKept {
    NoSpace(NoSpace),
    Failed(io::Error),
}

impl NotKept {
    /// The sentence for the visitor. What the system said goes into the log of the site alone.
    fn sentence(&self) -> &'static str {
        match self {
            NotKept::NoSpace(why) => why.sentence(),
            NotKept::Failed(_) => "the runner cannot keep the body of the request",
        }
    }

    /// The words for the log.
    fn words(&self) -> String {
        match self {
            NotKept::NoSpace(why) => why.sentence().to_string(),
            NotKept::Failed(error) => format!("the runner cannot keep the body of the request: {error}"),
        }
    }
}

/// The body of a request: in memory up to a cap, then in a file of the runner.
struct Spool {
    memory: Vec<u8>,
    memory_cap: usize,
    /// It has no name any more: the system takes it away when it is closed, also when this program ends in the middle of a request.
    file: Option<File>,
    length: u64,
    dir: PathBuf,
    name: String,
    space: Space,
    failed: Option<NotKept>,
}

impl Spool {
    fn new(dir: PathBuf, memory_cap: usize, name: String, space: Space) -> Spool {
        Spool { memory: Vec::new(), memory_cap, file: None, length: 0, dir, name, space, failed: None }
    }

    fn spill(&mut self) -> io::Result<()> {
        let path = self.dir.join(&self.name);
        let mut file = OpenOptions::new().create_new(true).read(true).write(true).mode(0o600).open(&path)?;
        fs::remove_file(&path)?;
        file.write_all(&self.memory)?;
        self.memory = Vec::new();
        self.file = Some(file);
        Ok(())
    }

    fn send(&mut self, out: &mut dyn Write) -> io::Result<()> {
        match &mut self.file {
            Some(file) => {
                file.seek(SeekFrom::Start(0))?;
                io::copy(file, out).map(|_| ())
            }
            None => out.write_all(&self.memory),
        }
    }
}

impl Spool {
    fn store(&mut self, buffer: &[u8]) -> Result<(), NotKept> {
        if self.file.is_none() {
            if self.memory.len() + buffer.len() <= self.memory_cap {
                self.memory.extend_from_slice(buffer);
                return Ok(());
            }
            // The folder is there before the disk is asked what is free.
            mounts::make_private_dir(&self.dir).map_err(NotKept::Failed)?;
        }
        self.space.up_to(self.length + buffer.len() as u64, &self.dir).map_err(NotKept::NoSpace)?;
        if self.file.is_none() {
            self.spill().map_err(NotKept::Failed)?;
        }
        match &mut self.file {
            Some(file) => file.write_all(buffer).map_err(NotKept::Failed),
            None => Ok(()),
        }
    }
}

impl Write for Spool {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self.store(buffer) {
            Ok(()) => {
                self.length += buffer.len() as u64;
                Ok(buffer.len())
            }
            Err(why) => {
                self.failed = Some(why);
                Err(io::Error::from(io::ErrorKind::StorageFull))
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A reader of the app's connection that gives up when the time of the request is over, however slowly the bytes come.
struct Limited {
    stream: TcpStream,
    deadline: Instant,
}

impl Read for Limited {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self.deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))?;
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buffer)
    }
}

/// How long an app may go on writing after the visitor has closed the page. Then azrun closes the connection to the app.
static WRITES_ON: Duration = Duration::from_secs(1);

/// Passes an answer on to what is kept for the visitor. When the visitor closes the page early, the rest of the answer is read and dropped, because
/// the app still works on that request: the next visitor gets the process when it has finished. An app that keeps writing gets a closed connection
/// after [`WRITES_ON`], which ends the page.
struct UntilGone<'a> {
    inner: &'a mut dyn Write,
    gone: Option<Instant>,
}

impl Write for UntilGone<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self.gone {
            Some(since) if since.elapsed() > WRITES_ON => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
            Some(_) => Ok(buffer.len()),
            None => match self.inner.write(buffer) {
                Ok(written) => Ok(written),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => Err(error),
                Err(_) => {
                    self.gone = Some(Instant::now());
                    Ok(buffer.len())
                }
            },
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Why a request ends without the answer of the app.
struct Failure {
    status: u16,
    text: String,
    retry_after: Option<u64>,
    restart: bool,
}

impl Failure {
    fn new(status: u16, text: impl Into<String>) -> Failure {
        Failure { status, text: text.into(), retry_after: Some(5), restart: false }
    }
}

fn hop_by_hop(name: &str) -> bool {
    ["connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade"].iter().any(|word| name.eq_ignore_ascii_case(word))
}

/// The id of a request: the one the proxy sent when it is plain, else a random one.
fn request_id(request: &Request) -> String {
    if let Some(given) = request.header("X-Request-Id") {
        if !given.is_empty() && given.len() <= 64 && given.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.') {
            return given.to_string();
        }
    }
    let mut bytes = [0u8; 8];
    let mut random = OsRng;
    if random.fill(&mut bytes).is_err() {
        bytes = (logs::now() ^ u64::from(std::process::id())).to_le_bytes();
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The head that the app gets.
fn app_head(request: &Request, instance: &Instance, id: &str, length: u64) -> String {
    let mut head = format!("{} {} HTTP/1.1\r\n", request.method, request.target);
    let host = request.header("Host").map(str::to_string);
    let forwarded_host = request.header("X-Forwarded-Host").map(str::to_string);
    head.push_str(&format!("Host: {}\r\n", host.or_else(|| forwarded_host.clone()).unwrap_or_else(|| instance.plan.host.clone())));
    for (name, value) in &request.headers {
        let lower = name.to_ascii_lowercase();
        if hop_by_hop(name) || lower == "content-length" || lower == "expect" || lower == "host" || lower.starts_with("x-azrun-") || lower == "x-request-id" {
            continue;
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if request.header("X-Forwarded-Proto").is_none() {
        head.push_str("X-Forwarded-Proto: http\r\n");
    }
    if forwarded_host.is_none() {
        head.push_str(&format!("X-Forwarded-Host: {}\r\n", request.header("Host").unwrap_or(&instance.plan.host)));
    }
    head.push_str(&format!("X-Request-Id: {id}\r\nConnection: close\r\n"));
    if length > 0 || matches!(request.method.as_str(), "POST" | "PUT" | "PATCH") {
        head.push_str(&format!("Content-Length: {length}\r\n"));
    }
    head.push_str("\r\n");
    head
}

/// The header that marks an answer made by the runner (a refusal), as opposed to an answer of the app: the proxy shows its own page for
/// the first and passes the second on.
pub const REFUSAL_HEADER: &str = "X-Azrun-Refusal";

/// The header that names the version an answer comes from. While a new version starts, the one before answers for the live site.
pub const VERSION_HEADER: &str = "X-Azrun-Version";

/// The header of an answer that is a file of a folder the app writes to: the runner took it from there, and the app was not asked.
pub const FILE_HEADER: &str = "X-Azrun-File";

/// Whether a header is one of the runner's own: the app cannot send one.
#[must_use]
pub fn is_own_header(name: &str) -> bool {
    name.get(..8).is_some_and(|start| start.eq_ignore_ascii_case("x-azrun-"))
}

pub(crate) fn refuse(writer: &mut dyn Write, status: u16, text: &str, retry_after: Option<u64>, app: Stands) {
    let mut headers = vec![("Content-Type", "text/plain; charset=utf-8".to_string()), (REFUSAL_HEADER, app.word().to_string())];
    if let Some(seconds) = retry_after {
        headers.push(("Retry-After", seconds.to_string()));
    }
    let _ = http::write_answer(writer, status, &headers, format!("{text}\n").as_bytes());
}

/// How an exchange with the app ended after the head of the answer was sent.
struct Done {
    status: u16,
    bytes: u64,
    note: Option<String>,
    /// The app held the request over its time: it is restarted.
    restart: bool,
}

/// What the answer to the visitor needs of the app's answer: how its body ends.
enum Body {
    None,
    Fixed(u64),
    Chunked,
    UntilClose,
}

/// How the copy of a body ended.
struct Copied {
    app: Result<(), ReadError>,
    /// The visitor was gone before the end.
    gone: bool,
}

/// Copies the body of an answer for a visitor who is there, or has `gone` before.
fn take_body(app: &mut BufReader<Limited>, body: &Body, kept: &mut dyn Write, gone: Option<Instant>) -> Copied {
    let mut sink = UntilGone { inner: kept, gone };
    let copied = match body {
        Body::None => Ok(()),
        Body::Fixed(length) => http::copy_fixed(app, *length, &mut sink),
        Body::Chunked => http::read_chunked(app, u64::MAX, &mut sink).map(|_| ()),
        Body::UntilClose => io::copy(app, &mut sink).map(|_| ()).map_err(ReadError::Io),
    };
    Copied { app: copied, gone: sink.gone.is_some() }
}

/// What a request holds of the app: the process that makes its page, the place at the gate, and the version. It gives them back once, when the app has
/// written its answer.
struct Places<'a> {
    instance: &'a Instance,
    held: Mutex<Option<(Reached, Permit, Entered)>>,
}

impl Places<'_> {
    fn leave(&self, restart: bool) {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some((reached, permit, entered)) = held {
            // Before the place is free: the next one in the queue must not be given to a process that hangs.
            if restart {
                self.instance.over_time(&reached);
            }
            drop(reached);
            drop(permit);
            drop(entered);
        }
    }
}

/// Sends the visitor what is kept for him, until the end of the answer. Returns the bytes of the body that he took.
fn send_ahead(ahead: &Ahead, in_chunks: bool, writer: &mut dyn Write) -> u64 {
    let mut buffer = Vec::new();
    let mut bytes = 0;
    loop {
        let sent = match ahead.next(&mut buffer) {
            Ok(Next::Bytes) if in_chunks => http::Chunks::new(&mut *writer).write_all(&buffer),
            Ok(Next::Bytes) => writer.write_all(&buffer),
            Ok(Next::End(end)) => {
                // Without its last chunk the proxy sees that the answer is not whole.
                // drop: whoever is gone now has read all of it but its end
                let _ = if in_chunks && end == End::Whole { http::Chunks::new(&mut *writer).end() } else { writer.flush() };
                return bytes;
            }
            Err(error) => Err(error),
        };
        if sent.is_err() {
            ahead.visitor_is_gone();
            return bytes;
        }
        bytes += buffer.len() as u64;
    }
}

#[allow(clippy::too_many_arguments)]
fn exchange(instance: &Instance, request: &Request, id: &str, spool: &mut Spool, mut stream: TcpStream, writer: &mut dyn Write, deadline: Instant, head_bytes: usize, head_sent: &mut bool, ahead: &Ahead, places: &Places<'_>) -> Result<Done, Failure> {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(instance.plan.run.limits.request_seconds.max(1))));
    let sent = (|| {
        stream.write_all(app_head(request, instance, id, spool.length).as_bytes())?;
        spool.send(&mut stream)?;
        stream.flush()
    })();
    if let Err(error) = sent {
        if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) {
            return Err(Failure { status: 504, text: format!("the app did not take the request within {} seconds", instance.plan.run.limits.request_seconds), retry_after: Some(30), restart: true });
        }
        return Err(Failure::new(502, format!("the app closed the connection before it had the request: {error}")));
    }
    let mut app = BufReader::new(Limited { stream, deadline });
    let mut answer = None;
    for _ in 0..MAX_INTERIM {
        match http::read_answer(&mut app, head_bytes * ANSWER_HEAD_FACTOR) {
            Ok(found) if (100..200).contains(&found.status) && found.status != 101 => {}
            Ok(found) => {
                answer = Some(found);
                break;
            }
            Err(error) if error.is_timeout() => {
                return Err(Failure { status: 504, text: format!("the app did not answer within {} seconds", instance.plan.run.limits.request_seconds), retry_after: Some(30), restart: true });
            }
            Err(ReadError::Closed) => return Err(Failure::new(502, "the app closed the connection without an answer")),
            Err(ReadError::TooLarge) => return Err(Failure::new(502, format!("the answer of the app has a head over {} KiB", head_bytes * ANSWER_HEAD_FACTOR / 1024))),
            Err(ReadError::Bad(why)) => return Err(Failure::new(502, format!("the app answered something that is no HTTP: {why}"))),
            Err(other) => return Err(Failure::new(502, format!("the answer of the app cannot be read: {other:?}"))),
        }
    }
    let Some(answer) = answer else { return Err(Failure::new(502, "the app answered with interim answers only")) };
    instance.people.answered(request, &answer.headers);
    let no_body = request.method == "HEAD" || matches!(answer.status, 204 | 304);
    let body = if no_body {
        Body::None
    } else {
        match http::framing(&answer.headers) {
            Ok(Framing::Fixed(length)) => Body::Fixed(length),
            Ok(Framing::Chunked) => Body::Chunked,
            Ok(Framing::None) => Body::UntilClose,
            Err(why) => return Err(Failure::new(502, format!("the app answered with a body length that cannot be read: {why}"))),
        }
    };
    let reason = if !answer.reason.is_empty() && answer.reason.len() <= 64 && answer.reason.bytes().all(|b| (b' '..0x7f).contains(&b)) { answer.reason.clone() } else { http::reason(answer.status).to_string() };
    let mut head = format!("HTTP/1.1 {} {reason}\r\nConnection: close\r\n{VERSION_HEADER}: {}\r\n", answer.status, instance.plan.version);
    for (name, value) in &answer.headers {
        if hop_by_hop(name) || is_own_header(name) || name.eq_ignore_ascii_case("server") || name.eq_ignore_ascii_case("x-powered-by") {
            continue;
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    let in_chunks = matches!(body, Body::Chunked | Body::UntilClose);
    if in_chunks {
        head.push_str("Transfer-Encoding: chunked\r\n");
    }
    head.push_str("\r\n");
    *head_sent = true;
    let gone = writer.write_all(head.as_bytes()).err().map(|_| Instant::now());
    if gone.is_some() {
        ahead.visitor_is_gone();
    }
    let app = Mutex::new(Some(app));
    let ended = Mutex::new(None);
    // Takes the answer of the app, and then the app is free. A fault in it costs this answer.
    let take = || {
        crate::fault::hold("azrun", &azlin_contain::Wall::new(), "one answer", || {
            let mut kept = ahead.from_the_app(deadline);
            let Some(mut app) = app.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
            let copied = take_body(&mut app, &body, &mut kept, gone);
            // The connection closes before the next request goes to the app.
            drop(app);
            if copied.app.is_ok() && !copied.gone {
                kept.is_whole();
            }
            let how = how_it_ended(copied, ahead.pace(), instance, deadline);
            places.leave(how.1);
            *ended.lock().unwrap_or_else(PoisonError::into_inner) = Some(how);
        });
    };
    let bytes = if matches!(body, Body::None) {
        take();
        send_ahead(ahead, in_chunks, writer)
    } else {
        thread::scope(|scope| {
            // Without another thread the answer is taken first and sent then.
            if thread::Builder::new().name("azrun-answer".to_string()).spawn_scoped(scope, take).is_err() {
                take();
            }
            send_ahead(ahead, in_chunks, writer)
        })
    };
    let (note, restart) = ended.into_inner().unwrap_or_else(PoisonError::into_inner).unwrap_or((Some("azrun has a fault".to_string()), false));
    Ok(Done { status: answer.status, bytes, note, restart })
}

/// The words for the log, and whether the app is started again: it held the request over its time.
fn how_it_ended(copied: Copied, pace: Pace, instance: &Instance, deadline: Instant) -> (Option<String>, bool) {
    match copied.app {
        _ if pace == Pace::OfTheVisitor => (Some("the visitor reads too slowly, and there is no room on the disk to keep the answer".to_string()), false),
        Ok(()) if copied.gone => (Some("the visitor went away".to_string()), false),
        Ok(()) => (None, false),
        Err(error) if Instant::now() >= deadline || error.is_timeout() => (Some(format!("the app did not finish its answer within {} seconds", instance.plan.run.limits.request_seconds)), true),
        Err(_) if copied.gone => (Some("the visitor went away".to_string()), false),
        Err(error) => (Some(format!("the answer ended early: {error:?}")), false),
    }
}

/// The type of a file for the visitor, by its extension. Types that a browser runs on the page of the site (html, svg, js, xml) are sent
/// as bytes, so a file that a visitor uploaded cannot act as a page of the site.
fn content_type_of(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension).to_ascii_lowercase();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "pdf" => "application/pdf",
        "txt" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "zip" => "application/zip",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// The folder of a persistent folder with other forms of its pictures: `.azl-pic/webp/2026/12/a.jpg` is `2026/12/a.jpg` as WebP. The site makes
/// them (its plugin does, for WordPress), and no visitor reaches a name with a dot at its start.
static FORMS: [(&str, &str); 2] = [("avif", "image/avif"), ("webp", "image/webp")];
static FORMS_DIR: &str = ".azl-pic";
/// The nanoseconds of a second.
const SECOND: u64 = 1_000_000_000;

/// A file of a persistent folder that a static route names, opened for one request.
struct MountFile {
    file: File,
    length: u64,
    etag: String,
    kind: &'static str,
    /// A picture: which form of it goes out depends on the `Accept` of the browser.
    varies: bool,
}

/// Finds the file that a static route of the version reads for `request`: the longest prefix that the decoded path starts with, the rest
/// of the path as plain names (none empty, none starting with a dot, no backslash), a plain file inside the folder that no link leads to.
/// `None` for everything else, which the app answers.
fn mount_file(instance: &Instance, request: &Request) -> Option<MountFile> {
    let path = http::percent_decode(request.path())?;
    let route = instance.plan.statics.iter().filter(|route| path.starts_with(&route.prefix)).max_by_key(|route| route.prefix.len())?;
    let relative = &path[route.prefix.len()..];
    if relative.is_empty() || relative.split('/').any(|part| part.is_empty() || part.starts_with('.') || part.contains('\\')) {
        return None;
    }
    let name = relative.rsplit('/').next()?;
    if runs_as_code(name) {
        return None;
    }
    let (host, persist) = instance.mounts().iter().find_map(|mount| mount.persist.as_ref().filter(|persist| persist.name == route.mount).map(|persist| (&mount.host, persist)))?;
    // Behind the own folder of a preview is the live one, which its app cannot reach.
    let (base, (mut file, mut opened)) = std::iter::once(host).chain(&persist.behind).find_map(|base| Some((base, files::open(base, relative)?)))?;
    let mut kind = content_type_of(name);
    let varies = matches!(kind, "image/jpeg" | "image/png");
    if let Some(accept) = request.header("Accept").filter(|_| varies) {
        let forms = FORMS.iter().filter(|(_, kind)| azlin_sdt::text::accepts(accept, kind)).filter_map(|&(folder, kind)| Some((kind, files::open(base, &format!("{FORMS_DIR}/{folder}/{relative}"))?)));
        // The site gives a form the time of the picture it read. Another time is the one of the picture that was there before, also when that
        // one is newer: a picture that is put back keeps its old time.
        let same = |form: &Stat| form.mtime_ns / SECOND == opened.mtime_ns / SECOND;
        if let Some((form_kind, form)) = forms.filter(|(_, (_, form))| form.size > 0 && form.size < opened.size && same(form)).min_by_key(|(_, (_, form))| form.size) {
            (kind, (file, opened)) = (form_kind, form);
        }
    }
    let etag = format!("W/\"{:x}-{:x}-{:x}\"", opened.size, opened.mtime_ns / SECOND, opened.mtime_ns % SECOND);
    Some(MountFile { file, length: opened.size, etag, kind, varies })
}

/// Whether `request` is for a file of a folder that every server of the network has, and that is not here.
fn is_elsewhere(instance: &Instance, request: &Request) -> bool {
    let Some(path) = http::percent_decode(request.path()) else { return false };
    let Some(route) = instance.plan.statics.iter().filter(|route| path.starts_with(&route.prefix)).max_by_key(|route| route.prefix.len()) else { return false };
    let named = path.len() > route.prefix.len() && !path.ends_with('/') && !runs_as_code(&path);
    named && instance.mounts().iter().any(|mount| mount.persist.as_ref().is_some_and(|persist| persist.everywhere && persist.name == route.mount))
}

/// Answers a request from a file of a mount: the file with its type, length and ETag, or a 304 for a visitor that has this ETag already.
fn answer_file(instance: &Instance, request: &Request, found: MountFile, writer: &mut dyn Write, started: Instant) {
    let id = request_id(request);
    let same = |given: &str| given.split(',').any(|tag| tag.trim() == "*" || tag.trim().trim_start_matches("W/") == found.etag.trim_start_matches("W/"));
    let not_modified = request.header("If-None-Match").is_some_and(same);
    let mut headers = vec![("ETag", found.etag.clone()), ("X-Content-Type-Options", "nosniff".to_string()), (VERSION_HEADER, instance.plan.version.to_string()), (FILE_HEADER, "folder".to_string())];
    if found.varies {
        headers.push(("Vary", "Accept".to_string()));
    }
    let status = if not_modified { 304 } else { 200 };
    if !not_modified {
        headers.push(("Content-Type", found.kind.to_string()));
        headers.push(("Content-Length", found.length.to_string()));
    }
    let mut sent = 0;
    if http::write_head(writer, status, &headers).is_ok() && status == 200 && request.method == "GET" {
        sent = io::copy(&mut found.file.take(found.length), writer).unwrap_or(0);
        let _ = writer.flush();
    }
    instance.logs().line("request", &format!("{id} {} {} {status} {}ms {sent}B v{} (mount file)", request.method, request.path(), started.elapsed().as_millis(), instance.plan.version));
}

/// A request that may go to the app now, the process that makes its page, and the connection to it.
struct Admitted {
    permit: Permit,
    reached: Reached,
    app: TcpStream,
}

/// Why a request got no place in the app.
enum Turned {
    QueueFull,
    Busy,
    /// The app started again while the request was in the queue, and is not ready yet.
    Restarting,
    /// The process is there and there is no connection to it.
    NotReached(io::Error),
}

/// How a request stands in the queue for its place.
struct Queued {
    rank: Rank,
    /// The requests that may wait beside it.
    beside: usize,
    wait: Duration,
}

/// Waits for a place in the app. When its only process starts again meanwhile, the request gives its place back, so that the start is not held up, and
/// waits `patience` for the new process. A process that refuses the connection has ended: nothing of the request was sent, so it goes to another one.
fn place_in(entered: &Entered, queued: &Queued, patience: Duration) -> Result<Admitted, Turned> {
    let instance = entered.instance();
    let began = Instant::now();
    // However often it stands in the queue, it waits no longer than once.
    let (until, end) = (began + patience, began + patience.max(queued.wait));
    loop {
        let round = end.min(Instant::now() + queued.wait);
        let permit = instance.gate().acquire_as(queued.rank, 1, queued.beside, round.saturating_duration_since(Instant::now())).map_err(|denied| match denied {
            Denied::QueueFull => Turned::QueueFull,
            Denied::Waited => Turned::Busy,
        })?;
        if let Some(reached) = instance.reach(round) {
            match instance.ctx.callers.call(reached.port(), Duration::from_secs(5)) {
                Ok(app) => return Ok(Admitted { permit, reached, app }),
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                    instance.refuses(&reached);
                    continue;
                }
                Err(error) => return Err(Turned::NotReached(error)),
            }
        }
        drop(permit);
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || instance.wait_ready(left).is_err() {
            // With workers every process may be at work the whole time.
            return Err(if instance.port().is_some() { Turned::Busy } else { Turned::Restarting });
        }
    }
}

/// The body of `request`, which may pause as long as the proxy says in the head. A shorter time here would end uploads that the proxy still waits for.
/// `own` is the time for a request that does not say it. That happens during an update, while this runner is newer than the proxy.
fn body_of<'a, R: BufRead, C: Fn() -> Instant>(request: &Request, reader: &'a mut R, own: Duration, now: C) -> http::Paced<'a, R, C> {
    http::Paced::new(reader, crate::bridge::pause_of(request).unwrap_or(own), now)
}

/// Serves one request of a visitor. The answer is written to `writer`; `reader` holds the body. Returns whether the body of the
/// request was read to its end (when it was not, the caller reads and drops what is left before it closes the connection).
pub fn serve<R: BufRead>(runner: &Runner, request: &Request, reader: &mut R, writer: &mut dyn Write) -> bool {
    let started = Instant::now();
    let limits = &runner.context().limits;
    let Some(site) = request.header("X-Azrun-Site") else {
        refuse(writer, 400, "the request has no X-Azrun-Site header", None, Stands::NotKnown);
        return false;
    };
    let version = match request.header("X-Azrun-Version") {
        None => None,
        Some(text) => match text.parse::<u64>() {
            Ok(number) => Some(number),
            Err(_) => {
                refuse(writer, 400, "X-Azrun-Version is the number of a version", None, Stands::NotKnown);
                return false;
            }
        },
    };
    let patience = if request.header(crate::bridge::PATIENT).is_some() { Duration::from_secs(limits.start_wait_seconds) } else { Duration::ZERO };
    let entry = match runner.enter(site, version, patience) {
        Ok(entry) => entry,
        Err(refusal) => {
            refuse(writer, refusal.status, &refusal.text, refusal.retry_after, refusal.app);
            return false;
        }
    };
    // One budget for all waits for the app. The time that the visitor takes for his body is not one of them.
    let patience = patience.saturating_sub(started.elapsed());
    let (instance, entered) = match entry {
        Entry::Entered(entered) => (Arc::clone(entered.instance()), Ok(entered)),
        Entry::Closed(instance, refusal) => (instance, Err(refusal)),
    };
    let stands = || instance.stands();
    let Some(_connected) = instance.connect(limits.share_of_a_site()) else {
        refuse(writer, 503, "this site has as many connections as one site gets: try again in a moment", Some(5), Stands::Started);
        return false;
    };
    let framing = match http::framing(&request.headers) {
        Ok(framing) => framing,
        Err(why) => {
            refuse(writer, 400, why, None, stands());
            return false;
        }
    };
    if framing == Framing::None && matches!(request.method.as_str(), "GET" | "HEAD") {
        if let Some(found) = mount_file(&instance, request) {
            // The app has no part in it, and a long download holds no version back that is on its way out.
            drop(entered);
            answer_file(&instance, request, found, writer, started);
            return true;
        }
        if is_elsewhere(&instance, request) {
            // The mark lets the proxy ask the next server: the file may be on its way here.
            refuse(writer, 404, "there is no such file", None, stands());
            return true;
        }
    }
    let entered = match entered {
        Ok(entered) => entered,
        Err(refusal) => {
            refuse(writer, refusal.status, &refusal.text, refusal.retry_after, refusal.app);
            return framing == Framing::None;
        }
    };
    let coming = if framing == Framing::None {
        None
    } else {
        let from = request.header("X-Forwarded-For").and_then(|address| address.trim().parse().ok());
        let most = limits.bodies();
        match instance.bodies().one_from(from, most) {
            Ok(coming) => Some(coming),
            Err(too_many) => {
                refuse(writer, 503, &too_many.sentence(most), Some(5), Stands::Started);
                return false;
            }
        }
    };
    let run_limits = &instance.plan.run.limits;
    let body_cap = run_limits.body_mb.saturating_mul(1024 * 1024);
    let id = request_id(request);
    let space = instance.bodies().space(&runner.context().on_disk, limits.bodies_on_disk(body_cap));
    let mut spool = Spool::new(runner.context().home.join("spool"), limits.memory_body_bytes, format!("{}-{id}", std::process::id()), space);
    let too_large = format!("the body is over {} MiB, the limit of this site", run_limits.body_mb);
    if framing != Framing::None && request.header("Expect").is_some_and(|value| value.eq_ignore_ascii_case("100-continue")) {
        if matches!(framing, Framing::Fixed(length) if length > body_cap) {
            refuse(writer, 413, &too_large, None, stands());
            return false;
        }
        let _ = writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = writer.flush();
    }
    if framing != Framing::None && crate::bridge::pause_of(request).is_none() {
        instance.note(&format!("a request does not say in {} how long its body may pause, so the {} seconds of this runner count", crate::bridge::PAUSE, limits.read_seconds));
    }
    let mut body = body_of(request, reader, Duration::from_secs(limits.read_seconds), Instant::now);
    let read = match framing {
        Framing::None => Ok(()),
        Framing::Fixed(length) if length > body_cap => Err(ReadError::BodyTooLarge),
        Framing::Fixed(length) => http::copy_fixed(&mut body, length, &mut spool),
        Framing::Chunked => http::read_chunked(&mut body, body_cap, &mut spool).map(|_| ()),
    };
    if let Err(error) = read {
        if let Some(why) = &spool.failed {
            refuse(writer, 507, why.sentence(), Some(30), stands());
            instance.logs().line("request", &format!("{id} {} {} 507 {}ms 0B v{} ({})", request.method, request.path(), started.elapsed().as_millis(), instance.plan.version, why.words()));
            return false;
        }
        match error {
            ReadError::BodyTooLarge => refuse(writer, 413, &too_large, None, stands()),
            ReadError::Bad(why) => refuse(writer, 400, why, None, stands()),
            error if error.is_timeout() => refuse(writer, 408, "the body of the request did not arrive in time", None, stands()),
            _ => {}
        }
        return false;
    }
    drop(coming);
    let mut beside = usize::try_from(run_limits.queue).unwrap_or(usize::MAX);
    let mut seconds = run_limits.queue_seconds;
    // A page that the proxy asks for to keep it is a reader's: visitors may wait for it.
    let rank = instance.people.rank(request);
    match rank {
        // What somebody wrote is not lost because many read: it waits longer, behind a longer queue. The proxy itself waits
        // for the answer a little longer than a page may take, so the wait here is at most half of that.
        Rank::First => {
            beside = beside.saturating_mul(PERSONS);
            seconds = seconds.max((run_limits.request_seconds / 2).min(PATIENCE));
        }
        Rank::Reader => {}
    }
    let Admitted { permit, reached, app } = match place_in(&entered, &Queued { rank, beside, wait: Duration::from_secs(seconds) }, patience) {
        Ok(admitted) => admitted,
        Err(turned) => {
            let (text, app) = match turned {
                Turned::NotReached(error) => {
                    let text = format!("the app does not accept a connection: {error}");
                    refuse(writer, 502, &text, Some(5), stands());
                    instance.logs().line("request", &format!("{id} {} {} 502 {}ms 0B v{} ({text})", request.method, request.path(), started.elapsed().as_millis(), instance.plan.version));
                    return true;
                }
                Turned::QueueFull => ("the app is busy and its queue is full: try again in a moment", Stands::Started),
                Turned::Busy => ("the app is busy: try again in a moment", Stands::Started),
                Turned::Restarting => (
                    "the app is restarting: try again in a moment",
                    match stands() {
                        // Its process is about to be another one.
                        Stands::Started | Stands::Starting => Stands::Starting,
                        closed @ (Stands::Unset | Stands::Stopped | Stands::Failed | Stands::NotKnown) => closed,
                    },
                ),
            };
            refuse(writer, 503, text, Some(5), app);
            return true;
        }
    };
    let deadline = Instant::now() + Duration::from_secs(run_limits.request_seconds.max(1));
    let mut head_sent = false;
    let ahead = Ahead::new(runner.context().home.join("spool"), format!("{}-{id}-answer", std::process::id()), limits.memory_body_bytes.min(ahead::IN_MEMORY), instance.bodies().space(&runner.context().on_disk, limits.answers_on_disk()));
    let places = Places { instance: &instance, held: Mutex::new(Some((reached, permit, entered))) };
    let outcome = exchange(&instance, request, &id, &mut spool, app, writer, deadline, limits.head_bytes, &mut head_sent, &ahead, &places);
    // When the app has answered they are free already.
    places.leave(matches!(&outcome, Ok(Done { restart: true, .. }) | Err(Failure { restart: true, .. })));
    let done = match outcome {
        Ok(done) => done,
        Err(failure) => {
            if !head_sent {
                refuse(writer, failure.status, &failure.text, failure.retry_after, stands());
            }
            Done { status: failure.status, bytes: 0, note: Some(failure.text), restart: failure.restart }
        }
    };
    let mut line = format!("{id} {} {} {} {}ms {}B v{}", request.method, request.path(), done.status, started.elapsed().as_millis(), done.bytes, instance.plan.version);
    if let Some(note) = done.note {
        line.push_str(&format!(" ({note})"));
    }
    instance.logs().line("request", &line);
    true
}

#[cfg(test)]
#[path = "forward_test.rs"]
mod tests;
