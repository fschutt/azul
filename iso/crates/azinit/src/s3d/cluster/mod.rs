//! The internal RPC between the nodes of a block: HTTP/1.1 and h2 over mutual TLS with pinned keys.
//! The server hands every request to the node's `RpcHandler`. The client finds a node's address in
//! the control snapshot and reuses pooled connections.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod caller;
pub mod shards;
pub mod tls;

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::raft::Locator;
use azlin_proto::rpc;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;

use super::control::Control;
pub use caller::Peer;
pub use tls::Pins;

#[derive(Debug, thiserror::Error)]
pub enum ClusterError {
    /// No connection to the peer (refused, no route, its TLS refused): the request was never sent.
    #[error("not sent: {0}")]
    Unsent(String),
    /// The request or reading the answer failed, or the blackhole test fault is on.
    #[error("unreachable: {0}")]
    Unreachable(String),
    /// The peer did not answer in time.
    #[error("timeout: {0}")]
    Timeout(String),
    /// The peer answered with an error status and this body.
    #[error("remote error {0}: {1}")]
    Remote(u16, String),
    /// The control snapshot names no such node.
    #[error("unknown node {0}")]
    UnknownNode(u64),
    /// The answer did not decode.
    #[error("decode: {0}")]
    Decode(String),
}

/// K6 (ARCH27 RF2): which failures of an RPC leave it surely undone at the peer. Not sent, an
/// unknown node and a 4xx (refused before anything ran) are definite. A request sent with no
/// answer (a timeout, a connection that broke off, the blackhole fault), an answer that does not
/// decode, and a 5xx may have taken effect. This is [`Classified::failure`]'s sorting, asked.
impl azlin_proto::outcome::MayHaveApplied for ClusterError {
    fn may_have_applied(&self) -> bool {
        azlin_proto::outcome::Classified::failure(self).may_have_applied()
    }
}

/// The one classifier of a cluster failure (ARCH28 RF13 step 4): what it says about the request
/// and about the peer, from this one exhaustive `match`. `NoAnswer` is the only failure that may
/// have applied; `Rejected` is the only one that may drop a payload (nothing drops one on a
/// cluster failure today, so the arms below answer "no" until a consumer needs the licence).
///
/// A status is sorted as `HranaError::Http` sorts it (a test holds the two to each other): the
/// statuses that say the request itself is wrong are `Rejected`, "not now" is `Busy`, a 5xx is
/// `NoAnswer`, and any other answer (401 and 403 for a key the peer does not pin, a 404 from a
/// release that lacks the route, anything below 400) judged nothing about the payload.
impl azlin_proto::outcome::Classified for ClusterError {
    fn failure(&self) -> azlin_proto::outcome::Failure {
        use azlin_proto::outcome::Failure;
        match self {
            // the request never left
            ClusterError::Unsent(_) | ClusterError::UnknownNode(_) => Failure::NotSent,
            // it left and no usable answer came back
            ClusterError::Unreachable(_) | ClusterError::Timeout(_) | ClusterError::Decode(_) => {
                Failure::NoAnswer
            }
            ClusterError::Remote(status, _) => match *status {
                400 | 413 | 414 | 415 | 422 => Failure::Rejected,
                408 | 425 | 429 => Failure::Busy,
                500.. => Failure::NoAnswer,
                _ => Failure::Denied,
            },
        }
    }
}

/// What the node does with an RPC: `(path, headers, body) -> (status, body)`. `peer` is what the
/// connection proved about the caller, so the node can refuse a request that speaks for another.
pub trait RpcHandler: Send + Sync + 'static {
    fn handle(
        &self,
        peer: Peer,
        method: String,
        path: String,
        headers: http::HeaderMap,
        body: Bytes,
    ) -> Pin<Box<dyn Future<Output = (StatusCode, Bytes)> + Send + '_>>;
}

/// The largest RPC body either way, so a peer cannot make a node run out of memory. It fits an
/// append of at most 64 entries of at most 2048 chunk refs each, a 3 MiB snapshot chunk, and one
/// piece.
pub const RPC_BODY_MAX: usize = 96 * 1024 * 1024;
/// Cluster connections at once: peers hold a few each; a flood of handshakes is bounded.
pub const MAX_CONNECTIONS: usize = 256;
/// How long a peer's TLS handshake and a request's head may take.
const TLS_HANDSHAKE_SECS: u64 = 10;
const HEADER_READ_SECS: u64 = 30;

