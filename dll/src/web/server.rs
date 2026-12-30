//! HTTP and HTTPS server for the web backend using `std::net::TcpListener`: a thread for each
//! connection, HTTP/1.1 with keep-alive. The TLS is in `tls`, the reading of requests in `http1`.
//!
//! Serves pre-rendered HTML routes (`/` and `/{route}`), lifted wasm modules (`/az/mini.*.wasm`,
//! `/az/cb/...`, `/az/layout/...`, `/az/fn/...`), `/az/loader.js`, `/az/manifest.json`, collected
//! images/fonts (`/az/img/{id}`, `/az/font/{id}`), and `POST /az/exec/{node_id}` callback dispatch.
//!
//! The callbacks of the app run here for whoever has the `auth_token`, and for nobody when no token is set. The pages press no button of
//! this server: their callbacks run in the browser. A web page somewhere else can send a `POST` to a port of this computer, and so can
//! every other account of it; without the token both get a 403.

use std::{
    borrow::Cow,
    collections::HashMap,
    io::{self, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use azlin_tls_server::Wire;

use azul_core::{
    callbacks::{CoreCallback, LayoutCallback},
    local_host::names_this_computer,
    refany::RefAny,
    resources::{AppConfig, RouteMatch},
    window::StringPairVec,
};
use azul_layout::window_state::FullWindowState;
use rust_fontconfig::{registry::FcFontRegistry, FcFontCache};

use super::{
    config::WebConfig,
    html_render::{CollectedFont, CollectedImage},
    http1::{self, Method, Refusal, Request, Response, MAX_HEAD_BYTES},
    loader_js,
    tls::{self, WebTls},
    BoundaryWasm, CallbackWasm, LayoutWasm,
};

/// Pre-rendered route data.
pub struct RenderedRoute {
    /// Route pattern (e.g. `"/users/{id}"`).
    pub pattern: String,
    /// Pre-rendered HTML for this route.
    pub html: String,
    /// Layout callback associated with this route.
    pub layout_callback: LayoutCallback,
    /// Map from `az_N` node IDs to `CoreCallback`s for `/az/exec/{node_id}` dispatch.
    pub callback_index: HashMap<u32, CoreCallback>,
}

/// Shared state for the web server.
pub struct WebServerState {
    /// Application data shared across all request handlers.
    pub app_data: Arc<Mutex<RefAny>>,
    /// Application configuration (fonts, theming, etc.).
    pub config: AppConfig,
    /// Web-backend specific configuration (body cap, auth token, etc.)
    /// parsed from the `AZ_BACKEND` URL.
    pub web_config: WebConfig,
    /// The certificate, when `web_config` names one: the server then speaks HTTPS and nothing else.
    pub tls: Option<Arc<WebTls>>,
    /// Font cache used for layout and text shaping.
    pub fc_cache: Arc<FcFontCache>,
    /// Optional font registry for system font lookup.
    pub font_registry: Option<Arc<FcFontRegistry>>,
    /// Window state used when re-rendering layouts.
    pub window_state: FullWindowState,
    /// Compiled framework WASM module served at `/az/mini.{hash}.wasm`.
    pub mini_wasm: Vec<u8>,
    /// Pre-compressed brotli bytes of `mini_wasm` computed at startup (`None` if compression failed),
    /// served with `Content-Encoding: br` when accepted.
    pub mini_wasm_br: Option<Vec<u8>>,
    /// Per-callback WASM modules served under `/az/cb/`.
    pub cb_wasms: Vec<CallbackWasm>,
    /// Per-layout-callback WASM modules served under `/az/layout/`.
    /// Deduped by `LayoutCallback.cb` function address.
    pub layout_wasms: Vec<LayoutWasm>,
    /// Per-boundary-function wasm modules served under `/az/fn/` (empty when sharding is disabled).
    pub boundary_wasms: Vec<BoundaryWasm>,
    /// The layout of the window, for `re_render_body` in an app without routes.
    pub layout_callback: LayoutCallback,
    /// Pre-rendered routes keyed by route pattern.
    pub rendered_routes: HashMap<String, RenderedRoute>,
    /// Collected images (shared across all routes).
    pub images: Vec<CollectedImage>,
    /// Collected fonts (shared across all routes).
    pub fonts: Vec<CollectedFont>,
    /// The times and numbers that bound a connection.
    pub limits: Limits,
}

/// The times and numbers that bound a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The time a client has to send its first request (the TLS handshake included), and any later
    /// one from its first byte.
    pub head: Duration,
    /// The time a connection stays open between two requests.
    pub idle: Duration,
    /// The time in which some bytes of a body or of an answer must move.
    pub stall: Duration,
    /// Bodies and answers have `stall`, and a second more for each this many bytes.
    pub bytes_per_second: u64,
    /// The first answer after this time closes the connection.
    pub age: Duration,
    /// The requests of one connection; the answer to the last one closes it.
    pub requests: usize,
    /// The time between two looks at the files of the certificate.
    pub refresh: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            head: Duration::from_secs(30),
            idle: Duration::from_secs(5),
            stall: Duration::from_secs(30),
            bytes_per_second: 64 * 1024,
            age: Duration::from_secs(600),
            requests: 1000,
            refresh: Duration::from_secs(60),
        }
    }
}

