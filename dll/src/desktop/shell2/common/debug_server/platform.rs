//! Crate-specific transport and timer hooks for the debug/E2E server (`azul_layout::e2e` hosts
//! the op dispatcher, schema, and assertion runner).
//!
//! Kept in `azul-dll` because:
//! - The HTTP server embeds compressed debugger UI assets built by this crate's `build.rs`.
//! - [`register_debug_timer`] accepts `&mut dyn PlatformWindow`, which is defined only in this crate.

use alloc::{string::String, vec::Vec};
#[cfg(feature = "debug-server")]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use super::guard::{Access, Guard};

/// The most connections the server serves at once; past it a client is told so (503).
#[cfg(feature = "debug-server")]
const MAX_CONNECTIONS: usize = 64;

use azul_layout::e2e::{
    create_debug_timer, debug_server_port, handle_event_request, is_debug_enabled, log,
    serialize_http_response, set_debug_server, take_logs, DebugHttpResponse,
    DebugHttpResponseError, DebugHttpResponseOk, DebugRequest, DebugServerHandle, HealthResponse,
    LogCategory, LogLevel, LogMessageJson, ResponseData,
};

/// Initialize and start the debug server on `port`, returning the shared handle and receiver.
///
/// Binds `127.0.0.1:port` (exiting if taken), starts the HTTP server thread, registers `DEBUG_SERVER`,
/// and blocks until ready. Called once from `run()` when `AZ_DEBUG=<port>` is set; subsequent calls
/// return the existing handle without a new receiver.
#[cfg(feature = "std")]
#[cfg(feature = "debug-server")]
pub fn start_debug_server(port: u16) -> (Arc<DebugServerHandle>, spmc::Receiver<DebugRequest>) {
    start_debug_server_with_startup(
        port,
        Arc::new(crate::desktop::startup_timeline::StartupTimeline::disabled()),
    )
}

/// Variant of [`start_debug_server`] exposing `GET /startup` as JSON
/// ([`crate::desktop::startup_timeline::StartupTimeline::to_json`]) when `AZ_STARTUP=1`.
/// A port that cannot be bound ends the process, as it always did for `AZ_DEBUG`.
#[cfg(feature = "std")]
#[cfg(feature = "debug-server")]
pub fn start_debug_server_with_startup(
    port: u16,
    startup: Arc<crate::desktop::startup_timeline::StartupTimeline>,
) -> (Arc<DebugServerHandle>, spmc::Receiver<DebugRequest>) {
    match start_debug_server_checked(port, false, startup) {
        Ok(started) => started,
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(1);
        }
    }
}

/// The key of one run: 16 random bytes of the system as 32 hex digits; `None` when the system gives none
/// (a server that was asked for a key does not start without one).
#[cfg(feature = "std")]
#[cfg(feature = "debug-server")]
fn fresh_key() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes).ok()?;
    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// [`start_debug_server_with_startup`] that says why it could not start instead of ending the process.
