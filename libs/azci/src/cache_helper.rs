//! The cache helper: one process of this program for each cache folder that holds the connection to cache.azlin.io for the builds of this
//! machine. Cargo starts a wrapper for each crate, and each wrapper on its own looks up the name and makes a connection and a TLS
//! handshake. A wrapper that finds the helper sends its request over a local socket, and the helper answers it on a connection that is
//! kept. The design is in briefs/azci_cache_daemon_design_2026-12-16.md.
//!
//! The helper is a transport. The wrapper holds the keys, judges every entry and writes every file; the helper writes the file `http.log` of the
//! cache folder, the lines of its requests (the same lines a wrapper writes for a request of its own). The socket and the lock file sit in the folder `run` of the node
//! folder (mode 0700). Every platform has an endpoint: a Unix socket on Linux and macOS (mode 0600, the owner of each connection is checked),
//! and on Windows a socket on 127.0.0.1 with a random token that the first frame of a connection carries.
//!
//! It owns the policy of reaching the host: the first wait of a request after a quiet minute is three times the normal wait, a request
//! that got no answer is made once more, and a host that fails is left alone for 60 seconds, then 120, 240, 480 and at most 600 (the first
//! success resets it). The pool list and its signature are kept in memory and asked for again with their ETag. It ends after
//! `AZCI_CACHE_HELPER_IDLE_S` seconds (600 by default) after the last request, or when a newer wrapper asks it to.

use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use azul_crypto::hash::HashRole;
use serde_json::{json, Value};

use crate::{
    cache,
    cache_http::{self, Remote, Sender, BACK_OFF_S, FIRST_WAIT_FACTOR},
    https::{Call, Client, Reply},
};

/// The number of the frames this build speaks; a helper with a lower number is asked to end by a wrapper that has a higher one.
pub const PROTOCOL: u32 = 1;
/// Seconds after the last request at which the helper ends, when `AZCI_CACHE_HELPER_IDLE_S` is unset.
pub const IDLE_S: u64 = 600;
/// The least and the most `AZCI_CACHE_HELPER_IDLE_S` may be.
pub const LEAST_IDLE_S: u64 = 1;
pub const MOST_IDLE_S: u64 = 86_400;
/// The longest the back-off of a host that keeps failing grows to, in seconds.
pub const MOST_BACK_OFF_S: u64 = 600;
/// After this many seconds since the last successful request the first request waits three times as long again.
const QUIET_S: u64 = 60;
/// The pool list and its signature are asked for again after this many seconds, with their ETag.
pub const REVALIDATE_S: u64 = 600;
/// The most bytes of the head of a frame, and of its body.
const MOST_HEAD_BYTES: usize = 1 << 20;
const MOST_BODY_BYTES: usize = 64 << 20;

/// `AZCI_CACHE_HELPER_IDLE_S`: seconds, 1 to 86400; any other text is replaced by the default.
pub fn idle_from(named: Option<&str>) -> u64 {
    named.map(str::trim).and_then(|t| t.parse::<u64>().ok()).map_or(IDLE_S, |n| n.clamp(LEAST_IDLE_S, MOST_IDLE_S))
}

/// Whether the helper is on: `AZCI_CACHE_HELPER=off` (or `0`) turns it off, and every request is made by the wrapper itself.
pub fn wanted(get: &dyn Fn(&str) -> Option<String>) -> bool {
    !matches!(get("AZCI_CACHE_HELPER").map(|v| v.trim().to_string()).as_deref(), Some("off" | "0"))
}

/// The back-off after the `failures`-th failure in a row, in seconds: 60, 120, 240, 480, then 600.
pub fn back_off_after(failures: u32) -> u64 {
    BACK_OFF_S.saturating_mul(1u64 << failures.saturating_sub(1).min(10)).min(MOST_BACK_OFF_S)
}

// ---------------------------------------------------------------------------------------------------------------------------------
// where the helper of a cache folder lives

/// The files of the helper of one cache folder, in the folder `run` of the node folder.
#[derive(Clone, Debug)]
pub struct Paths {
    pub folder: PathBuf,
    /// The Unix socket.
    pub socket: PathBuf,
    /// The lock that one helper of the folder holds.
    pub lock: PathBuf,
    /// The port and the token of the loopback endpoint, one on each line.
    pub port: PathBuf,
}

impl Paths {
    pub fn new(node_dir: &Path, cache_dir: &Path) -> Paths {
        let id = cache::id_of(HashRole::Id, &[cache_dir.as_os_str().as_encoded_bytes()]);
        let short: String = id.rsplit('-').next().unwrap_or("").chars().take(8).collect();
        let folder = node_dir.join("run");
        Paths { socket: folder.join(format!("{short}.sock")), lock: folder.join(format!("{short}.lock")), port: folder.join(format!("{short}.port")), folder }
    }