impl Limits {
    /// The time that `bytes` have.
    fn time_for(&self, bytes: u64) -> Duration {
        self.stall + Duration::from_secs(bytes / self.bytes_per_second.max(1))
    }
}

/// The open connections at most when `max_connections` is not set: a thread for each.
pub static DEFAULT_MAX_CONNECTIONS: usize = 1024;
/// The open files that are kept for the app beside the connections.
pub static SPARE_FILES: u64 = 256;
/// A server that cannot take connections says so once in this time.
static ACCEPT_ERROR_EVERY: Duration = Duration::from_secs(60);

/// Writes a line to the log on stderr. When nobody reads it any more (a closed terminal, an ended
/// pipe) the line is lost and the server goes on: `eprintln!` would panic.
pub(crate) fn log_line(line: &str) {
    let _ = writeln!(io::stderr(), "[azul-web] {line}");
}

/// The soft limit of open files that `most` connections need, as far as the hard limit lets it, and
/// the connections that fit under it. [`SPARE_FILES`] stay free, or half of a small limit.
#[must_use]
pub fn room_for(most: usize, soft: u64, hard: u64) -> (u64, usize) {
    let wanted = (most as u64).saturating_add(SPARE_FILES);
    let soft = soft.max(wanted.min(hard));
    let fit = soft.saturating_sub(SPARE_FILES).max(soft / 2).max(1);
    (soft, most.min(usize::try_from(fit).unwrap_or(usize::MAX)))
}

/// Raises the limit of open files of this process for `most` connections where the system lets it,
/// and gives the connections that fit. Without this the files would run out before the limit of the
/// connections, and the app itself could open none.
#[cfg(unix)]
fn make_room(most: usize) -> usize {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit only writes the struct it is given.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return most;
    }
    let (soft, fit) = room_for(most, limit.rlim_cur as u64, limit.rlim_max as u64);
    if soft == limit.rlim_cur as u64 {
        return fit;
    }
    let raised = libc::rlimit {
        rlim_cur: soft as libc::rlim_t,
        rlim_max: limit.rlim_max,
    };
    // SAFETY: setrlimit only reads the struct it is given.
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } == 0 {
        return fit;
    }
    // Refused (a sandbox, a limit of the system): what fits under the limit that is there.
    room_for(most, limit.rlim_cur as u64, limit.rlim_cur as u64).1
}

#[cfg(not(unix))]
fn make_room(most: usize) -> usize {
    most
}

/// The brotli of a module, made at the first request that takes it; `None` inside when it is not worth it.
type Packed = OnceLock<Option<Vec<u8>>>;

/// What every connection serves from.
struct Shared {
    state: WebServerState,
    loader_js: String,
    mini: Packed,
    callbacks: Vec<Packed>,
    layouts: Vec<Packed>,
    boundaries: Vec<Packed>,
}

impl Shared {
    fn new(mut state: WebServerState) -> Self {
        let empty = |count: usize| -> Vec<Packed> { (0..count).map(|_| Packed::new()).collect() };
        let mini = match state.mini_wasm_br.take() {
            Some(br) => Packed::from(Some(br)),
            None => Packed::new(),
        };
        Self {
            loader_js: loader_js::generate_loader_js(),
            mini,
            callbacks: empty(state.cb_wasms.len()),
            layouts: empty(state.layout_wasms.len()),
            boundaries: empty(state.boundary_wasms.len()),
            state,
        }
    }
}

/// Counts one connection while it lives.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Start the HTTP or HTTPS server and block forever.
pub fn run_server(bind_addr: SocketAddr, state: WebServerState) -> Result<(), String> {
    let listener = TcpListener::bind(bind_addr)
        .map_err(|e| format!("Failed to bind to {}: {}", bind_addr, e))?;
    let at = listener.local_addr().unwrap_or(bind_addr);
    // Said when it is true: the port is taken now.
    log_line(&match &state.tls {
        Some(tls) => format!("Listening on https://{at} (certificate: {})", tls.describe()),
        None => format!("Listening on http://{at}"),
    });
    serve(&listener, state)
}