///
/// `port` 0 asks the system for a free one, and `require_key` makes the server answer only requests
/// that carry a key made for this run ([`Guard`]); the port and the key are those of the
/// returned handle (`debug_server_address` is the address with both).
///
/// # Errors
///
/// The port cannot be bound, or the system gave no random bytes for the key.
#[cfg(feature = "std")]
#[cfg(feature = "debug-server")]
pub fn start_debug_server_checked(
    port: u16,
    require_key: bool,
    startup: Arc<crate::desktop::startup_timeline::StartupTimeline>,
) -> Result<(Arc<DebugServerHandle>, spmc::Receiver<DebugRequest>), String> {
    // HTTP-only: registering the served port has no meaning for a script run.
    use std::{
        net::{TcpListener, TcpStream},
        thread,
        time::Duration,
    };

    use azul_layout::e2e::init_debug_server_statics;

    let key = if require_key {
        Some(fresh_key().ok_or_else(|| {
            "Debug server not started: the system gave no random bytes for its key".to_string()
        })?)
    } else {
        None
    };

    // Bind first: a port of 0 is only known once the system has chosen it.
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("Debug server failed to bind to port {port}: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Debug server cannot read the port it bound: {e}"))?
        .port();

    // Initialize the server-side statics that live in `azul_layout::e2e`
    // (start time, log queue, port, enabled flag).
    init_debug_server_statics(port);

    // Create spmc channel for debug requests
    let (request_tx, request_rx) = spmc::channel::<DebugRequest>();
    let request_tx = Arc::new(Mutex::new(request_tx));
    let request_tx_for_thread = request_tx.clone();
    let startup_for_thread = startup;
    let guard = Guard::new(port, key.clone());
    // The connections being served (the server's own count, read and moved by its threads only).
    let open_connections = Arc::new(AtomicUsize::new(0));

    // Set a short timeout for accept() so we can check for shutdown
    listener.set_nonblocking(false).ok();

    // Create shutdown channel
    let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();

    // Channel to signal when server is ready
    let (ready_tx, ready_rx) = mpsc::channel::<()>();

    // Start server thread
    let thread_handle = thread::Builder::new()
        .name("azul-debug-server".to_string())
        .spawn(move || {
            // Signal that we're ready
            let _ = ready_tx.send(());

            // Set a timeout on the listener so we can check for shutdown
            listener.set_nonblocking(true).ok();

            log(
                LogLevel::Info,
                LogCategory::DebugServer,
                format!("Debug server listening on http://127.0.0.1:{}", port),
                None,
            );

            loop {
                // Check for shutdown signal (non-blocking)
                if shutdown_rx.try_recv().is_ok() {
                    log(
                        LogLevel::Info,
                        LogCategory::DebugServer,
                        "Debug server shutting down",
                        None,
                    );
                    break;
                }

                // Try to accept a connection (non-blocking)
                match listener.accept() {
                    Ok((mut stream, _addr)) => {
                        // Set accepted streams to blocking mode; non-blocking inheritance from the
                        // listener causes the final read loop to fail with WouldBlock early.
                        stream.set_nonblocking(false).ok();
                        // Set read timeout
                        stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                        // Increase write timeout to 30s for large screenshot transfers
                        stream.set_write_timeout(Some(Duration::from_secs(30))).ok();
                        // Every connection is read on a thread of its own. A browser keeps a spare
                        // connection open with no request in it, and read on this thread it held up
                        // every other request for the whole read timeout (5 s).
                        if open_connections.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                            // Capped, with the reason (a client that opens this many is not a browser).
                            let why = "Too many open connections to the debug server: close some and ask again.";
                            let _ = std::io::Write::write_all(
                                &mut stream,
                                format!(
                                    "HTTP/1.0 503 Service Unavailable\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{why}",
                                    why.len()
                                )
                                .as_bytes(),
                            );
                            continue;
                        }
                        open_connections.fetch_add(1, Ordering::SeqCst);
                        let (tx, startup, guard, open) = (
                            request_tx_for_thread.clone(),
                            startup_for_thread.clone(),
                            guard.clone(),
                            open_connections.clone(),
                        );
                        let spawned = thread::Builder::new()
                            .name("azul-debug-connection".to_string())
                            .spawn(move || {
                                handle_http_connection(&mut stream, &tx, &startup, &guard);
                                open.fetch_sub(1, Ordering::SeqCst);
                            });
                        if spawned.is_err() {
                            open_connections.fetch_sub(1, Ordering::SeqCst);
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        // No connection pending, sleep a bit
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => {
                        // Other error, continue
                        thread::sleep(Duration::from_millis(10));
                    }
                }
            }
        })
        .map_err(|e| format!("Debug server cannot start its thread: {e}"))?;

    // Wait for server to be ready
    let _ = ready_rx.recv_timeout(Duration::from_secs(5));

    // Verify server is actually accepting connections
    for _ in 0..10 {
        if TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_millis(100),
        )
        .is_ok()
        {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    log(
        LogLevel::Info,
        LogCategory::DebugServer,
        format!("Debug server ready on http://127.0.0.1:{}", port),
        None,
    );

    let handle = Arc::new(DebugServerHandle {
        shutdown_tx,
        thread_handle: Mutex::new(Some(thread_handle)),
        port,
        key: key.unwrap_or_default(),
        request_tx,
    });
    set_debug_server(handle.clone());
    Ok((handle, request_rx))
}

/// The address of the debug server this process runs, `http://127.0.0.1:<port>/`, with `?key=<key>`
/// when it was started with a key; `None` when none runs (a handle without a port is the in-process
/// channel of a scripted run).
#[cfg(feature = "std")]
#[must_use]
pub fn debug_server_address() -> azul_css::OptionString {
    match azul_layout::e2e::get_debug_server() {
        Some(handle) if handle.port != 0 => {
            let address = if handle.key.is_empty() {
                format!("http://127.0.0.1:{}/", handle.port)
            } else {
                format!("http://127.0.0.1:{}/?key={}", handle.port, handle.key)
            };
            azul_css::OptionString::Some(azul_css::AzString::from(address))
        }
        _ => azul_css::OptionString::None,
    }
}

// HTTP Server

#[cfg(feature = "std")]
fn serve_response(stream: &mut std::net::TcpStream, header: &str, body: &[u8]) {
    use std::io::{Read, Write};
    stream.set_nodelay(true).ok();
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    for chunk in body.chunks(8192) {
        if stream.write_all(chunk).is_err() {
            return;
        }
    }
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut drain = [0u8; 512];
    while let Ok(n) = stream.read(&mut drain) {
        if n == 0 {
            break;
        }
    }
}

/// Largest request the debug server reads (an imported component library or
/// a project with many snapshots is a few MB).
#[cfg(feature = "std")]
const MAX_HTTP_REQUEST: usize = 64 * 1024 * 1024;

/// Reads one complete HTTP request (headers through the blank line, then `Content-Length` body
/// bytes) across arbitrary TCP segments, stopping early on peer close or read timeout.
#[cfg(feature = "std")]
fn read_http_request(stream: &mut std::net::TcpStream) -> Option<Vec<u8>> {
    use std::io::Read;

    fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
        hay.windows(needle.len()).position(|w| w == needle)
    }
    fn content_length(head: &str) -> usize {
        head.lines()
            .find_map(|line| {
                let (key, value) = line.split_once(':')?;
                if key.trim().eq_ignore_ascii_case("content-length") {
                    value.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0)
    }

    let mut buf: Vec<u8> = Vec::with_capacity(16384);
    let mut chunk = [0u8; 16384];
    // (end of the head, body length) once the head is complete.
    let mut expected: Option<(usize, usize)> = None;
    loop {
        if let Some((head_end, body_len)) = expected {
            if buf.len() >= head_end.saturating_add(body_len) {
                break;
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
        if buf.len() > MAX_HTTP_REQUEST {
            return None;
        }
        if expected.is_none() {
            let head_end = find(&buf, b"\r\n\r\n")
                .map(|p| p + 4)
                .or_else(|| find(&buf, b"\n\n").map(|p| p + 2));
            if let Some(head_end) = head_end {
                let body_len = content_length(&String::from_utf8_lossy(&buf[..head_end]));
                expected = Some((head_end, body_len));
            }
        }
    }
    if buf.is_empty() {
        None
    } else {
        Some(buf)
    }
}

#[cfg(feature = "std")]
fn handle_http_connection(
    stream: &mut std::net::TcpStream,
    request_tx: &Arc<Mutex<spmc::Sender<DebugRequest>>>,
    startup: &crate::desktop::startup_timeline::StartupTimeline,
    guard: &Guard,
) {
    let Some(raw) = read_http_request(stream) else {
        return;
    };

    let request = String::from_utf8_lossy(&raw);

    // Parse HTTP request
    let lines: Vec<&str> = request.lines().collect();
    if lines.is_empty() {
        return;
    }

    let first_line = lines[0];
    let parts: Vec<&str> = first_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }

    let method = parts[0];
    let path = parts[1];

    // Who may ask: this computer's own names, its own pages, and with a key only whoever holds it.
    match guard.judge(method, path, &request) {
        Access::Open => {}
        Access::Enter { to } => {
            // The key came in the address: the cookie keeps it, the address bar does not.
            let header = format!(
                "HTTP/1.0 302 Found\r\nLocation: {to}\r\nSet-Cookie: {}\r\nCache-Control: \
                 no-store\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                guard.set_cookie().unwrap_or_default()
            );
            serve_response(stream, &header, b"");
            return;
        }
        Access::Refuse(why) => {
            let header = format!(
                "HTTP/1.0 403 Forbidden\r\nContent-Type: text/plain; \
                 charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: \
                 {}\r\nConnection: close\r\n\r\n",
                why.len()
            );
            serve_response(stream, &header, why.as_bytes());
            return;
        }
    }

    // Route: GET /startup -> startup timeline (AZ_STARTUP=1) as JSON
    if method == "GET" && path == "/startup" {
        let body = startup.to_json();
        let header = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        serve_response(stream, &header, body.as_bytes());
        return;
    }

    // Route: GET /material-icons.ttf -> serve embedded Material Icons font
    if method == "GET" && path == "/material-icons.ttf" {
        if let Some(font_bytes) = crate::desktop::material_icons::get_material_icons_font_bytes() {
            let header = format!(
                "HTTP/1.0 200 OK\r\nContent-Type: font/ttf\r\nCache-Control: public, \
                 max-age=31536000\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                font_bytes.len()
            );
            serve_response(stream, &header, font_bytes);
        } else {
            let body = b"Material Icons font not available (icons feature not enabled)";
            let header = format!(
                "HTTP/1.0 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: \
                 {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            serve_response(stream, &header, body);
        }
        return;
    }

    // Route: GET /debugger-project.js -> AzBuilder project tree + editor
    if method == "GET" && path == "/debugger-project.js" {
        static DEBUGGER_PROJECT_JS_BR: &[u8] =
            include_bytes!(concat!(env!("OUT_DIR"), "/debugger-project.js.br"));
        let header = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: application/javascript; \
             charset=utf-8\r\nContent-Encoding: br\r\nContent-Length: {}\r\nConnection: \
             close\r\n\r\n",
            DEBUGGER_PROJECT_JS_BR.len()
        );
        serve_response(stream, &header, DEBUGGER_PROJECT_JS_BR);
        return;
    }

    // Compressed debugger assets (gzip, built by build.rs)
    // Browsers decompress transparently via Content-Encoding: br.
    static DEBUGGER_CSS_BR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/debugger.css.br"));
    static DEBUGGER_JS_BR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/debugger.js.br"));
    static DEBUGGER_DND_JS_BR: &[u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/debugger-dnd.js.br"));
    static DEBUGGER_EXPORT_JS_BR: &[u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/debugger-export.js.br"));
    static DEBUGGER_HTML_BR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/debugger.html.br"));

    // Route: GET /debugger.css -> serve brotli-compressed CSS
    if method == "GET" && path == "/debugger.css" {
        let header = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: text/css; charset=utf-8\r\nContent-Encoding: \
             br\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            DEBUGGER_CSS_BR.len()
        );
        serve_response(stream, &header, DEBUGGER_CSS_BR);
        return;
    }

    // Route: GET /debugger.js -> serve brotli-compressed JS
    if method == "GET" && path == "/debugger.js" {
        let header = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: application/javascript; \
             charset=utf-8\r\nContent-Encoding: br\r\nContent-Length: {}\r\nConnection: \
             close\r\n\r\n",
            DEBUGGER_JS_BR.len()
        );
        serve_response(stream, &header, DEBUGGER_JS_BR);
        return;
    }

    // Route: GET /debugger-dnd.js -> builder drag and drop (AzBuilder)
    if method == "GET" && path == "/debugger-dnd.js" {
        let header = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: application/javascript; \
             charset=utf-8\r\nContent-Encoding: br\r\nContent-Length: {}\r\nConnection: \
             close\r\n\r\n",
            DEBUGGER_DND_JS_BR.len()
        );
        serve_response(stream, &header, DEBUGGER_DND_JS_BR);
        return;
    }

    // Route: GET /debugger-export.js -> builder quick export dialogs
    if method == "GET" && path == "/debugger-export.js" {
        let header = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: application/javascript; \
             charset=utf-8\r\nContent-Encoding: br\r\nContent-Length: {}\r\nConnection: \
             close\r\n\r\n",
            DEBUGGER_EXPORT_JS_BR.len()
        );
        serve_response(stream, &header, DEBUGGER_EXPORT_JS_BR);
        return;
    }

    // Route: GET / -> serve brotli-compressed debugger HTML
    if method == "GET" && (path == "/" || path == "/index.html") {
        let header = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Encoding: \
             br\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            DEBUGGER_HTML_BR.len()
        );
        serve_response(stream, &header, DEBUGGER_HTML_BR);
        return;
    }

    // Route: POST /debug/compile?lang=<azul_css::codegen language> -> generated project ZIP
    if method == "POST" && path.starts_with("/debug/compile") {
        let lang = path
            .split_once('?')
            .and_then(|(_, q)| {
                q.split('&').find_map(|kv| {
                    let (k, v) = kv.split_once('=')?;
                    if k == "lang" {
                        Some(v)
                    } else {
                        None
                    }
                })
            })
            .unwrap_or("rust");

        let body_start = request
            .find("\r\n\r\n")
            .map(|i| i + 4)
            .or_else(|| request.find("\n\n").map(|i| i + 2));
        let css_source = body_start.map(|s| &request[s..]).unwrap_or("");

        compile_and_send_zip(stream, lang, css_source);
        return;
    }

    let response_json = match (method, path) {
        // Health check - GET /health
        ("GET", "/health") => {
            let logs = take_logs();
            let health = HealthResponse {
                port: debug_server_port(),
                pending_logs: logs.len(),
                logs: logs
                    .iter()
                    .map(|l| LogMessageJson {
                        timestamp_us: l.timestamp_us,
                        level: format!("{:?}", l.level),
                        category: format!("{:?}", l.category),
                        message: l.message.clone(),
                    })
                    .collect(),
            };
            serialize_http_response(&DebugHttpResponse::Ok(DebugHttpResponseOk {
                request_id: 0,
                window_state: None,
                data: Some(ResponseData::Health(health)),
            }))
        }

        // Event handling - POST /
        ("POST", "/") => {
            // Parse body
            let body_start = request
                .find("\r\n\r\n")
                .map(|i| i + 4)
                .or_else(|| request.find("\n\n").map(|i| i + 2));

            if let Some(start) = body_start {
                let body = &request[start..];
                handle_event_request(body, request_tx)
            } else {
                serialize_http_response(&DebugHttpResponse::Error(DebugHttpResponseError {
                    request_id: None,
                    message: "No request body".to_string(),
                }))
            }
        }

        _ => serialize_http_response(&DebugHttpResponse::Error(DebugHttpResponseError {
            request_id: None,
            message: "GET / → debugger UI, GET /debugger.css → CSS, GET /debugger.js → JS, GET \
                      /material-icons.ttf → font, GET /health → status, GET /startup → the startup \
                      timeline (AZ_STARTUP=1), POST / → debug commands (incl. run_e2e_tests), POST /debug/compile?lang=rust → standalone project \
                      ZIP"
            .to_string(),
        })),
    };

    let body_bytes = response_json.as_bytes();
    let header = format!(
        "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: \
         close\r\n\r\n",
        body_bytes.len()
    );
    serve_response(stream, &header, body_bytes);
}