    /// The note for a system that leaves the access rights of the folder unchecked (every system but Unix). Unix gets none.
    pub fn rights_note(&self) -> Option<String> {
        rights_note_for(cfg!(unix), &self.folder)
    }

    /// The folder, made with mode 0700 when it is missing; an existing one is used only when it is the user's own and nobody else can enter.
    pub fn prepare(&self) -> Result<(), String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
            fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.folder).map_err(|e| format!("{}: {e}", self.folder.display()))?;
            let meta = fs::metadata(&self.folder).map_err(|e| format!("{}: {e}", self.folder.display()))?;
            // SAFETY: geteuid reads the user id of this process and always succeeds.
            if meta.uid() != unsafe { libc::geteuid() } {
                return Err(format!("{} belongs to another user", self.folder.display()));
            }
            if meta.mode() & 0o077 != 0 {
                fs::set_permissions(&self.folder, fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", self.folder.display()))?;
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            fs::create_dir_all(&self.folder).map_err(|e| format!("{}: {e}", self.folder.display()))
        }
    }
}

/// How a wrapper reaches the helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A Unix socket (Linux and macOS).
    Unix,
    /// A socket on 127.0.0.1 with a token (Windows; any system when `AZCI_CACHE_HELPER_SOCKET=loopback`).
    Loopback,
}

/// The longest path of a Unix socket that every system takes (the address holds 104 bytes on macOS and 108 on Linux, with the end byte).
const MOST_SOCKET_PATH: usize = 100;

impl Kind {
    pub fn here(get: &dyn Fn(&str) -> Option<String>) -> Kind {
        if cfg!(unix) && get("AZCI_CACHE_HELPER_SOCKET").as_deref() != Some("loopback") {
            Kind::Unix
        } else {
            Kind::Loopback
        }
    }

    /// `here`, and the socket on 127.0.0.1 when the path of the Unix socket is too long for the system (a deep node folder): the wrapper
    /// and the helper work out the same paths, so both choose the same.
    pub fn chosen(get: &dyn Fn(&str) -> Option<String>, paths: &Paths) -> Kind {
        match Kind::here(get) {
            Kind::Unix if paths.socket.as_os_str().len() > MOST_SOCKET_PATH => Kind::Loopback,
            kind => kind,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// the local connection and its frames

/// One connection between a wrapper and a helper.
pub enum Stream {
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixStream),
    Tcp(TcpStream),
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            #[cfg(unix)]
            Stream::Unix(s) => s.read(buf),
            Stream::Tcp(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            #[cfg(unix)]
            Stream::Unix(s) => s.write(buf),
            Stream::Tcp(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            #[cfg(unix)]
            Stream::Unix(s) => s.flush(),
            Stream::Tcp(s) => s.flush(),
        }
    }
}

impl Stream {
    fn set_read_timeout(&self, wait: Option<Duration>) -> io::Result<()> {
        match self {
            #[cfg(unix)]
            Stream::Unix(s) => s.set_read_timeout(wait),
            Stream::Tcp(s) => s.set_read_timeout(wait),
        }
    }

    /// Whether the other end is a process of this user. A loopback connection is judged by its token instead.
    fn from_this_user(&self) -> bool {
        match self {
            #[cfg(unix)]
            Stream::Unix(s) => peer_is_this_user(s),
            Stream::Tcp(_) => true,
        }
    }
}

#[cfg(unix)]
fn peer_is_this_user(stream: &std::os::unix::net::UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let fd = stream.as_raw_fd();
    // SAFETY: the calls read the credentials of the connection into values of the right size; geteuid reads the user id of this process.
    unsafe {
        #[cfg(target_os = "linux")]
        {
            let mut cred: libc::ucred = std::mem::zeroed();
            let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
            let done = libc::getsockopt(fd, libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut cred as *mut libc::ucred).cast(), &mut len);
            done == 0 && cred.uid == libc::geteuid()
        }
        #[cfg(not(target_os = "linux"))]
        {
            let (mut uid, mut gid): (libc::uid_t, libc::gid_t) = (0, 0);
            libc::getpeereid(fd, &mut uid, &mut gid) == 0 && uid == libc::geteuid()
        }
    }
}

fn write_frame(stream: &mut impl Write, head: &Value, body: &[u8]) -> io::Result<()> {
    let head = head.to_string().into_bytes();
    let mut frame = Vec::with_capacity(head.len() + body.len() + 12);
    frame.extend_from_slice(&u32::try_from(head.len()).unwrap_or(u32::MAX).to_be_bytes());
    frame.extend_from_slice(&head);
    frame.extend_from_slice(&(body.len() as u64).to_be_bytes());
    frame.extend_from_slice(body);
    stream.write_all(&frame)?;
    stream.flush()
}

fn read_frame(stream: &mut impl Read) -> io::Result<(Value, Vec<u8>)> {
    let bad = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text.to_string());
    let mut size = [0u8; 4];
    stream.read_exact(&mut size)?;
    let size = u32::from_be_bytes(size) as usize;
    if size > MOST_HEAD_BYTES {
        return Err(bad("the head of a frame is too long"));
    }
    let mut head = vec![0u8; size];
    stream.read_exact(&mut head)?;
    let mut size = [0u8; 8];
    stream.read_exact(&mut size)?;
    let size = u64::from_be_bytes(size);
    if size > MOST_BODY_BYTES as u64 {
        return Err(bad("the body of a frame is too long"));
    }
    let mut body = vec![0u8; size as usize];
    stream.read_exact(&mut body)?;
    let head = serde_json::from_slice(&head).map_err(|e| bad(&format!("the head of a frame is no JSON: {e}")))?;
    Ok((head, body))
}

