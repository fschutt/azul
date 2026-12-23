//! One connection of the node's HTTP listeners (ARCH28 RF30 4a, REVIEW28 X-AR4-16). The S3 front on
//! TCP, the S3 front over iroh, the cluster port and the admin port each held a connection to the
//! same protections - a request's head within a time (slowloris), a peer that takes nothing loses
//! its connection (hyper has no write timeout), a panic ends one request and not the node, the
//! HTTP/2 limits where HTTP/2 is spoken - and each had its own copy. The iroh copy lacked what the
//! TCP one had, by design, and nothing kept the rest equal when one changed (X-AR4-16).
//!
//! [`serve_conn`] is the one place that builds the server and runs a connection; a gate
//! (`x_ar4_16_the_node_serves_a_connection_in_serve_conn_only`) fails on any other
//! `.serve_connection` in the node's code. The accept loops stay
//! where they are, beside the things that differ - who may connect, what the handshake proves - and
//! use the helpers here for what does not: [`tls_accept`] (a handshake within a time) and
//! [`Permits`] (a cap on open connections that tells once a minute that it refused).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hyper::body::Incoming;
use hyper::{Request, Response};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};

use super::deadline_io::{FirstBytes, WriteDeadline};
use super::panics::{guard, CatchPanic, GuardedExecutor, Panicked};

/// What a connection ends with.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// What an HTTP/2 connection is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H2Limits {
    /// An idle connection is pinged this often...
    pub ping: Duration,
    /// ...and dropped when a ping goes unanswered this long.
    pub ping_timeout: Duration,
    /// Concurrent requests on one connection (hyper's default is 200).
    pub streams: u32,
}

/// Which versions of HTTP a listener speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaks {
    Http1,
    /// Both: the client's first bytes say which.
    Both(H2Limits),
    /// HTTP/2 from the first byte: both ends are ours, and HTTP/1 is an error.
    Http2(H2Limits),
}

/// What every connection of a listener is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnLimits {
    /// A request's head within this, else the connection is closed.
    pub head: Duration,
    /// A peer that takes nothing for this long loses its connection, and with it the response
    /// body behind it (the chunks it holds, its key's request slot).
    pub send: Duration,
    pub speaks: Speaks,
    /// How long the connection may live. None: as long as the peer likes.
    pub life: Option<Life>,
}

/// The end of a connection that has none by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Life {
    /// After this long the connection takes no further request: the ones that run are answered,
    /// then it is closed, and the peer proves itself anew on the next one.
    pub takes: Duration,
    /// This long after that it is closed in any case. The peer has a part in the end above (it
    /// answers a ping of HTTP/2 before the last stream is named), and one that does not play it would
    /// stay.
    pub ends: Duration,
}

impl ConnLimits {
    /// HTTP/1 only: a head within `head`, a peer that takes nothing for `send` is cut off.
    pub const fn http1(head: Duration, send: Duration) -> ConnLimits {
        ConnLimits {
            head,
            send,
            speaks: Speaks::Http1,
            life: None,
        }
    }

    /// The same, and HTTP/2 as well within `h2`.
    #[must_use]
    pub const fn with_h2(self, h2: H2Limits) -> ConnLimits {
        ConnLimits {
            speaks: Speaks::Both(h2),
            ..self
        }
    }

    /// The same, and HTTP/2 within `h2` instead of HTTP/1.
    #[must_use]
    pub const fn with_only_h2(self, h2: H2Limits) -> ConnLimits {
        ConnLimits {
            speaks: Speaks::Http2(h2),
            ..self
        }
    }

    /// The same, and a connection lives for `life` at most.
    #[must_use]
    pub const fn with_life(self, life: Life) -> ConnLimits {
        ConnLimits {
            life: Some(life),
            ..self
        }
    }
}