/// Serves on a bound listener and blocks forever. With a certificate in the configuration it serves
/// HTTPS and nothing else.
pub fn serve(listener: &TcpListener, state: WebServerState) -> Result<(), String> {
    let wants_tls = state.web_config.tls_cert.is_some() || state.web_config.tls_key.is_some();
    if wants_tls != state.tls.is_some() {
        return Err(
            "The configuration names a certificate and none is loaded: the server does not start"
                .to_string(),
        );
    }
    if let Some(tls) = &state.tls {
        WebTls::watch(tls, state.limits.refresh)
            .map_err(|e| format!("No thread for the certificate: {e}"))?;
    }
    let wanted = state
        .web_config
        .max_connections
        .unwrap_or(DEFAULT_MAX_CONNECTIONS);
    let most = make_room(wanted);
    if most < wanted {
        log_line(&format!(
            "{most} connections at a time, not {wanted}: the limit of open files (ulimit -n) leaves no more"
        ));
    }
    let shared = Arc::new(Shared::new(state));
    let active = Arc::new(AtomicUsize::new(0));
    let mut said: Option<Instant> = None;
    let mut said_thread: Option<Instant> = None;

    for stream in listener.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(e) => {
                if said.map_or(true, |at| at.elapsed() >= ACCEPT_ERROR_EVERY) {
                    said = Some(Instant::now());
                    log_line(&format!("A connection could not be taken: {e}"));
                }
                // Out of file descriptors: the next accept fails too until a connection ends.
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        if active.fetch_add(1, Ordering::SeqCst) >= most {
            active.fetch_sub(1, Ordering::SeqCst);
            refuse_busy(stream, shared.state.tls.is_some());
            continue;
        }
        let slot = Slot(Arc::clone(&active));
        let shared = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("azul-web".to_string())
            .spawn(move || {
                let _slot = slot;
                // A client that goes away or is too slow is no event for the log.
                let _ = handle_connection(stream, &shared);
            });
        if let Err(e) = spawned {
            if said_thread.map_or(true, |at| at.elapsed() >= ACCEPT_ERROR_EVERY) {
                said_thread = Some(Instant::now());
                log_line(&format!("No thread for a connection: {e}"));
            }
        }
    }

    Ok(())
}

/// Closes a connection over the limit. A clear one gets a 503; a TLS one would need the work of a
/// handshake for it.
fn refuse_busy(mut stream: TcpStream, tls: bool) {
    if !tls {
        let response = Response::text(503, "Too many connections");
        let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
        let _ = stream.write_all(response.head(false, None).as_bytes());
        let _ = stream.write_all(&response.body);
    }
    let _ = stream.shutdown(std::net::Shutdown::Write);
}

/// Reads one request head. `rest` holds what came after the request before; what comes after this
/// head stays in it. `Ok(None)` is the end of the connection between two requests.
fn read_head(
    wire: &mut Wire,
    rest: &mut Vec<u8>,
    first: Duration,
    limits: &Limits,
) -> io::Result<Option<Result<Vec<u8>, Refusal>>> {
    let mut deadline = Instant::now() + if rest.is_empty() { first } else { limits.head };
    let mut looked = 0;
    let mut piece = [0u8; 4096];
    loop {
        if let Some(end) = http1::head_end(rest, looked) {
            if end > MAX_HEAD_BYTES {
                break;
            }
            let after = rest.split_off(end);
            return Ok(Some(Ok(std::mem::replace(rest, after))));
        }
        looked = rest.len();
        if looked > MAX_HEAD_BYTES {
            break;
        }
        let count = match wire.read_by(&mut piece, deadline) {
            Ok(count) => count,
            // Nothing was asked: the connection was idle.
            Err(_) if rest.is_empty() => return Ok(None),
            Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => {
                return Ok(Some(Err(Refusal {
                    status: 408,
                    message: "The request took too long",
                })))
            }
            Err(e) => return Err(e),
        };
        if count == 0 {
            return Ok(None);
        }
        if rest.is_empty() {
            deadline = Instant::now() + limits.head;
        }
        rest.extend_from_slice(&piece[..count]);
    }
    Ok(Some(Err(Refusal {
        status: 431,
        message: "The request headers are too big",
    })))
}

/// Reads a body of `length` bytes and drops it. The callbacks take no payload today. The time grows
/// with the bytes that came, not with those that were announced.
fn skip_body(
    wire: &mut Wire,
    rest: &mut Vec<u8>,
    length: u64,
    limits: &Limits,
) -> io::Result<()> {
    let here = usize::try_from(length).unwrap_or(usize::MAX).min(rest.len());
    rest.drain(..here);
    let mut got = here as u64;
    let started = Instant::now();
    let mut piece = [0u8; 16 * 1024];
    while got < length {
        let most = usize::try_from(length - got)
            .unwrap_or(usize::MAX)
            .min(piece.len());
        let deadline = (started + limits.time_for(got)).min(Instant::now() + limits.stall);
        let count = wire.read_by(&mut piece[..most], deadline)?;
        if count == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        got += count as u64;
    }
    Ok(())
}

/// Writes an answer. `hsts` is the time of the `Strict-Transport-Security` header.
fn send(
    wire: &mut Wire,
    response: &Response<'_>,
    without_body: bool,
    keep_alive: bool,
    hsts: Option<u64>,
    limits: &Limits,
) -> io::Result<()> {
    let deadline = Instant::now() + limits.time_for(response.body.len() as u64);
    let head = response.head(keep_alive, hsts);
    wire.write_all_by(head.as_bytes(), limits.stall, deadline)?;
    if !without_body && response.status != 204 {
        wire.write_all_by(&response.body, limits.stall, deadline)?;
    }
    wire.flush()
}