/// The token of a loopback helper: 32 bytes of the random source of the system, as 64 hex digits.
fn random_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    azul_crypto::Rng::fill(&mut azul_crypto::rng::OsRng, &mut bytes).map_err(|_| "the system gives no random bytes for the token of the helper".to_string())?;
    Ok(crate::dircache::hex_of(&bytes))
}

/// Is `token` the token that the helper made? The compare takes the same time for every wrong token.
fn is_token(made: &str, token: Option<&str>) -> bool {
    token.is_some_and(|given| azul_crypto::ct::ct_eq(made.as_bytes(), given.as_bytes()))
}

/// The note for a system that leaves the access rights of `folder` unchecked (`checked` is false there).
fn rights_note_for(checked: bool, folder: &Path) -> Option<String> {
    (!checked).then(|| format!("the access rights of {} are not checked on this system", folder.display()))
}

/// The arguments of `icacls` that leave one access entry on `path`: full control for `user`, and the entries of the folder above cut off.
fn icacls_arguments(path: &Path, user: &str) -> Result<Vec<String>, String> {
    if user.is_empty() || user.chars().any(|c| c.is_control() || matches!(c, ':' | '/' | '\\' | ',' | '"' | '*' | '?' | '<' | '>' | '|')) {
        return Err(format!("the user name {user:?} cannot go into an icacls grant: the file keeps the access rights of its folder"));
    }
    Ok(vec![path.display().to_string(), "/inheritance:r".to_string(), "/grant:r".to_string(), format!("{user}:F")])
}

/// Leaves one access entry on a file, for this user: on Windows through `icacls`, on Unix `write_private` made the mode 0600 and the
/// note is none. A failure comes back as a note that names it.
fn restrict_to_user(path: &Path) -> Option<String> {
    #[cfg(windows)]
    {
        let user = std::env::var("USERNAME").unwrap_or_default();
        let arguments = match icacls_arguments(path, &user) {
            Ok(arguments) => arguments,
            Err(why) => return Some(why),
        };
        let ran = std::process::Command::new("icacls").args(arguments).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        match ran {
            Ok(status) if status.success() => None,
            Ok(status) => Some(format!("icacls ended with {status} on {}: the file keeps the access rights of its folder", path.display())),
            Err(e) => Some(format!("icacls: {e}: {} keeps the access rights of its folder", path.display())),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// A file that only this user reads, from its first byte: a file of an earlier run is replaced, and the new one is made with the
/// mode 0600 at once. (Windows gives it the access rights of its folder, and `restrict_to_user` narrows them.)
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
        file.write_all(text.as_bytes())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, text)
    }
}