/// Reads a body up to `cap` bytes; past it, an error.
pub async fn collect_capped<B>(body: B, cap: usize) -> Result<Bytes, String>
where
    B: http_body::Body<Data = Bytes>,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    match http_body_util::Limited::new(body, cap).collect().await {
        Ok(c) => Ok(c.to_bytes()),
        Err(e) => Err(e.to_string()),
    }
}

/// Reads a peer's answer up to `cap` bytes, with the implementation in util/http.rs.
pub use crate::util::http::read_capped;

fn reply(status: StatusCode, body: Bytes) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(body));
    *r.status_mut() = status;
    r.headers_mut().insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/octet-stream"),
    );
    r
}

/// Serves RPCs on `addr` (mutual TLS when `tls` is given; plain for the turmoil simulation). At
/// most [`MAX_CONNECTIONS`] at once, a handshake within [`TLS_HANDSHAKE_SECS`], bodies up to
/// [`RPC_BODY_MAX`].
pub async fn serve(
    listener: TcpListener,
    tls: Option<Arc<rustls::ServerConfig>>,
    handler: Arc<dyn RpcHandler>,
) {
    let acceptor = tls.map(tokio_rustls::TlsAcceptor::from);
    let permits = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
    let mut refused_at: Option<std::time::Instant> = None;
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                log::warn!(target: "azlin::cluster", "cluster accept: {e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let Ok(permit) = permits.clone().try_acquire_owned() else {
            if refused_at.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
                log::warn!(target: "azlin::cluster", "cluster port: {MAX_CONNECTIONS} connections open, refusing {peer} (and others for a minute)");
                refused_at = Some(std::time::Instant::now());
            }
            drop(stream);
            continue;
        };
        let handler = handler.clone();
        let acceptor = acceptor.clone();
        // a connection, and each RPC on it, that panics ends with a 500, not the node (M05)
        tokio::spawn(crate::util::panics::guard(async move {
            let _permit = permit;
            let service = |who: Peer| crate::util::panics::CatchPanic {
                on_panic: rpc_panicked,
                inner: RpcService {
                    handler: handler.clone(),
                    who,
                },
            };
            let builder = super::serve_builder(Duration::from_secs(HEADER_READ_SECS));
            let handshake = Duration::from_secs(TLS_HANDSHAKE_SECS);
            let result = match acceptor {
                Some(acc) => {
                    match tokio::time::timeout(handshake, acc.accept(stream)).await {
                        Ok(Ok(tls_stream)) => {
                            let session = tls_stream.get_ref().1;
                            let cert = session.peer_certificates().and_then(|c| c.first());
                            let Some(key) = cert.and_then(|c| tls::ed25519_pubkey_of(c)) else {
                                // the verifier takes only an Ed25519 certificate of the block
                                log::warn!(target: "azlin::cluster", "cluster tls from {peer}: no client key after the handshake; dropped");
                                return;
                            };
                            builder
                                .serve_connection(TokioIo::new(tls_stream), service(Peer::Key(key)))
                                .await
                        }
                        Ok(Err(e)) => {
                            log::debug!("cluster tls from {peer}: {e}");
                            return;
                        }
                        Err(_) => {
                            log::debug!("cluster tls from {peer}: no handshake within {TLS_HANDSHAKE_SECS} s");
                            return;
                        }
                    }
                }
                None => {
                    builder
                        .serve_connection(TokioIo::new(stream), service(Peer::Plain))
                        .await
                }
            };
            if let Err(e) = result {
                log::debug!("cluster conn {peer}: {e}");
            }
        }));
    }
}

/// The cluster port's service on one connection. A named type, not a closure: inside the guarded
/// connection future the compiler cannot prove a closure's future Send through
/// [`crate::util::panics::CatchPanic`]'s bounds (a higher-ranked lifetime error).
#[derive(Clone)]
struct RpcService {
    handler: Arc<dyn RpcHandler>,
    /// What the connection proved about the client: the handler checks every node a request
    /// names against it.
    who: Peer,
}

impl hyper::service::Service<Request<Incoming>> for RpcService {
    type Response = Response<Full<Bytes>>;
    type Error = std::convert::Infallible;
    type Future = RpcFuture;

    fn call(&self, req: Request<Incoming>) -> RpcFuture {
        let handler = self.handler.clone();
        let who = self.who;
        Box::pin(async move {
            let method = req.method().to_string();
            let path = req.uri().path().to_string();
            let headers = req.headers().clone();
            let body = match collect_capped(req.into_body(), RPC_BODY_MAX).await {
                Ok(b) => b,
                Err(e) => return Ok(reply(StatusCode::PAYLOAD_TOO_LARGE, Bytes::from(e))),
            };
            let (status, body) = handler.handle(who, method, path, headers, body).await;
            Ok(reply(status, body))
        })
    }
}