/// Ends a connection. What the client still sends is read for a moment, because closing a socket
/// with unread bytes can take the answer away from the client.
fn end(wire: &mut Wire) {
    wire.finish();
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut piece = [0u8; 4096];
    for _ in 0..16 {
        if !matches!(wire.read_by(&mut piece, deadline), Ok(count) if count > 0) {
            return;
        }
    }
}

/// Serves one connection: the handshake when there is a certificate, then one request after the other.
fn handle_connection(stream: TcpStream, shared: &Shared) -> io::Result<()> {
    let state = &shared.state;
    let limits = &state.limits;
    let _ = stream.set_nodelay(true);
    let opened = Instant::now();
    let deadline = opened + limits.head;
    let mut wire = match &state.tls {
        None => Wire::Plain(stream),
        Some(tls) => match tls::speaks_tls(&stream, deadline)? {
            Some(true) => Wire::Tls(Box::new(tls.accept(stream, deadline)?)),
            Some(false) => return answer_clear_http(Wire::Plain(stream), tls, limits),
            None => return Ok(()),
        },
    };
    let mut rest = Vec::new();
    for served in 1..=limits.requests {
        let first = if served == 1 {
            deadline.saturating_duration_since(Instant::now())
        } else {
            limits.idle
        };
        let Some(head) = read_head(&mut wire, &mut rest, first, limits)? else {
            wire.finish();
            return Ok(());
        };
        let request = match head.and_then(|head| http1::parse_head(&head)) {
            Ok(request) => request,
            Err(refusal) => {
                let response = Response::text(refusal.status, refusal.message);
                send(&mut wire, &response, false, false, None, limits)?;
                end(&mut wire);
                return Ok(());
            }
        };
        let hsts = state
            .tls
            .as_ref()
            .and_then(|tls| tls.hsts(request.host.as_deref()));
        let mut keep_alive =
            request.keep_alive && served < limits.requests && opened.elapsed() < limits.age;
        let response = match refusal_before_body(state, &request) {
            // The body stays unread, so nothing after it can be the next request.
            Some(refused) => {
                keep_alive &= request.content_length == 0;
                refused
            }
            None => {
                if request.expects_continue && request.content_length > 0 && rest.is_empty() {
                    let word = b"HTTP/1.1 100 Continue\r\n\r\n";
                    wire.write_all_by(word, limits.stall, Instant::now() + limits.stall)?;
                }
                skip_body(&mut wire, &mut rest, request.content_length, limits)?;
                answer(shared, &request)
            }
        };
        let without_body = request.method == Method::Head;
        send(&mut wire, &response, without_body, keep_alive, hsts, limits)?;
        if !keep_alive {
            end(&mut wire);
            return Ok(());
        }
    }
    Ok(())
}

/// Answers a client that speaks clear HTTP to the HTTPS port: a redirect or a refusal, never the app.
fn answer_clear_http(mut wire: Wire, tls: &WebTls, limits: &Limits) -> io::Result<()> {
    let mut rest = Vec::new();
    let Some(head) = read_head(&mut wire, &mut rest, limits.head, limits)? else {
        return Ok(());
    };
    let request = head.and_then(|head| http1::parse_head(&head)).ok();
    let without_body = request
        .as_ref()
        .is_some_and(|request| request.method == Method::Head);
    let response = tls.answer_to_clear_http(request.as_ref());
    send(&mut wire, &response, without_body, false, None, limits)?;
    end(&mut wire);
    Ok(())
}

/// The words of a refusal for a request that calls this computer by a name of the internet.
static REFUSED_HOST: &str = "This server answers on this computer only: ask for it as localhost.";
/// The words of a refusal while no token is set.
static REFUSED_WITHOUT_TOKEN: &str = "This server runs callbacks only with a token: start the app with auth_token=... in AZ_BACKEND.";

/// Whether the `Host` header of a request may name this server. One that listens on `127.0.0.1` without a certificate is `localhost` or an
/// IP address and never a web site: a site whose name was made to point here could read the pages of the app, with the state in them. On a
/// public address the name is not known here, and with a certificate a browser compares the name itself.
fn is_asked_by_its_name(state: &WebServerState, host: Option<&str>) -> bool {
    let only_this_computer = state.web_config.bind.ip().is_loopback() && state.tls.is_none();
    !only_this_computer || host.map_or(true, names_this_computer)
}