/// Is `url` the address `base` or an address below it? The scheme and the host are compared as a whole, so
/// `https://cache.example.evil/` is another host than `https://cache.example`, and the path continues at a slash (`/v2` holds
/// `/v2/pool-list`, and `/v2x` is another path). A user part, a backslash, a space, a control character, a dot segment (`..`, `%2e%2e`) and
/// an encoded slash or backslash (`%2f`, `%5c`) in the path are refused.
fn is_below(base: &str, url: &str) -> bool {
    fn origin_and_path(address: &str) -> Option<(&str, &str)> {
        if address.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
            return None;
        }
        let (scheme, after) = address.split_once("://")?;
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        let host = &after[..end];
        if scheme.is_empty() || host.is_empty() || host.contains('@') {
            return None;
        }
        // a dot segment (plain or percent-encoded) or an encoded slash in the path may lead out of the base on the server
        let path = &after[end..];
        let path = path[..path.find(['?', '#']).unwrap_or(path.len())].to_ascii_lowercase();
        if path.contains("%2f") || path.contains("%5c") || path.split('/').any(|part| matches!(part, ".." | "%2e%2e" | ".%2e" | "%2e.")) {
            return None;
        }
        Some((&address[..scheme.len() + 3 + end], &after[end..]))
    }
    let (Some((base_origin, base_path)), Some((origin, path))) = (origin_and_path(base), origin_and_path(url)) else {
        return false;
    };
    if !origin.eq_ignore_ascii_case(base_origin) {
        return false;
    }
    let base_path = base_path.trim_end_matches('/');
    base_path.is_empty() || path == base_path || path.strip_prefix(base_path).is_some_and(|rest| rest.starts_with(['/', '?', '#']))
}

// ---------------------------------------------------------------------------------------------------------------------------------
// the helper

/// What the helper knows of the host: when it last answered, and how often it failed in a row.
#[derive(Debug, Default)]
pub struct Reach {
    failures: u32,
    down_until: Option<Instant>,
    last_ok: Option<Instant>,
}

impl Reach {
    /// The seconds the host is left alone, when it is.
    pub fn left(&self, now: Instant) -> Option<u64> {
        self.down_until.filter(|until| *until > now).map(|until| (until - now).as_secs().max(1))
    }

    /// Whether the first request after a quiet while waits three times as long.
    pub fn first_wait(&self, now: Instant) -> bool {
        self.last_ok.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(QUIET_S))
    }

    pub fn succeeded(&mut self, now: Instant) {
        self.failures = 0;
        self.down_until = None;
        self.last_ok = Some(now);
    }

    /// A failure: the host is left alone for the next back-off. Returns its seconds.
    pub fn failed(&mut self, now: Instant) -> u64 {
        self.failures = self.failures.saturating_add(1);
        let seconds = back_off_after(self.failures);
        self.down_until = Some(now + Duration::from_secs(seconds));
        seconds
    }
}

/// A pool list or its signature as the host sent it, kept for [`REVALIDATE_S`] seconds.
struct Kept {
    etag: String,
    reply: Reply,
    at: Instant,
}

/// What `serve` is given.
pub struct Settings {
    pub remote: Remote,
    pub idle: Duration,
    /// The cache folder: `http.log` is written there.
    pub cache_dir: PathBuf,
    pub paths: Paths,
    pub kind: Kind,
    /// How long the pool list is kept before it is asked for again (a test makes it short).
    pub revalidate: Duration,
}

struct Helper {
    remote: Remote,
    client: Client,
    reach: Mutex<Reach>,
    kept: Mutex<HashMap<String, Kept>>,
    revalidate: Duration,
    last_request: Mutex<Instant>,
    busy: AtomicUsize,
    stop: AtomicBool,
    token: Option<String>,
}

fn kept_path(url: &str) -> bool {
    url.ends_with("/v2/pool-list") || url.ends_with("/v2/pool-list.sig")
}

impl Helper {
    fn touch(&self) {
        *self.last_request.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }

    /// The answer for a request: from memory (the pool list), else from the host by the policy. The second value is the seconds the host is
    /// left alone, when it is.
    fn answer(&self, call: &Call) -> (Result<Reply, String>, Option<u64>) {
        let now = Instant::now();
        if kept_path(call.url) && call.method == "GET" {
            if let Some(reply) = self.from_memory(call, now) {
                return (Ok(reply), None);
            }
        }
        let first = {
            let reach = self.reach.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(left) = reach.left(now) {
                return (Err(format!("the host failed a short while ago: the helper leaves it alone for {left} more seconds")), Some(left));
            }
            reach.first_wait(now)
        };
        let tag = self.kept.lock().unwrap_or_else(|e| e.into_inner()).get(call.url).map(|k| k.etag.clone());
        let result = match (&tag, kept_path(call.url) && call.method == "GET") {
            (Some(etag), true) => {
                let headers = [("if-none-match", etag.clone())];
                let asked = Call { headers: &headers, ..*call };
                cache_http::policy_send(&self.client, &asked, first)
            }
            _ => cache_http::policy_send(&self.client, call, first),
        };
        let now = Instant::now();
        let mut reach = self.reach.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(reply) if reply.status < 500 => {
                reach.succeeded(now);
                drop(reach);
                (Ok(self.remember(call, reply)), None)
            }
            Ok(reply) => {
                let seconds = reach.failed(now);
                (Ok(reply), Some(seconds))
            }
            Err(why) => {
                let seconds = reach.failed(now);
                (Err(why), Some(seconds))
            }
        }
    }

    fn from_memory(&self, call: &Call, now: Instant) -> Option<Reply> {
        let kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        let held = kept.get(call.url)?;
        (now.duration_since(held.at) < self.revalidate).then(|| clone_reply(&held.reply))
    }

    /// A 200 for the pool list is kept with its ETag; a 304 renews what is kept and answers with it.
    fn remember(&self, call: &Call, reply: Reply) -> Reply {
        if !kept_path(call.url) || call.method != "GET" {
            return reply;
        }
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        match reply.status {
            200 => {
                if let Some(etag) = reply.header("etag").map(str::to_string) {
                    // a new serial replaces one that was kept: the other half of the pair is of the old serial, so it goes and is
                    // asked for again, and the list and the signature the helper gives are of one serial
                    let changed = kept.get(call.url).is_some_and(|held| held.etag != etag);
                    if changed {
                        let other = match call.url.strip_suffix(".sig") {
                            Some(list) => list.to_string(),
                            None => format!("{}.sig", call.url),
                        };
                        kept.remove(&other);
                    }
                    kept.insert(call.url.to_string(), Kept { etag, reply: clone_reply(&reply), at: Instant::now() });
                }
                reply
            }
            304 => match kept.get_mut(call.url) {
                Some(held) => {
                    held.at = Instant::now();
                    clone_reply(&held.reply)
                }
                None => reply,
            },
            _ => reply,
        }
    }
}