/// Compile a CSS source string into a standalone project for `lang` and stream
/// the resulting ZIP back over `stream`. Errors are surfaced as 4xx/5xx
/// responses rather than abrupt disconnects so the AZ_DEBUG webpage can render
/// a useful message.
#[cfg(feature = "std")]
fn compile_and_send_zip(stream: &mut std::net::TcpStream, lang: &str, css_source: &str) {
    use std::io::{Read, Write};

    use azul_css::codegen::{backend_for, supported_languages};
    use azul_layout::zip::{ZipFileEntry, ZipWriteConfig};

    let backend = match backend_for(lang) {
        Some(b) => b,
        None => {
            let body = format!("Unknown lang: {lang}. Supported: {}.", supported_languages());
            let header = format!(
                "HTTP/1.0 400 Bad Request\r\nContent-Type: text/plain\r\nContent-Length: \
                 {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.set_nodelay(true).ok();
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body.as_bytes());
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let mut drain = [0u8; 64];
            while let Ok(n) = stream.read(&mut drain) {
                if n == 0 {
                    break;
                }
            }
            return;
        }
    };

    let (parsed, _warnings) = azul_css::parser2::new_from_str(css_source);
    let files = backend.emit_project(&parsed);

    let entries: Vec<ZipFileEntry> = files
        .into_iter()
        .map(|f| ZipFileEntry::file(f.path, f.contents.into_bytes()))
        .collect();
    let archive = azul_layout::zip::ZipFile { entries };

    let zip_bytes = match archive.to_bytes(&ZipWriteConfig::default()) {
        Ok(b) => b,
        Err(e) => {
            let body = format!("ZIP write failed: {e:?}");
            let header = format!(
                "HTTP/1.0 500 Internal Server Error\r\nContent-Type: \
                 text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.set_nodelay(true).ok();
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body.as_bytes());
            let _ = stream.flush();
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let mut drain = [0u8; 64];
            while let Ok(n) = stream.read(&mut drain) {
                if n == 0 {
                    break;
                }
            }
            return;
        }
    };

    let header = format!(
        "HTTP/1.0 200 OK\r\nContent-Type: application/zip\r\nContent-Disposition: attachment; \
         filename=\"azul-generated-{lang}.zip\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        zip_bytes.len()
    );
    stream.set_nodelay(true).ok();
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    for chunk in zip_bytes.chunks(8192) {
        if stream.write_all(chunk).is_err() {
            return;
        }
    }
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut drain = [0u8; 64];
    while let Ok(n) = stream.read(&mut drain) {
        if n == 0 {
            break;
        }
    }
}