/// What is refused before the body of a request is read.
fn refusal_before_body(state: &WebServerState, request: &Request) -> Option<Response<'static>> {
    if !is_asked_by_its_name(state, request.host.as_deref()) {
        return Some(Response::text(403, REFUSED_HOST));
    }
    // Reject oversized payloads using the configured cap (default 16 MiB).
    if request.content_length > state.web_config.max_body_bytes as u64 {
        return Some(Response::text(413, "Payload Too Large"));
    }
    if request.method == Method::Post && request.path.starts_with("/az/exec/") {
        match may_press(state.web_config.auth_token.as_deref(), request.authorization.as_deref()) {
            Press::Allowed => {}
            Press::WrongToken => return Some(Response::text(401, "Unauthorized")),
            Press::NoTokenSet => return Some(Response::text(403, REFUSED_WITHOUT_TOKEN)),
        }
        // Reject empty / non-digit node IDs with 400 rather than falling through to re-render.
        if parse_node_id(&request.path).is_none() {
            return Some(Response::text(400, "Bad Request"));
        }
        return None;
    }
    // No other address takes a body.
    (request.content_length > 0).then(|| Response::text(404, "Not Found"))
}

/// The answer to a request whose body, if any, was read.
fn answer<'a>(shared: &'a Shared, request: &Request) -> Response<'a> {
    let state = &shared.state;
    let accept_encoding = request.accept_encoding.as_deref();
    let method = match request.method {
        Method::Get | Method::Head => "GET",
        Method::Post => "POST",
        Method::Other => "",
    };

    match (method, request.path.as_str()) {
        // Static assets under /az/
        ("GET", "/az/loader.js") => {
            Response::new(200, "application/javascript", shared.loader_js.as_bytes())
        }
        // Embedded fallback TTF fetched by the loader for wasm-side text shaping via
        // AzStartup_setFallbackFont.
        ("GET", "/az/fallback.ttf") => {
            Response::cached("font/ttf", super::eventloop::AZ_WEB_FALLBACK_FONT_BYTES)
        }
        ("GET", p) if p.starts_with("/az/mini.") && p.ends_with(".wasm") => {
            // The big, hot module: its brotli was made at the start (`mini_wasm_br`).
            wasm(&state.mini_wasm, &shared.mini, accept_encoding)
        }
        ("GET", p) if p.starts_with("/az/cb/") && p.ends_with(".wasm") => {
            let name = p
                .strip_prefix("/az/cb/")
                .unwrap_or("")
                .split('.')
                .next()
                .unwrap_or("");
            if let Some(at) = state.cb_wasms.iter().position(|c| c.name == name) {
                let bytes = &state.cb_wasms[at].wasm_bytes;
                wasm(bytes, &shared.callbacks[at], accept_encoding)
            } else {
                Response::text(404, "Callback not found")
            }
        }
        ("GET", p) if p.starts_with("/az/layout/") && p.ends_with(".wasm") => {
            // Layout-callback WASMs: `/az/layout/{name}.{hash}.wasm` (dispatched by name; hash is cache-bust).
            let name = p
                .strip_prefix("/az/layout/")
                .unwrap_or("")
                .split('.')
                .next()
                .unwrap_or("");
            if let Some(at) = state.layout_wasms.iter().position(|l| l.name == name) {
                let bytes = &state.layout_wasms[at].wasm_bytes;
                wasm(bytes, &shared.layouts[at], accept_encoding)
            } else {
                Response::text(404, "Layout callback not found")
            }
        }
        ("GET", p) if p.starts_with("/az/fn/") && p.ends_with(".wasm") => {
            // Boundary-shard WASMs: `/az/fn/{canonical_name}.{hash}.wasm` (dispatched by canonical name; hash is cache-bust).
            let name = p
                .strip_prefix("/az/fn/")
                .unwrap_or("")
                .split('.')
                .next()
                .unwrap_or("");
            if let Some(at) = state
                .boundary_wasms
                .iter()
                .position(|b| b.canonical_name == name)
            {
                let bytes = &state.boundary_wasms[at].wasm_bytes;
                wasm(bytes, &shared.boundaries[at], accept_encoding)
            } else {
                Response::text(404, "Boundary shard not found")
            }
        }
        ("GET", p)
            if p == "/az/manifest.json"
                || (p.starts_with("/az/manifest.") && p.ends_with(".json")) =>
        {
            // Lazily generated shard manifest for loader.js topological instantiation.
            let manifest = build_manifest(state);
            // No-cache for manifest.json: small payload + always wins
            // on changes; the wasms it references have their own
            // hashed URLs for cache busting.
            Response::new(200, "application/json", manifest.into_bytes())
        }

        // Image serving
        ("GET", p) if p.starts_with("/az/img/") => {
            let id_str = p.strip_prefix("/az/img/").unwrap_or("0");
            let id: usize = id_str.parse().unwrap_or(usize::MAX);
            if let Some(img) = state.images.iter().find(|i| i.id == id) {
                Response::cached(img.content_type, img.data.as_slice())
            } else {
                Response::text(404, "Image not found")
            }
        }

        // Font serving
        ("GET", p) if p.starts_with("/az/font/") => {
            let id_str = p.strip_prefix("/az/font/").unwrap_or("0");
            let id: usize = id_str.parse().unwrap_or(usize::MAX);
            if let Some(font) = state.fonts.iter().find(|f| f.id == id) {
                Response::cached(font.content_type, font.data.as_slice())
            } else {
                Response::text(404, "Font not found")
            }
        }

        // Server-side callback dispatch: parse node_id, locate route via Referer,
        // invoke callback, and return re-rendered HTML.
        ("POST", p) if p.starts_with("/az/exec/") => {
            // The token and the node ID were checked before the body was read (`refusal_before_body`).
            let Some(node_idx) = parse_node_id(p) else {
                return Response::text(400, "Bad Request");
            };
            let route_pattern = referer_route(state, request.referer.as_deref());
            if let Some(route) = state.rendered_routes.get(&route_pattern) {
                if let Some(core_cb) = route.callback_index.get(&node_idx) {
                    // Best-effort invocation: on failure, still re-render with any surviving app_data changes.
                    let _ = try_invoke_callback(state, node_idx, core_cb);
                }
            }

            let html = re_render_body(state, &route_pattern);
            page(html.into_bytes())
        }

        ("GET", "/favicon.ico") => Response::text(204, ""),

        // Route matching
        ("GET", path) => {
            // Try to match against registered routes
            if let Some(route) = state.rendered_routes.get(path) {
                page(route.html.as_bytes())
            } else {
                // Try parameterized route matching
                for route in state.rendered_routes.values() {
                    if azul_core::resources::match_route(&route.pattern, path).is_some() {
                        // For parameterized routes, we'd need to re-render with params.
                        // For now, serve the template HTML (Phase 0 limitation).
                        return page(route.html.as_bytes());
                    }
                }
                // Fall back to root route
                if let Some(root) = state.rendered_routes.get("/") {
                    page(root.html.as_bytes())
                } else if let Some(first) = state.rendered_routes.values().next() {
                    page(first.html.as_bytes())
                } else {
                    Response::text(404, "No routes configured")
                }
            }
        }

        _ => Response::text(404, "Not Found"),
    }
}