/// Runs the connection `conn` to its end. When `life` is over, `wind_down` tells it to take no
/// further request, and it ends when the ones that run are answered, or when that takes too long
/// ([`Life`]).
async fn run_for<C, E>(
    conn: C,
    life: Option<Life>,
    wind_down: fn(Pin<&mut C>),
) -> Result<(), BoxError>
where
    C: Future<Output = Result<(), E>>,
    E: Into<BoxError>,
{
    let mut conn = std::pin::pin!(conn);
    let Some(life) = life else {
        return conn.await.map_err(Into::into);
    };
    if let Ok(ended) = tokio::time::timeout(life.takes, conn.as_mut()).await {
        return ended.map_err(Into::into);
    }
    wind_down(conn.as_mut());
    match tokio::time::timeout(life.ends, conn).await {
        Ok(ended) => ended.map_err(Into::into),
        Err(_) => Err("the connection was over, and its last requests did not end".into()),
    }
}

/// Serves `service` on `io` until the connection ends, held to `limits`:
/// - the first bytes of the connection within `limits.head` ([`FirstBytes`]: the server that speaks
///   HTTP/2 too reads up to 24 bytes to tell the versions apart before hyper's timeouts begin, and a
///   peer that connected and sent nothing held its task for ever),
/// - a request's head within `limits.head` (hyper applies its timeouts only with a timer: without
///   one the head could take for ever),
/// - writes that move within `limits.send` ([`WriteDeadline`]),
/// - the versions of HTTP that `limits.speaks` names, the tasks of HTTP/2 guarded,
/// - no request taken after `limits.life`, where there is one ([`run_for`]),
/// - a request that panics answers what `on_panic` makes (a 500) and the connection goes on, and a
///   panic of the connection itself ends it and is logged, not the node (M05).
///
/// The `io` is the stream the HTTP is spoken on: after the TLS handshake where there is one.
///
/// # Errors
///
/// How the connection ended, when it did not end by the peer's close: a head that never came, a
/// write that stopped, a protocol error, a panic.
pub async fn serve_conn<I, S, B>(
    io: I,
    service: S,
    on_panic: fn() -> Response<B>,
    limits: ConnLimits,
) -> Result<(), BoxError>
where
    I: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    S: hyper::service::Service<Request<Incoming>, Response = Response<B>> + Send + 'static,
    S::Future: Send + 'static,
    S::Error: Into<BoxError> + Send + 'static,
    B: hyper::body::Body + Send + 'static,
    B::Data: Send,
    B::Error: Into<BoxError> + Send,
{
    // the first bytes of the connection within the head's time (the HTTP/2 sniff of the auto
    // server has no timeout of its own), then writes that move
    let io = TokioIo::new(WriteDeadline::new(
        FirstBytes::new(io, limits.head),
        limits.send,
    ));
    let service = CatchPanic {
        inner: service,
        on_panic,
    };
    let served = guard(async move {
        match limits.speaks {
            Speaks::Both(h2) => {
                let mut b = hyper_util::server::conn::auto::Builder::new(GuardedExecutor);
                b.http1()
                    .timer(TokioTimer::new())
                    .header_read_timeout(limits.head);
                b.http2()
                    .timer(TokioTimer::new())
                    .keep_alive_interval(h2.ping)
                    .keep_alive_timeout(h2.ping_timeout)
                    .max_concurrent_streams(h2.streams);
                let conn = b.serve_connection_with_upgrades(io, service);
                run_for(conn, limits.life, |c| c.graceful_shutdown()).await
            }
            Speaks::Http2(h2) => {
                let mut b = hyper::server::conn::http2::Builder::new(GuardedExecutor);
                b.timer(TokioTimer::new())
                    .keep_alive_interval(h2.ping)
                    .keep_alive_timeout(h2.ping_timeout)
                    .max_concurrent_streams(h2.streams);
                let conn = b.serve_connection(io, service);
                run_for(conn, limits.life, |c| c.graceful_shutdown()).await
            }
            Speaks::Http1 => {
                let mut b = hyper::server::conn::http1::Builder::new();
                b.timer(TokioTimer::new()).header_read_timeout(limits.head);
                let conn = b.serve_connection(io, service);
                run_for(conn, limits.life, |c| c.graceful_shutdown()).await
            }
        }
    })
    .await;
    match served {
        Ok(ended) => ended,
        Err(Panicked(why)) => Err(why.into()),
    }
}