/// Registers a `DebugTimerData` polling timer on `window` when `AZ_DEBUG` or E2E mode is active.
#[cfg(feature = "std")]
pub fn register_debug_timer(
    window: &mut dyn crate::desktop::shell2::common::event::PlatformWindow,
    request_rx: spmc::Receiver<DebugRequest>,
    component_map: Arc<Mutex<azul_core::xml::ComponentMap>>,
) {
    if !is_debug_enabled() {
        return;
    }
    // Kept for the windows the app opens later (`register_debug_timer_on_new_window`).
    if let Ok(mut shared) = shared_debug_channel().lock() {
        if shared.is_none() {
            *shared = Some((request_rx.clone(), component_map.clone()));
        }
    }

    log(
        LogLevel::Debug,
        LogCategory::DebugServer,
        "[Window Init] Registering debug timer",
        None,
    );

    // Well-known timer ID for the debug server polling timer, shared with
    // the timer's own re-arming (`DebugPollPace`).
    let timer_id: usize = azul_layout::e2e::DEBUG_TIMER_ID;
    let app_data_for_timer = window.get_app_data().borrow().clone();
    // Disambiguate duplicate window IDs (e.g. `azul-transient`) with `-N` so requests can address each window.
    let window_id = crate::desktop::shell2::common::free_window_id(
        window.get_current_window_state().window_id.as_str(),
        |id| {
            azul_layout::e2e::registered_debug_windows()
                .iter()
                .any(|(_, registered)| registered == id)
        },
    );
    if window.get_current_window_state().window_id.as_str() != window_id {
        let id = window_id.clone();
        window.get_common_mut().update_window_state(
            crate::desktop::shell2::common::event::WindowStateSource::Os,
            |ws| ws.window_id = id.as_str().into(),
        );
    }
    let get_system_time_fn =
        azul_layout::callbacks::ExternalSystemCallbacks::rust_internal().get_system_time_fn;
    let debug_timer = create_debug_timer(
        app_data_for_timer,
        get_system_time_fn,
        request_rx,
        component_map,
        window_id,
    );
    window.start_timer(timer_id, debug_timer);

    log(
        LogLevel::Debug,
        LogCategory::DebugServer,
        format!(
            "[Window Init] Debug timer registered with ID 0x{:X}",
            timer_id
        ),
        None,
    );
}