/// One RPC's answer, as the cluster port's service makes it.
type RpcFuture =
    Pin<Box<dyn Future<Output = Result<Response<Full<Bytes>>, std::convert::Infallible>> + Send>>;

/// The answer to an RPC that panicked inside this node (M05).
fn rpc_panicked() -> Response<Full<Bytes>> {
    reply(
        StatusCode::INTERNAL_SERVER_ERROR,
        Bytes::from_static(b"the request failed inside the node (a panic, logged)"),
    )
}

/// The client side: one reqwest client with the node's certificate and the pinned verifier.
pub struct Client {
    /// Pooled connections to the peers, with the node's certificate and the pinned verifier.
    http: reqwest::Client,
    /// Where the peers' addresses come from (the control snapshot).
    control: Arc<Control>,
    /// `https`, or `http` in the turmoil simulation.
    scheme: &'static str,
    /// Test override: node id -> address (the turmoil simulation and unit tests).
    pub addr_override: std::sync::RwLock<std::collections::HashMap<u64, String>>,
    /// Test fault: fail every outgoing RPC (the node looks partitioned from its peers).
    pub blackhole: std::sync::atomic::AtomicBool,
    /// RPCs the blackhole failed: the fault's proof that it fired (`fault_state`).
    pub blackholed: std::sync::atomic::AtomicU64,
}

impl Client {
    pub fn new(
        control: Arc<Control>,
        tls: Option<Arc<rustls::ClientConfig>>,
    ) -> Result<Client, String> {
        let mut b = reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(5))
            .http2_adaptive_window(true);
        let scheme = match tls {
            Some(cfg) => {
                b = b.use_preconfigured_tls((*cfg).clone());
                "https"
            }
            None => "http",
        };
        Ok(Client {
            http: b.build().map_err(|e| e.to_string())?,
            control,
            scheme,
            addr_override: Default::default(),
            blackhole: std::sync::atomic::AtomicBool::new(false),
            blackholed: std::sync::atomic::AtomicU64::new(0),
        })
    }

    /// Where to dial `node`: a test override, else its vSwitch address when both sides have one
    /// and it answers, else its public cluster address.
    pub fn addr_of(&self, node: u64) -> Option<String> {
        let overrides = self.addr_override.read().unwrap_or_else(|p| p.into_inner());
        if let Some(a) = overrides.get(&node) {
            return Some(a.clone());
        }
        drop(overrides);
        let st = self.control.get();
        let Some(peer) = st.snap.node(i64::try_from(node).ok()?) else {
            // a server of the map that the block's rows do not name: its map address
            let cur = self.control.map().and_then(|m| m.current())?;
            return crate::s3d::placed::map_dial(&cur.map, node);
        };
        let mine = super::netops::my_private(&st.snap, self.control.node_id);
        let theirs = super::netops::peer_private(&st.snap, peer.id);
        Some(azlin_proto::netops::cluster_target(
            &peer.cluster_addr,
            mine,
            theirs,
        ))
    }

    fn url(&self, node: u64, path: &str) -> Result<String, ClusterError> {
        let addr = self.addr_of(node).ok_or(ClusterError::UnknownNode(node))?;
        Ok(format!("{}://{addr}{path}", self.scheme))
    }

    async fn send(
        &self,
        req: reqwest::RequestBuilder,
        timeout: Duration,
    ) -> Result<Bytes, ClusterError> {
        if self.blackhole.load(std::sync::atomic::Ordering::Relaxed) {
            self.blackholed
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Err(ClusterError::Unreachable("blackhole".into()));
        }
        let resp = match tokio::time::timeout(timeout, req.timeout(timeout).send()).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) if e.is_timeout() => return Err(ClusterError::Timeout(e.to_string())),
            // no connection: nothing of the request reached the peer
            Ok(Err(e)) if e.is_connect() => return Err(ClusterError::Unsent(e.to_string())),
            Ok(Err(e)) => return Err(ClusterError::Unreachable(e.to_string())),
            Err(_) => return Err(ClusterError::Timeout("rpc".into())),
        };
        let status = resp.status().as_u16();
        let body = read_capped(resp, RPC_BODY_MAX)
            .await
            .map_err(ClusterError::Unreachable)?;
        if status != 200 {
            return Err(ClusterError::Remote(
                status,
                String::from_utf8_lossy(&body).chars().take(200).collect(),
            ));
        }
        Ok(body)
    }

    /// Postcard request and response.
    pub async fn post<Req: serde::Serialize, Resp: serde::de::DeserializeOwned>(
        &self,
        node: u64,
        path: &str,
        req: &Req,
        timeout: Duration,
    ) -> Result<Resp, ClusterError> {
        let url = self.url(node, path)?;
        let body = self
            .send(self.http.post(url).body(rpc::encode(req)), timeout)
            .await?;
        rpc::decode(&body).map_err(ClusterError::Decode)
    }

    /// `/rpc/ping`: the peer's readiness, role and release (the upgrade gate reads them).
    pub async fn ping(&self, node: u64) -> Result<rpc::Ping, ClusterError> {
        let url = self.url(node, "/rpc/ping")?;
        let body = self
            .send(self.http.get(url), Duration::from_secs(3))
            .await?;
        // any release's answer: one from before the protocol field speaks the base protocol
        rpc::Ping::decode(&body).map_err(ClusterError::Decode)
    }

    /// `/rpc/gc`: the leader time before which the peer's last clean sweep of the delete queues
    /// had seen every row (none: no clean sweep yet). An old release answers 404.
    pub async fn gc_swept(&self, node: u64) -> Result<Option<i64>, ClusterError> {
        let url = self.url(node, "/rpc/gc")?;
        let body = self
            .send(self.http.get(url), Duration::from_secs(3))
            .await?;
        rpc::decode(&body).map_err(ClusterError::Decode)
    }

    pub async fn put_piece(
        &self,
        node: u64,
        chunk_id: [u8; 16],
        data: Bytes,
        cold: bool,
    ) -> Result<Locator, ClusterError> {
        let url = self.url(node, "/rpc/piece")?;
        let req = self
            .http
            .put(url)
            .header("x-chunk", azlin_proto::hex(&chunk_id))
            .header("x-cold", if cold { "1" } else { "0" })
            .body(data);
        let body = self.send(req, Duration::from_secs(5)).await?;
        rpc::decode(&body).map_err(ClusterError::Decode)
    }

    pub async fn get_piece(&self, node: u64, loc: &Locator) -> Result<Bytes, ClusterError> {
        let url = self.url(node, "/rpc/piece/get")?;
        self.send(
            self.http.post(url).body(rpc::encode(loc)),
            Duration::from_secs(10),
        )
        .await
    }
}