/// Why a TLS handshake did not finish.
#[derive(Debug)]
pub enum Handshake {
    /// The peer's bytes were not a handshake the acceptor takes.
    Failed(std::io::Error),
    /// It did not finish within the time.
    TimedOut(Duration),
}

impl std::fmt::Display for Handshake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Handshake::Failed(e) => write!(f, "{e}"),
            Handshake::TimedOut(within) => {
                write!(f, "no handshake within {} s", within.as_secs())
            }
        }
    }
}

/// The TLS handshake of an accepted connection, within `within`: a peer that connects and says
/// nothing holds a task and a permit for no longer than that.
///
/// # Errors
///
/// [`Handshake`]: the handshake failed or ran out of time.
pub async fn tls_accept<IO>(
    acceptor: &tokio_rustls::TlsAcceptor,
    io: IO,
    within: Duration,
) -> Result<tokio_rustls::server::TlsStream<IO>, Handshake>
where
    IO: AsyncRead + AsyncWrite + Unpin,
{
    match tokio::time::timeout(within, acceptor.accept(io)).await {
        Ok(Ok(tls)) => Ok(tls),
        Ok(Err(e)) => Err(Handshake::Failed(e)),
        Err(_) => Err(Handshake::TimedOut(within)),
    }
}

/// A listener's cap on open connections. A connection past it is refused (closed at once), and
/// the refusal is to be told once a minute, not once a connection: a flood must not flood the log.
/// The line is the listener's own (its log target is its event kind, which the node's gate reads
/// as a literal), so [`Permits`] only says when it is time to tell.
pub struct Permits {
    max: usize,
    pool: Arc<tokio::sync::Semaphore>,
    /// When a refusal was last to be told.
    told: Mutex<Option<Instant>>,
}

/// A connection the cap refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused {
    /// Whether this is the refusal to tell (the first in a minute); the others stay quiet.
    pub tell: bool,
}

impl Permits {
    pub fn new(max: usize) -> Permits {
        Permits {
            max,
            pool: Arc::new(tokio::sync::Semaphore::new(max)),
            told: Mutex::new(None),
        }
    }

    /// A permit for one more connection, held until it is dropped.
    ///
    /// # Errors
    ///
    /// [`Refused`] when `max` connections are open.
    pub fn admit(&self) -> Result<tokio::sync::OwnedSemaphorePermit, Refused> {
        if let Ok(permit) = self.pool.clone().try_acquire_owned() {
            return Ok(permit);
        }
        let mut told = self.told.lock().unwrap_or_else(|p| p.into_inner());
        let tell = told.is_none_or(|at| at.elapsed() > Duration::from_secs(60));
        if tell {
            *told = Some(Instant::now());
        }
        Err(Refused { tell })
    }

    /// The most connections at once.
    pub fn max(&self) -> usize {
        self.max
    }