fn clone_reply(reply: &Reply) -> Reply {
    Reply { status: reply.status, retry_after: reply.retry_after, headers: reply.headers.clone(), body: reply.body.clone() }
}

fn call_of<'a>(head: &'a Value, body: &'a [u8], headers: &'a [(&'a str, String)]) -> Option<Call<'a>> {
    Some(Call {
        method: head["method"].as_str()?,
        url: head["url"].as_str()?,
        headers,
        body: (!body.is_empty()).then_some(body),
        seconds: head["seconds"].as_u64()?,
        most: head["most"].as_u64()?,
        redirects: 0,
    })
}

fn serve_connection(helper: &Helper, mut stream: Stream) {
    if !stream.from_this_user() {
        return;
    }
    let Ok((hello, _)) = read_frame(&mut stream) else { return };
    let hello = &hello["hello"];
    if let Some(token) = &helper.token {
        if !is_token(token, hello["token"].as_str()) {
            let _ = write_frame(&mut stream, &json!({"error": "the token is not the one of this helper"}), &[]);
            return;
        }
    }
    let answer = json!({"hello": {"protocol": PROTOCOL, "version": env!("CARGO_PKG_VERSION"), "remote": helper.remote.url, "pid": std::process::id()}});
    if write_frame(&mut stream, &answer, &[]).is_err() {
        return;
    }
    loop {
        let Ok((head, body)) = read_frame(&mut stream) else { return };
        helper.touch();
        match head["op"].as_str() {
            Some("exit") => {
                let _ = write_frame(&mut stream, &json!({"bye": true}), &[]);
                helper.stop.store(true, Ordering::SeqCst);
                return;
            }
            Some("send") => {
                helper.busy.fetch_add(1, Ordering::SeqCst);
                let reply = send_for(helper, &head, &body);
                helper.busy.fetch_sub(1, Ordering::SeqCst);
                helper.touch();
                let (head, body) = reply;
                if write_frame(&mut stream, &head, &body).is_err() {
                    return;
                }
            }
            _ => {
                if write_frame(&mut stream, &json!({"error": "the helper does not know this request"}), &[]).is_err() {
                    return;
                }
            }
        }
    }
}

fn send_for(helper: &Helper, head: &Value, body: &[u8]) -> (Value, Vec<u8>) {
    let headers: Vec<(String, String)> = head["headers"]
        .as_array()
        .map(|list| list.iter().filter_map(|pair| Some((pair[0].as_str()?.to_string(), pair[1].as_str()?.to_string()))).collect())
        .unwrap_or_default();
    let borrowed: Vec<(&str, String)> = headers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let Some(call) = call_of(head, body, &borrowed) else { return (json!({"error": "the request is not complete"}), Vec::new()) };
    if !is_below(&helper.remote.url, call.url) {
        return (json!({"error": "the helper sends requests to the shared cache only"}), Vec::new());
    }
    let (result, back_off) = helper.answer(&call);
    match result {
        Ok(reply) => (
            json!({"status": reply.status, "retry_after": reply.retry_after, "headers": reply.headers, "back_off_s": back_off}),
            reply.body,
        ),
        Err(why) => (json!({"error": why, "back_off_s": back_off}), Vec::new()),
    }
}

enum Listener {
    #[cfg(unix)]
    Unix(std::os::unix::net::UnixListener),
    Tcp(TcpListener),
}

impl Listener {
    fn accept(&self) -> io::Result<Stream> {
        match self {
            #[cfg(unix)]
            Listener::Unix(l) => l.accept().map(|(s, _)| Stream::Unix(s)),
            Listener::Tcp(l) => l.accept().map(|(s, _)| Stream::Tcp(s)),
        }
    }

    fn set_nonblocking(&self, on: bool) -> io::Result<()> {
        match self {
            #[cfg(unix)]
            Listener::Unix(l) => l.set_nonblocking(on),
            Listener::Tcp(l) => l.set_nonblocking(on),
        }
    }
}

/// The exclusive lock of a helper: `None` when another process holds it. The lock goes with the process.
fn take_lock(path: &Path) -> Result<Option<fs::File>, String> {
    let mut options = fs::OpenOptions::new();
    options.create(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // share mode 0: a second open of the file fails while the first process lives
        options.share_mode(0);
        return match options.open(path) {
            Ok(file) => Ok(Some(file)),
            Err(e) if e.raw_os_error() == Some(32) => Ok(None),
            Err(e) => Err(format!("{}: {e}", path.display())),
        };
    }
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let file = options.open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        // SAFETY: flock takes the descriptor of a file that is open.
        let taken = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        Ok(taken.then_some(file))
    }
}

/// Runs the helper until it is idle or told to end. Returns when another helper of the folder holds the lock (that helper serves the folder).
pub fn serve(settings: Settings) -> Result<(), String> {
    settings.paths.prepare()?;
    if let Some(note) = settings.paths.rights_note() {
        eprintln!("AzCI helper: {note}");
    }
    let Some(_lock) = take_lock(&settings.paths.lock)? else { return Ok(()) };
    let (listener, token) = match settings.kind {
        #[cfg(unix)]
        Kind::Unix => {
            let _ = fs::remove_file(&settings.paths.socket);
            let listener = std::os::unix::net::UnixListener::bind(&settings.paths.socket).map_err(|e| format!("{}: {e}", settings.paths.socket.display()))?;
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&settings.paths.socket, fs::Permissions::from_mode(0o600)).map_err(|e| format!("{}: {e}", settings.paths.socket.display()))?;
            }
            (Listener::Unix(listener), None)
        }
        #[cfg(not(unix))]
        Kind::Unix => return Err("this system has no Unix socket here".to_string()),
        Kind::Loopback => {
            let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).map_err(|e| format!("a loopback socket: {e}"))?;
            let token = random_token()?;
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            write_private(&settings.paths.port, &format!("{port}\n{token}\n")).map_err(|e| format!("{}: {e}", settings.paths.port.display()))?;
            if let Some(note) = restrict_to_user(&settings.paths.port) {
                eprintln!("AzCI helper: {note}");
            }
            (Listener::Tcp(listener), Some(token))
        }
    };
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let helper = Arc::new(Helper {
        remote: settings.remote.clone(),
        client: Client::new(0).logged(settings.cache_dir.join("http.log")),
        reach: Mutex::new(Reach::default()),
        kept: Mutex::new(HashMap::new()),
        revalidate: settings.revalidate,
        last_request: Mutex::new(Instant::now()),
        busy: AtomicUsize::new(0),
        stop: AtomicBool::new(false),
        token,
    });
    loop {
        match listener.accept() {
            Ok(stream) => {
                helper.touch();
                let _ = stream.set_read_timeout(None);
                let helper = helper.clone();
                thread::spawn(move || serve_connection(&helper, stream_blocking(stream)));
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(25)),
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
        let quiet = helper.last_request.lock().unwrap_or_else(|e| e.into_inner()).elapsed();
        if helper.stop.load(Ordering::SeqCst) || (quiet >= settings.idle && helper.busy.load(Ordering::SeqCst) == 0) {
            break;
        }
    }
    let _ = fs::remove_file(&settings.paths.socket);
    let _ = fs::remove_file(&settings.paths.port);
    Ok(())
}