/// Binds the cluster listener.
pub async fn bind(addr: SocketAddr) -> std::io::Result<TcpListener> {
    TcpListener::bind(addr).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_rpc_body_is_read_up_to_its_cap_and_refused_past_it() {
        let small = Full::new(Bytes::from(vec![7u8; 100]));
        assert_eq!(collect_capped(small, 100).await.unwrap().len(), 100);
        let big = Full::new(Bytes::from(vec![7u8; 101]));
        assert!(collect_capped(big, 100).await.is_err(), "one byte too many");
        const {
            assert!(
                RPC_BODY_MAX >= 64 * 1024 * 1024,
                "a 64-entry append of big parts fits"
            )
        };
        const {
            assert!(
                RPC_BODY_MAX <= 128 * 1024 * 1024,
                "a 768 MB node holds a few at once"
            )
        };
    }

    /// Records who each RPC came from.
    #[derive(Default)]
    struct Recorder(std::sync::Mutex<Vec<Peer>>);

    impl RpcHandler for Recorder {
        fn handle(
            &self,
            peer: Peer,
            _: String,
            _: String,
            _: http::HeaderMap,
            _: Bytes,
        ) -> Pin<Box<dyn Future<Output = (StatusCode, Bytes)> + Send + '_>> {
            self.0.lock().unwrap().push(peer);
            Box::pin(async { (StatusCode::OK, Bytes::new()) })
        }
    }

    #[tokio::test]
    async fn the_handler_learns_which_node_of_the_block_called_from_its_certificate_s_key() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let seed = || azlin_proto::keys::Seed::generate().identity();
        let (server_id, caller_id) = (seed(), seed());
        let listener = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let caller_key = caller_id.verifying_key().to_bytes();
        let pins = Arc::new(Pins::default());
        pins.set_nodes(vec![
            (1, addr.to_string(), server_id.verifying_key().to_bytes()),
            (2, "127.0.0.2:7000".into(), caller_key),
        ]);
        let (cert, key) = tls::node_identity(&server_id, "n1").unwrap();
        let server_cfg = tls::server_config(cert, key, pins.clone()).unwrap();
        let seen = Arc::new(Recorder::default());
        let handler: Arc<dyn RpcHandler> = seen.clone();
        tokio::spawn(serve(listener, Some(server_cfg), handler));
        let (cert, key) = tls::node_identity(&caller_id, "n2").unwrap();
        let client_cfg = tls::client_config(cert, key, pins.clone()).unwrap();
        let http = reqwest::Client::builder()
            .use_preconfigured_tls((*client_cfg).clone())
            .build()
            .unwrap();
        let r = http
            .get(format!("https://{addr}/rpc/ping"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let peers = seen.0.lock().unwrap().clone();
        assert_eq!(peers, vec![Peer::Key(caller_key)], "the handshake's key");
        assert_eq!(pins.node_of(&caller_key), Some(2), "and its node");
    }

    #[tokio::test]
    async fn a_peer_s_answer_is_read_up_to_the_cap() {
        let resp = |n: usize| reqwest::Response::from(http::Response::new(vec![1u8; n]));
        assert_eq!(read_capped(resp(10), 10).await.unwrap().len(), 10);
        assert!(read_capped(resp(11), 10).await.is_err());
    }

    /// ARCH28 RF13 step 4: a cluster failure is sorted once, by `Classified`, and the three
    /// questions every consumer asks follow from the sorting: may it have applied
    /// (`MayHaveApplied`, which asks the classifier), may a compensation run (`Undoable`), may a
    /// payload be dropped (`Judged`). A row for every variant and for each class of status; the
    /// old `may_have_applied` answers (`false` for not sent, an unknown node and every status
    /// below 500, `true` for the rest) are the third column. (RED not run: on the old code
    /// `ClusterError` is not `Classified`, so the test does not compile.)
    #[test]
    fn rf13_a_cluster_failure_is_sorted_once_and_every_variant_has_its_row() {
        use azlin_proto::outcome::{Classified, Failure, Judged, MayHaveApplied, Undoable};
        let remote = |status: u16| ClusterError::Remote(status, "why".into());
        let rows: Vec<(ClusterError, Failure, bool)> = vec![
            (
                ClusterError::Unsent("refused".into()),
                Failure::NotSent,
                false,
            ),
            (ClusterError::UnknownNode(3), Failure::NotSent, false),
            (
                ClusterError::Unreachable("reset".into()),
                Failure::NoAnswer,
                true,
            ),
            (ClusterError::Timeout("rpc".into()), Failure::NoAnswer, true),
            (
                ClusterError::Decode("short".into()),
                Failure::NoAnswer,
                true,
            ),
            // the request itself is wrong: a body past the cap, a bad shape
            (remote(400), Failure::Rejected, false),
            (remote(413), Failure::Rejected, false),
            (remote(422), Failure::Rejected, false),
            // not now
            (remote(408), Failure::Busy, false),
            (remote(429), Failure::Busy, false),
            // the caller (a key the peer does not pin), a route the release lacks, an answer
            // of another class: nothing was judged about the payload
            (remote(401), Failure::Denied, false),
            (remote(403), Failure::Denied, false),
            (remote(404), Failure::Denied, false),
            (remote(409), Failure::Denied, false),
            (remote(204), Failure::Denied, false),
            (remote(302), Failure::Denied, false),
            // a front or the peer's own fault: it may have applied
            (remote(500), Failure::NoAnswer, true),
            (remote(502), Failure::NoAnswer, true),
            (remote(503), Failure::NoAnswer, true),
            (remote(599), Failure::NoAnswer, true),
        ];
        for (e, want, applied_before) in rows {
            assert_eq!(e.failure(), want, "{e}");
            assert_eq!(e.may_have_applied(), applied_before, "{e}");
            assert_eq!(e.may_have_applied(), want.may_have_applied(), "{e}");
            assert_eq!(Undoable::of(&e).is_some(), !applied_before, "{e}");
            assert_eq!(Judged::of(&e).is_some(), want.drops_payload(), "{e}");
        }
    }

    /// ARCH28 RF13 step 4, rule 25: the cluster client and the database client sort a status the
    /// same way, from two matches that must not drift apart: every status, one input.
    #[test]
    fn rf13_the_cluster_and_the_database_sort_a_status_alike() {
        use azlin_proto::hrana::HranaError;
        use azlin_proto::outcome::Classified;
        for status in 100u16..=599 {
            assert_eq!(
                ClusterError::Remote(status, String::new()).failure(),
                HranaError::Http(status, String::new()).failure(),
                "status {status}"
            );
        }
    }
}