    /// The connections open now.
    pub fn open(&self) -> usize {
        self.max.saturating_sub(self.pool.available_permits())
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use azlin_proto::pins::gate::{self, Allow, Gate, Needle, Root};
    use bytes::Bytes;
    use http_body_util::Full;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    use super::*;

    /// Short limits for the tests: a head within 200 ms, a peer that takes nothing for 300 ms.
    fn quick() -> ConnLimits {
        ConnLimits::http1(Duration::from_millis(200), Duration::from_millis(300))
    }

    /// HTTP/2 as well, with limits that do not matter to the tests.
    fn h2() -> H2Limits {
        H2Limits {
            ping: Duration::from_secs(30),
            ping_timeout: Duration::from_secs(20),
            streams: 8,
        }
    }

    fn panicked() -> Response<Full<Bytes>> {
        let mut r = Response::new(Full::new(Bytes::from_static(b"the request panicked")));
        *r.status_mut() = hyper::StatusCode::INTERNAL_SERVER_ERROR;
        r
    }

    /// The status and body of one HTTP/1.1 answer on `c`: its head, then `content-length` bytes.
    async fn answer(c: &mut TcpStream) -> (u16, String) {
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let text = String::from_utf8_lossy(&raw).to_string();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let len = head
                    .lines()
                    .filter_map(|l| l.split_once(':'))
                    .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if body.len() >= len {
                    let status = head
                        .split_whitespace()
                        .nth(1)
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);
                    return (status, body.to_string());
                }
            }
            let read = tokio::time::timeout(Duration::from_secs(10), c.read(&mut buf)).await;
            let n = read.expect("an answer in time").expect("a read");
            assert!(
                n > 0,
                "the connection closed before the answer: {:?}",
                String::from_utf8_lossy(&raw)
            );
            raw.extend_from_slice(&buf[..n]);
        }
    }

    /// One request on `c` and its answer.
    async fn exchange(c: &mut TcpStream, path: &str) -> (u16, String) {
        let request = format!("GET {path} HTTP/1.1\r\nHost: node.test\r\n\r\n");
        c.write_all(request.as_bytes()).await.expect("a request");
        answer(c).await
    }

    /// A connection that never finishes its head is closed within the head timeout, on the HTTP/1
    /// server and on the two that speak HTTP/2 - the servers `serve_conn` builds - and
    /// the server's own task ends (an iroh stream that hung would hold its task and a stream of
    /// the connection for ever).
    #[tokio::test]
    async fn a_peer_that_never_finishes_its_head_is_cut_off_on_either_server() {
        for speaks in [Speaks::Http1, Speaks::Both(h2()), Speaks::Http2(h2())] {
            let limits = ConnLimits { speaks, ..quick() };
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.expect("a connection");
                let svc = hyper::service::service_fn(|_: Request<Incoming>| async {
                    Ok::<_, Infallible>(Response::new(Full::new(Bytes::from_static(b"ok"))))
                });
                serve_conn(stream, svc, panicked, limits).await
            });
            let mut c = TcpStream::connect(addr).await.expect("connect");
            c.write_all(b"GET / HTTP/1.1\r\nHost: node.test\r\n")
                .await
                .expect("half a head");
            let mut rest = Vec::new();
            let read = tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut rest)).await;
            assert!(
                read.is_ok(),
                "{speaks:?}: the half-sent head is still open after 5 s"
            );
            let ended = tokio::time::timeout(Duration::from_secs(5), server).await;
            assert!(
                matches!(ended, Ok(Ok(_))),
                "{speaks:?}: the server's task ended: {ended:?}"
            );
        }
    }

    /// A peer that connects and sends NOT ONE BYTE is cut off within the head's time, on the HTTP/1
    /// server and on the one that speaks HTTP/2 too. hyper's header timeout starts only when its
    /// HTTP/1 connection reads a head, and the other server first sniffs the version with no timeout
    /// of its own (hyper-util `ReadVersion`), so a plain TCP peer that said nothing held its task and
    /// its permit for ever (the N-DATA note of 2026-11-07). The server's task ends and the connection closes.
    #[tokio::test]
    async fn a_peer_that_sends_not_one_byte_is_cut_off_on_either_server() {
        for speaks in [Speaks::Http1, Speaks::Both(h2()), Speaks::Http2(h2())] {
            let limits = ConnLimits { speaks, ..quick() };
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.expect("a connection");
                let svc = hyper::service::service_fn(|_: Request<Incoming>| async {
                    Ok::<_, Infallible>(Response::new(Full::new(Bytes::from_static(b"ok"))))
                });
                serve_conn(stream, svc, panicked, limits).await
            });
            let mut c = TcpStream::connect(addr).await.expect("connect");
            // (the HTTP/1 server reports a read that failed before any byte as a close, the other
            // as an error: the connection is over, not how it is told)
            let ended = tokio::time::timeout(Duration::from_secs(5), server).await;
            assert!(
                matches!(ended, Ok(Ok(_))),
                "{speaks:?}: a silent peer was still served after 5 s: {ended:?}"
            );
            let mut rest = Vec::new();
            let closed =
                tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut rest)).await;
            assert!(closed.is_ok(), "{speaks:?}: the connection stayed open");
        }
    }

    /// A request that panics answers what the caller's `on_panic` says, and the connection goes on
    /// to the next request (M05); a request that does not is answered as usual.
    #[tokio::test]
    async fn a_request_that_panics_is_answered_and_the_connection_goes_on() {
        for speaks in [Speaks::Http1, Speaks::Both(h2())] {
            let limits = ConnLimits {
                speaks,
                head: Duration::from_secs(5),
                send: Duration::from_secs(5),
                life: None,
            };
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            tokio::spawn(async move {
                let (stream, _) = listener.accept().await.expect("a connection");
                let svc = hyper::service::service_fn(|req: Request<Incoming>| async move {
                    if req.uri().path() == "/boom" {
                        panic!("a handler panicked");
                    }
                    Ok::<_, Infallible>(Response::new(Full::new(Bytes::from_static(b"fine"))))
                });
                let _ = serve_conn(stream, svc, panicked, limits).await;
            });
            let mut c = TcpStream::connect(addr).await.expect("connect");
            let (status, body) = exchange(&mut c, "/boom").await;
            assert_eq!(
                (status, body.as_str()),
                (500, "the request panicked"),
                "{speaks:?}"
            );
            let (status, body) = exchange(&mut c, "/ok").await;
            assert_eq!(
                (status, body.as_str()),
                (200, "fine"),
                "{speaks:?}: the same connection"
            );
        }
    }

    /// A life of 300 ms, and `ends` for the requests that run then.
    fn short(ends: Duration) -> Option<Life> {
        Some(Life {
            takes: Duration::from_millis(300),
            ends,
        })
    }

    /// A server of one address for connections with `limits`, whose requests take `each`; the result of
    /// every connection in the order in which they end.
    async fn slow_server(
        limits: ConnLimits,
        each: Duration,
    ) -> (
        std::net::SocketAddr,
        tokio::sync::mpsc::UnboundedReceiver<Result<(), BoxError>>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (tell, ended) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let tell = tell.clone();
                tokio::spawn(async move {
                    let svc = hyper::service::service_fn(move |_: Request<Incoming>| async move {
                        tokio::time::sleep(each).await;
                        Ok::<_, Infallible>(Response::new(Full::new(Bytes::from_static(b"fine"))))
                    });
                    let _ = tell.send(serve_conn(stream, svc, panicked, limits).await);
                });
            }
        });
        (addr, ended)
    }

    fn living(speaks: Speaks, life: Option<Life>) -> ConnLimits {
        ConnLimits {
            speaks,
            head: Duration::from_secs(5),
            send: Duration::from_secs(5),
            life,
        }
    }

    /// A connection takes no request after its life: the one that runs at that moment is answered
    /// whole, then the connection is closed, although the peer would go on. One without a life goes on.
    #[tokio::test]
    async fn a_connection_ends_after_its_life_and_the_request_that_runs_is_answered() {
        for (speaks, life) in [
            (Speaks::Http1, short(Duration::from_secs(20))),
            (Speaks::Both(h2()), short(Duration::from_secs(20))),
            (Speaks::Http1, None),
        ] {
            let each = Duration::from_millis(900);
            let (addr, mut ended) = slow_server(living(speaks, life), each).await;
            let mut c = TcpStream::connect(addr).await.expect("connect");
            let (status, body) = exchange(&mut c, "/slow").await;
            assert_eq!(
                (status, body.as_str()),
                (200, "fine"),
                "the request that ran past the life of its connection, {speaks:?}"
            );
            let ended = tokio::time::timeout(Duration::from_secs(2), ended.recv()).await;
            assert_eq!(
                ended.is_ok(),
                life.is_some(),
                "{speaks:?}, life {life:?}: whether the server ended the connection"
            );
        }
    }

    /// The same over HTTP/2, as the nodes speak it: requests that run at the end of the connection are all
    /// answered, the connection ends without an error, and the next request finds a new one.
    #[tokio::test]
    async fn an_http2_connection_ends_after_its_life_and_its_requests_are_answered() {
        crate::util::install_crypto_provider();
        for speaks in [Speaks::Both(h2()), Speaks::Http2(h2())] {
            its_requests_are_answered(speaks).await;
        }
    }

    async fn its_requests_are_answered(speaks: Speaks) {
        let each = Duration::from_millis(900);
        let limits = living(speaks, short(Duration::from_secs(20)));
        let (addr, mut ended) = slow_server(limits, each).await;
        let http = reqwest::Client::builder()
            .http2_prior_knowledge()
            .build()
            .expect("a client");
        let get = || async {
            let answer = http.get(format!("http://{addr}/slow")).send().await;
            let answer = answer.expect("an answer");
            assert_eq!(answer.version(), hyper::Version::HTTP_2);
            answer.text().await.expect("a body")
        };
        let answers = tokio::join!(get(), get(), get());
        assert_eq!(answers, ("fine".into(), "fine".into(), "fine".into()));
        let end = tokio::time::timeout(Duration::from_secs(5), ended.recv()).await;
        assert!(matches!(end, Ok(Some(Ok(())))), "how it ended: {end:?}");
        assert_eq!(get().await, "fine", "on a new connection");
    }

    /// A request that does not end, or a peer that does not play its part, keeps the connection no longer
    /// than the time after its life.
    #[tokio::test]
    async fn a_connection_that_does_not_wind_down_is_closed() {
        for speaks in [Speaks::Http1, Speaks::Both(h2())] {
            let limits = living(speaks, short(Duration::from_millis(300)));
            let (addr, mut ended) = slow_server(limits, Duration::from_secs(3600)).await;
            let mut c = TcpStream::connect(addr).await.expect("connect");
            c.write_all(b"GET /never HTTP/1.1\r\nHost: node.test\r\n\r\n")
                .await
                .expect("a request");
            let end = tokio::time::timeout(Duration::from_secs(5), ended.recv()).await;
            assert!(matches!(end, Ok(Some(Err(_)))), "{speaks:?}: {end:?}");
        }
    }

    /// A peer that takes nothing of its response loses its connection after the send deadline
    /// (REVIEW27 R24, now on every listener): the server's task ends with an error, and with it the
    /// response body it held. A 64 MiB body does not fit in the sockets' buffers.
    #[tokio::test]
    async fn a_peer_that_stops_reading_loses_its_connection_at_the_send_deadline() {
        let limits = ConnLimits {
            head: Duration::from_secs(5),
            ..quick()
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let big = Bytes::from(vec![0u8; 64 << 20]);
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("a connection");
            let svc = hyper::service::service_fn(move |_: Request<Incoming>| {
                let big = big.clone();
                async move { Ok::<_, Infallible>(Response::new(Full::new(big))) }
            });
            serve_conn(stream, svc, panicked, limits).await
        });
        let mut c = TcpStream::connect(addr).await.expect("connect");
        c.write_all(b"GET /big HTTP/1.1\r\nHost: node.test\r\n\r\n")
            .await
            .expect("a request");
        // ... and reads nothing
        let ended = tokio::time::timeout(Duration::from_secs(10), server).await;
        assert!(
            matches!(ended, Ok(Ok(Err(_)))),
            "the server gave up on the peer that took nothing: {ended:?}"
        );
        drop(c);
    }

    /// The acceptor to test the handshake with: a node's own certificate.
    fn acceptor() -> tokio_rustls::TlsAcceptor {
        use crate::s3d::cluster::tls::{admin_server_config, node_identity, AdminClients};
        crate::util::install_crypto_provider();
        let node = azlin_proto::keys::Seed::generate().identity();
        let (cert, key) = node_identity(&node, "n1").expect("an identity");
        tokio_rustls::TlsAcceptor::from(
            admin_server_config(cert, key, AdminClients::Anyone).expect("a server config"),
        )
    }

    /// A handshake that never comes ends at its time, and bytes that are no handshake are told
    /// apart from it: both leave the task free.
    #[tokio::test]
    async fn a_tls_handshake_runs_out_of_time_or_fails() {
        let acceptor = acceptor();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let silent = TcpStream::connect(addr).await.expect("connect");
        let (stream, _) = listener.accept().await.expect("accept");
        let slow = tls_accept(&acceptor, stream, Duration::from_millis(200)).await;
        assert!(
            matches!(slow, Err(Handshake::TimedOut(_))),
            "{:?}",
            slow.err()
        );
        let mut garbage = TcpStream::connect(addr).await.expect("connect");
        let (stream, _) = listener.accept().await.expect("accept");
        garbage
            .write_all(b"GET / HTTP/1.1\r\nHost: node.test\r\n\r\n")
            .await
            .expect("plain http to a tls port");
        let bad = tls_accept(&acceptor, stream, Duration::from_secs(5)).await;
        assert!(matches!(bad, Err(Handshake::Failed(_))), "{:?}", bad.err());
        drop(silent);
    }

    /// The cap refuses past its number, tells the first refusal of a minute and keeps the others
    /// quiet, and a connection that ends frees its place.
    #[test]
    fn permits_refuse_past_the_cap_and_tell_once_a_minute() {
        let permits = Permits::new(2);
        let a = permits.admit().expect("first");
        let _b = permits.admit().expect("second");
        assert_eq!(permits.open(), 2);
        assert_eq!(permits.admit().err(), Some(Refused { tell: true }));
        assert_eq!(permits.admit().err(), Some(Refused { tell: false }));
        assert_eq!(permits.admit().err(), Some(Refused { tell: false }));
        drop(a);
        assert_eq!(permits.open(), 1);
        assert!(
            permits.admit().is_ok(),
            "a closed connection frees its place"
        );
        assert_eq!(permits.max(), 2);
    }

    /// The needles of the gate below: the two calls that build a hyper server on a connection.
    fn serve_needles() -> Vec<Needle> {
        vec![Needle::text(
            ".serve_connection",
            &[
                "    builder.serve_connection(io, service).await;",
                "    conn.serve_connection_with_upgrades(io, svc).await",
            ],
            &[
                "    serve_conn(io, service, on_panic, limits).await;",
                "    let conn = Connection::new();",
            ],
        )]
    }

    /// X-AR4-16: the node builds the server of a connection in one place. Four listeners each held
    /// a connection to the same protections - a head within a time, a peer that stops reading cut
    /// off, a panic that ends one request, the HTTP/2 limits - and the iroh path was a hand copy
    /// of the TCP one that nothing kept equal. Over every file azinit compiles, `serve_conn` is
    /// the only caller of hyper's `serve_connection` (its three servers); a listener that serves a
    /// connection another way fails here.
    #[test]
    fn x_ar4_16_the_node_serves_a_connection_in_serve_conn_only() {
        const ROOTS: &[Root] = &[Root {
            dir: "iso/crates/azinit/src",
            min_files: 100,
        }];
        let needles = serve_needles();
        gate::self_test(&needles);
        Gate {
            name: "X-AR4-16: a connection served outside serve_conn",
            roots: ROOTS,
            needles,
            allows: &[Allow::exactly(
                "iso/crates/azinit/src/util/serve.rs",
                ".serve_connection",
                3,
                "serve_conn: the HTTP/1 server, the one that speaks HTTP/2 too and the one that speaks only that",
            )],
        }
        .run();
    }
}