/// A connection accepted from a listener in non-blocking mode is switched to blocking reads and writes.
fn stream_blocking(stream: Stream) -> Stream {
    match &stream {
        #[cfg(unix)]
        Stream::Unix(s) => {
            let _ = s.set_nonblocking(false);
        }
        Stream::Tcp(s) => {
            let _ = s.set_nonblocking(false);
        }
    }
    stream
}

// ---------------------------------------------------------------------------------------------------------------------------------
// the wrapper's side

/// What a helper said of itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hello {
    pub protocol: u32,
    pub version: String,
    pub remote: String,
}

/// Connects to the helper of `paths` and exchanges the first frames.
pub fn connect(paths: &Paths, kind: Kind) -> io::Result<(Stream, Hello)> {
    let mut stream = match kind {
        #[cfg(unix)]
        Kind::Unix => Stream::Unix(std::os::unix::net::UnixStream::connect(&paths.socket)?),
        #[cfg(not(unix))]
        Kind::Unix => return Err(io::Error::new(io::ErrorKind::Unsupported, "no Unix socket here")),
        Kind::Loopback => {
            let text = fs::read_to_string(&paths.port)?;
            let mut lines = text.lines();
            let port: u16 = lines.next().and_then(|p| p.trim().parse().ok()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no port"))?;
            let token = lines.next().unwrap_or("").to_string();
            let tcp = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(500))?;
            let mut stream = Stream::Tcp(tcp);
            stream.set_read_timeout(Some(Duration::from_secs(5)))?;
            write_frame(&mut stream, &json!({"hello": {"protocol": PROTOCOL, "version": env!("CARGO_PKG_VERSION"), "token": token}}), &[])?;
            return finish_hello(stream);
        }
    };
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    write_frame(&mut stream, &json!({"hello": {"protocol": PROTOCOL, "version": env!("CARGO_PKG_VERSION")}}), &[])?;
    finish_hello(stream)
}