/// Renders the page of the route `pattern` again, as it was made at the start: with the pattern and without the parameters of
/// the address. An app without routes has one page, the layout of its window.
fn re_render_body(state: &WebServerState, pattern: &str) -> String {
    let routed = !state.config.routes.as_ref().is_empty();
    let route = state.rendered_routes.get(pattern).filter(|_| routed);
    let active = route.map(|route| RouteMatch {
        pattern: route.pattern.clone().into(),
        params: StringPairVec::from_const_slice(&[]),
    });
    let app_data = state.app_data.lock().unwrap_or_else(|e| e.into_inner());
    super::html_render::render_page_again(
        &app_data,
        route.map_or(&state.layout_callback, |route| &route.layout_callback),
        &state.window_state,
        &state.fc_cache,
        &state.mini_wasm,
        active.as_ref(),
        state.config.bundled_fonts.as_ref(),
        &state.images,
        &state.fonts,
    )
}

/// Resolves the source route from the `Referer` header, falling back to `/` or the first route.
fn referer_route(state: &WebServerState, referer: Option<&str>) -> String {
    if let Some(r) = referer {
        // Strip `scheme://host` if present and any trailing `?query#frag`.
        let path = r
            .split_once("://")
            .map(|(_, rest)| {
                rest.splitn(2, '/')
                    .nth(1)
                    .map(|p| format!("/{}", p))
                    .unwrap_or_else(|| "/".to_string())
            })
            .unwrap_or_else(|| r.to_string());
        let path = path.split(['?', '#']).next().unwrap_or("/").to_string();
        if state.rendered_routes.contains_key(&path) {
            return path;
        }
        for route in state.rendered_routes.values() {
            if azul_core::resources::match_route(&route.pattern, &path).is_some() {
                return route.pattern.clone();
            }
        }
    }
    if state.rendered_routes.contains_key("/") {
        return "/".to_string();
    }
    state
        .rendered_routes
        .keys()
        .next()
        .cloned()
        .unwrap_or_else(|| "/".to_string())
}