/// The debug channel the first window's timer was registered with: every window an app opens
/// later drains the same queue (its requests are routed by window id in the timer).
#[cfg(feature = "std")]
#[allow(clippy::type_complexity)]
fn shared_debug_channel(
) -> &'static Mutex<Option<(spmc::Receiver<DebugRequest>, Arc<Mutex<azul_core::xml::ComponentMap>>)>> {
    static SHARED: std::sync::OnceLock<
        Mutex<Option<(spmc::Receiver<DebugRequest>, Arc<Mutex<azul_core::xml::ComponentMap>>)>>,
    > = std::sync::OnceLock::new();
    SHARED.get_or_init(|| Mutex::new(None))
}

/// Registers the active debug timer on dynamically opened windows (`CallbackInfo::create_window`);
/// no-op when the debug server is inactive.
#[cfg(feature = "std")]
pub fn register_debug_timer_on_new_window(
    window: &mut dyn crate::desktop::shell2::common::event::PlatformWindow,
) {
    let channel = shared_debug_channel()
        .lock()
        .ok()
        .and_then(|shared| shared.clone());
    if let Some((request_rx, component_map)) = channel {
        register_debug_timer(window, request_rx, component_map);
    }
}

// Host hooks

/// Installs the native OS screenshot hook (`azul_layout::e2e::hooks`) for `azul_layout::e2e`.
///
/// Called once from `setup_debug_and_e2e` so `screenshot` ops return real captures or an explicit
/// `Err` rather than a fake success.
#[cfg(feature = "std")]
pub fn install_e2e_host_hooks() {
    use azul_layout::e2e::hooks::{set_host_hooks, E2eHostHooks};

    fn screenshot(
        ci: &mut azul_layout::callbacks::CallbackInfo,
        render_shadow: Option<bool>,
    ) -> Result<String, String> {
        use crate::desktop::native_screenshot::NativeScreenshotExt;
        // Explicitly the trait method, not the stubbed inherent method on CallbackInfo.
        NativeScreenshotExt::take_native_screenshot_base64_with(&*ci, render_shadow)
            .map(|s| s.as_str().to_string())
            .map_err(|e| e.as_str().to_string())
    }

    set_host_hooks(E2eHostHooks {
        take_native_screenshot_base64: Some(screenshot),
    });

    // Queued requests wake the desktop run loop (NSEvent on macOS, wake fd on X11/Wayland) to
    // re-arm the busy-rate debug poll (`PlatformWindow::serve_debug_request_wake`). Headless uses
    // its own condvar waker.
    azul_layout::e2e::add_debug_request_waker(std::sync::Arc::new(
        crate::desktop::loop_waker::wake,
    ));
}