fn finish_hello(mut stream: Stream) -> io::Result<(Stream, Hello)> {
    let (head, _) = read_frame(&mut stream)?;
    let hello = &head["hello"];
    let (Some(protocol), Some(remote)) = (hello["protocol"].as_u64(), hello["remote"].as_str()) else {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, head["error"].as_str().unwrap_or("the helper did not greet").to_string()));
    };
    let hello = Hello { protocol: u32::try_from(protocol).unwrap_or(0), version: hello["version"].as_str().unwrap_or("").to_string(), remote: remote.to_string() };
    stream.set_read_timeout(None)?;
    Ok((stream, hello))
}

/// Asks the helper behind `stream` to end.
fn ask_to_end(mut stream: Stream) {
    let _ = write_frame(&mut stream, &json!({"op": "exit"}), &[]);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = read_frame(&mut stream);
}

/// A sender that asks the helper. A request for a helper that has gone, or whose frames are broken, is made by the fallback.
pub struct ViaHelper {
    paths: Paths,
    kind: Kind,
    idle: Mutex<Vec<Stream>>,
    broken: AtomicBool,
    back_off: Mutex<Option<u64>>,
    fallback: cache_http::Direct,
}

impl ViaHelper {
    fn take(&self) -> io::Result<Stream> {
        if let Some(stream) = self.idle.lock().unwrap_or_else(|e| e.into_inner()).pop() {
            return Ok(stream);
        }
        connect(&self.paths, self.kind).map(|(stream, _)| stream)
    }

    fn ask(&self, call: &Call) -> io::Result<(Value, Vec<u8>, Stream)> {
        let mut stream = self.take()?;
        // the helper may wait three times the wait, retry once, and then answer: the wrapper waits that long and a few seconds more
        let wait = call.seconds.saturating_mul(FIRST_WAIT_FACTOR).saturating_mul(2).saturating_add(5);
        stream.set_read_timeout(Some(Duration::from_secs(wait)))?;
        let headers: Vec<[&str; 2]> = call.headers.iter().map(|(k, v)| [*k, v.as_str()]).collect();
        let head = json!({"op": "send", "method": call.method, "url": call.url, "headers": headers, "seconds": call.seconds, "most": call.most});
        write_frame(&mut stream, &head, call.body.unwrap_or(&[]))?;
        let (head, body) = read_frame(&mut stream)?;
        Ok((head, body, stream))
    }
}

impl Sender for ViaHelper {
    fn send(&self, call: &Call) -> Result<Reply, String> {
        if self.broken.load(Ordering::SeqCst) {
            return self.fallback.send(call);
        }
        let (head, body, stream) = match self.ask(call) {
            Ok(done) => done,
            Err(_) => {
                self.broken.store(true, Ordering::SeqCst);
                return self.fallback.send(call);
            }
        };
        self.idle.lock().unwrap_or_else(|e| e.into_inner()).push(stream);
        *self.back_off.lock().unwrap_or_else(|e| e.into_inner()) = head["back_off_s"].as_u64();
        if let Some(why) = head["error"].as_str() {
            return Err(why.to_string());
        }
        let headers = head["headers"]
            .as_array()
            .map(|list| list.iter().filter_map(|pair| Some((pair[0].as_str()?.to_string(), pair[1].as_str()?.to_string()))).collect())
            .unwrap_or_default();
        Ok(Reply { status: u16::try_from(head["status"].as_u64().unwrap_or(0)).unwrap_or(0), retry_after: head["retry_after"].as_u64(), headers, body })
    }