/// Invokes a callback server-side inside `catch_unwind` using a transient `LayoutWindow`
/// (preserving `app_data` mutations for `re_render_body`; layout/scroll `CallbackChange`s are dropped).
fn try_invoke_callback(
    state: &WebServerState,
    node_idx: u32,
    core_cb: &CoreCallback,
) -> azul_core::callbacks::Update {
    use std::collections::BTreeMap;

    use azul_core::{
        callbacks::Update,
        dom::{DomId, DomNodeId},
        geom::OptionLogicalPosition,
        gl::OptionGlContextPtr,
        id::NodeId,
        resources::RendererResources,
        styled_dom::NodeHierarchyItemId,
        window::{MonitorVec, RawWindowHandle, WebHandle},
    };
    use azul_css::system::SystemStyle;
    use azul_layout::{
        callbacks::{Callback, CallbackInfo, CallbackInfoRefData, ExternalSystemCallbacks},
        window::LayoutWindow,
    };

    let cb = Callback::from_core(core_cb.clone());

    let layout_window = match LayoutWindow::new((*state.fc_cache).clone()) {
        Ok(lw) => lw,
        Err(e) => {
            log_line(&format!("callback dispatch: LayoutWindow::new failed ({e:?})"));
            return Update::DoNothing;
        }
    };
    let renderer_resources = RendererResources::default();
    let gl_context: OptionGlContextPtr = OptionGlContextPtr::None;
    let scroll: BTreeMap<
        DomId,
        BTreeMap<NodeHierarchyItemId, azul_core::hit_test::ScrollPosition>,
    > = BTreeMap::new();
    let window_handle = RawWindowHandle::Web(WebHandle { id: 0 });
    let sys_callbacks = ExternalSystemCallbacks::rust_internal();
    let sys_style = std::sync::Arc::new(SystemStyle::default());
    let monitors_arc =
        std::sync::Arc::new(std::sync::Mutex::new(MonitorVec::from_const_slice(&[])));
    let previous_window_state: Option<FullWindowState> = None;

    let ref_data = CallbackInfoRefData {
        layout_window: &layout_window,
        renderer_resources: &renderer_resources,
        previous_window_state: &previous_window_state,
        current_window_state: &state.window_state,
        gl_context: &gl_context,
        current_scroll_manager: &scroll,
        current_window_handle: &window_handle,
        system_callbacks: &sys_callbacks,
        system_style: sys_style,
        monitors: monitors_arc,
        #[cfg(feature = "icu")]
        icu_localizer: azul_layout::icu::IcuLocalizerHandle::default(),
        ctx: core::cell::RefCell::new(cb.ctx.clone()),
    };

    let changes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let hit = DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(node_idx as usize))),
    };
    let info = CallbackInfo::new(
        &ref_data,
        &changes,
        hit,
        OptionLogicalPosition::None,
        OptionLogicalPosition::None,
    );

    let app_data_locked = state.app_data.lock().unwrap_or_else(|e| e.into_inner());
    let app_data_clone = app_data_locked.clone();
    drop(app_data_locked);

    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cb.invoke(app_data_clone, info)
    })) {
        Ok(update) => update,
        Err(_) => {
            log_line(&format!("callback panicked at node az_{node_idx}"));
            Update::DoNothing
        }
    }
}

/// Parse `/az/exec/{node_id}` strictly: only ASCII digit characters are
/// accepted. Returns `None` for empty paths, non-digit characters, or
/// overflow.
pub(crate) fn parse_node_id(path: &str) -> Option<u32> {
    let id_str = path.strip_prefix("/az/exec/")?;
    if id_str.is_empty() || !id_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    id_str.parse().ok()
}

/// Whether a request may run a callback of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Press {
    Allowed,
    /// It has no token or another one.
    WrongToken,
    /// The app was started without a token, so nobody may.
    NoTokenSet,
}

/// Compares `Authorization: Bearer <token>` with the token of the server, in constant time.
pub(crate) fn may_press(expected: Option<&str>, provided: Option<&str>) -> Press {
    let Some(expected) = expected else {
        return Press::NoTokenSet;
    };
    let provided = provided.unwrap_or("");
    let token = provided
        .strip_prefix("Bearer ")
        .or_else(|| provided.strip_prefix("bearer "))
        .unwrap_or("");
    if constant_time_eq(expected.as_bytes(), token.as_bytes()) {
        Press::Allowed
    } else {
        Press::WrongToken
    }
}

/// Constant-time byte slice comparison (returns early on length mismatch).
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// A page of the app.
fn page<'a>(html: impl Into<Cow<'a, [u8]>>) -> Response<'a> {
    Response::new(200, "text/html; charset=utf-8", html)
}

/// Brotli-encode `data` at `quality` (0-11). Returns `None` on any error
/// (caller then serves the raw body). lgwin 22 = the 4 MiB max window.
pub(crate) fn brotli_compress(data: &[u8], quality: i32) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut out = Vec::new();
    {
        let mut w = brotli::CompressorWriter::new(&mut out, 4096, quality as u32, 22);
        w.write_all(data).ok()?;
        w.flush().ok()?;
    } // drop finishes the stream
    Some(out)
}

/// True if the request's `Accept-Encoding` advertises brotli.
fn accepts_br(accept_encoding: Option<&str>) -> bool {
    accept_encoding
        .map(|ae| {
            ae.split(',')
                .any(|tok| tok.trim().split(';').next().map(str::trim) == Some("br"))
        })
        .unwrap_or(false)
}

/// An immutable wasm module, in brotli (~4-6x on lifted wasm) when the client takes it. The brotli is
/// made once (quality 5: fast, still ~3-4x) and kept; a module under 4 KiB goes out as it is.
fn wasm<'a>(body: &'a [u8], packed: &'a Packed, accept_encoding: Option<&str>) -> Response<'a> {
    let br = if accepts_br(accept_encoding) {
        packed
            .get_or_init(|| (body.len() >= 4096).then(|| brotli_compress(body, 5)).flatten())
            .as_deref()
    } else {
        None
    };
    Response {
        encoding: br.map(|_| "br"),
        varies: true,
        ..Response::cached("application/wasm", br.unwrap_or(body))
    }
}