    fn back_off_s(&self) -> Option<u64> {
        *self.back_off.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What a wrapper does to get a helper.
pub enum Outcome {
    /// A helper answered and speaks for the remote of this build.
    Found(ViaHelper),
    /// No helper answered: one is being started, and this request is made by the wrapper itself.
    Starting,
    /// The wrapper makes its requests itself (the run folder fails its checks, or the helper serves another remote or speaks a newer protocol).
    Direct,
}

/// Finds the helper of `paths` and checks its greeting. A helper with a lower protocol number is asked to end and a new one is started; a
/// socket that nobody listens at is removed (while no helper holds the lock) and a helper is started. `start` starts one (the program
/// that runs `azci cache helper`), and runs on its own.
pub fn find(paths: &Paths, kind: Kind, remote: &Remote, cache_dir: &Path, start: &dyn Fn()) -> Outcome {
    if paths.prepare().is_err() {
        return Outcome::Direct;
    }
    match connect(paths, kind) {
        Ok((stream, hello)) if hello.protocol >= PROTOCOL && hello.remote == remote.url => {
            let fallback = cache_http::Direct::new(Client::new(0).logged(cache_dir.join("http.log")));
            Outcome::Found(ViaHelper { paths: paths.clone(), kind, idle: Mutex::new(vec![stream]), broken: AtomicBool::new(false), back_off: Mutex::new(None), fallback })
        }
        Ok((stream, hello)) if hello.protocol < PROTOCOL => {
            ask_to_end(stream);
            let gone = Instant::now() + Duration::from_secs(2);
            while connect(paths, kind).is_ok() && Instant::now() < gone {
                thread::sleep(Duration::from_millis(50));
            }
            start();
            Outcome::Starting
        }
        Ok(_) => Outcome::Direct,
        Err(e) => {
            // nobody answers: with the lock free the socket is stale and goes; then a helper is started
            if matches!(take_lock(&paths.lock), Ok(Some(_))) {
                if e.kind() != io::ErrorKind::NotFound {
                    let _ = fs::remove_file(&paths.socket);
                }
                start();
                Outcome::Starting
            } else {
                // another process is starting one right now
                Outcome::Starting
            }
        }
    }
}

/// Starts `azci cache helper` for `cache_dir`, detached, when this program is `azci`.
pub fn start_detached(cache_dir: &Path) {
    let Ok(exe) = std::env::current_exe() else { return };
    if exe.file_stem().and_then(|s| s.to_str()) != Some("azci") {
        return;
    }
    let mut command = Command::new(exe);
    command.args(["cache", "helper", "--dir"]).arg(cache_dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        command.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    let _ = command.spawn();
}

/// The sender of a wrapper for `remote`: the helper when one answers, and the wrapper's own requests otherwise.
pub fn sender_for(get: &dyn Fn(&str) -> Option<String>, cache_dir: &Path, remote: &Remote) -> Option<ViaHelper> {
    if !wanted(get) {
        return None;
    }
    let node_dir = crate::nodehome::node_dir_in(get).ok()?;
    let paths = Paths::new(&node_dir, cache_dir);
    match find(&paths, Kind::chosen(get, &paths), remote, cache_dir, &|| start_detached(cache_dir)) {
        Outcome::Found(via) => Some(via),
        Outcome::Starting | Outcome::Direct => None,
    }
}

/// `azci cache helper`: serves until idle. `get` reads the environment.
pub fn run(get: &dyn Fn(&str) -> Option<String>, cache_dir: &Path, idle_s: Option<u64>, release_key_is_there: bool) -> Result<u8, String> {
    let Some(remote) = cache_http::remote_from(get, release_key_is_there) else { return Err("the shared cache is off (AZCI_CACHE_REMOTE names its address), so there is no helper to run".to_string()) };
    let node_dir = crate::nodehome::node_dir_in(get)?;
    let idle = idle_s.unwrap_or_else(|| idle_from(get("AZCI_CACHE_HELPER_IDLE_S").as_deref()));
    let paths = Paths::new(&node_dir, cache_dir);
    serve(Settings {
        remote,
        idle: Duration::from_secs(idle),
        cache_dir: cache_dir.to_path_buf(),
        kind: Kind::chosen(get, &paths),
        paths,
        revalidate: Duration::from_secs(REVALIDATE_S),
    })?;
    Ok(0)
}

#[cfg(test)]
#[path = "cache_helper_test.rs"]
mod tests;