/// Builds the v1 JSON shard manifest (`version`, `mini`, `layout`, `callbacks`, `boundaries`)
/// consumed by `loader.js`.
pub fn build_manifest(state: &WebServerState) -> String {
    use azul_core::json::{Json, JsonKeyValue, JsonKeyValueVec, JsonVec};
    use azul_css::AzString;

    // Small builders over the FFI-safe AzJson types. JSON escaping and number
    // formatting are handled by the AzJson serializer (serde_json under the hood),
    // so no hand-rolled escaping is needed.
    fn obj(entries: Vec<JsonKeyValue>) -> Json {
        Json::object(JsonKeyValueVec::from_vec(entries))
    }
    fn arr(values: Vec<Json>) -> Json {
        Json::array(JsonVec::from_vec(values))
    }
    fn kv(key: &str, value: Json) -> JsonKeyValue {
        JsonKeyValue::create(AzString::from(key.to_string()), value)
    }

    let mini_hash = super::fnv1a64_hex(&state.mini_wasm);

    let layout: Vec<Json> = state
        .layout_wasms
        .iter()
        .map(|lw| {
            obj(vec![
                kv("name", Json::string(lw.name.clone())),
                kv(
                    "url",
                    Json::string(format!("/az/layout/{}.{}.wasm", lw.name, lw.content_hash)),
                ),
                kv("fn_addr", Json::integer(lw.fn_addr as i64)),
                kv("client_side", Json::bool(lw.is_client_side)),
            ])
        })
        .collect();

    let callbacks: Vec<Json> = state
        .cb_wasms
        .iter()
        .map(|cb| {
            obj(vec![
                kv("name", Json::string(cb.name.clone())),
                kv(
                    "url",
                    Json::string(format!("/az/cb/{}.{}.wasm", cb.name, cb.content_hash)),
                ),
                kv("fn_addr", Json::integer(cb.fn_addr as i64)),
                kv("client_side", Json::bool(cb.is_client_side)),
            ])
        })
        .collect();

    let boundaries: Vec<Json> = state
        .boundary_wasms
        .iter()
        .map(|bw| {
            let transitive: Vec<Json> = bw
                .transitive_boundaries
                .iter()
                .map(|&t| Json::integer(t as i64))
                .collect();
            obj(vec![
                kv("name", Json::string(bw.canonical_name.clone())),
                kv(
                    "url",
                    Json::string(format!(
                        "/az/fn/{}.{}.wasm",
                        bw.canonical_name, bw.content_hash
                    )),
                ),
                kv("body_export", Json::string(bw.body_export.clone())),
                kv("canonical_addr", Json::integer(bw.canonical_addr as i64)),
                kv("transitive_boundaries", arr(transitive)),
            ])
        })
        .collect();

    let manifest = obj(vec![
        kv("version", Json::integer(1)),
        kv(
            "mini",
            obj(vec![kv(
                "url",
                Json::string(format!("/az/mini.{}.wasm", mini_hash)),
            )]),
        ),
        kv("layout", arr(layout)),
        kv("callbacks", arr(callbacks)),
        kv("boundaries", arr(boundaries)),
    ]);

    manifest.to_string_pretty().as_str().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // parse_node_id

    #[test]
    fn exec_rejects_non_numeric_node_id() {
        // Empty path after prefix -> 400
        assert_eq!(parse_node_id("/az/exec/"), None);
        // Non-digit characters -> 400
        assert_eq!(parse_node_id("/az/exec/foo"), None);
        // Mixed -> 400 (defense against `4abc` accidentally parsing as 4)
        assert_eq!(parse_node_id("/az/exec/4abc"), None);
        // Negative -> 400
        assert_eq!(parse_node_id("/az/exec/-1"), None);
        // Hex prefix -> 400
        assert_eq!(parse_node_id("/az/exec/0x1f"), None);
        // Valid digit string -> Some(idx)
        assert_eq!(parse_node_id("/az/exec/0"), Some(0));
        assert_eq!(parse_node_id("/az/exec/42"), Some(42));
        // Doesn't start with `/az/exec/` -> None
        assert_eq!(parse_node_id("/az/other/42"), None);
    }

    #[test]
    fn a_callback_runs_only_with_the_token() {
        for provided in [None, Some("Bearer anything"), Some("Bearer "), Some("garbage")] {
            assert_eq!(may_press(None, provided), Press::NoTokenSet, "{provided:?}");
        }
        for provided in [None, Some("Basic s3cr3t"), Some("Bearer wrong"), Some("Bearer ")] {
            assert_eq!(may_press(Some("s3cr3t"), provided), Press::WrongToken, "{provided:?}");
        }
        for provided in ["Bearer s3cr3t", "bearer s3cr3t"] {
            assert_eq!(may_press(Some("s3cr3t"), Some(provided)), Press::Allowed, "{provided}");
        }
    }

    #[test]
    fn constant_time_eq_basic() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(constant_time_eq(b"", b""));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(!constant_time_eq(b"abcd", b"abc"));
    }
}
