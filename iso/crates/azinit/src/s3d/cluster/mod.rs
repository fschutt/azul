//! The internal RPC between the servers of the storage cluster: HTTP/2 on links on which both ends have
//! proved who they are ([`net`], [`azlin_mesh`]). The server hands every request to the node's
//! `RpcHandler`. The client finds a node's address in the control snapshot and has one connection to
//! each ([`conns`]).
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
pub mod conns;
pub mod net;
pub mod roster;
pub mod shards;
pub mod tls;
pub mod wrote;

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use azlin_mesh::{open as link, Member};
use azlin_proto::admin_doc::PeerLink;
use azlin_proto::budget::{Budget, Over};
use azlin_proto::placement::{endpoints::MAX_LIST, sign::MAX_BODY};
use azlin_proto::raft::Locator;
use azlin_proto::rpc;
use azlin_proto::units::{deadline_for, ByteSize, Secs, Throughput};
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use tokio::net::TcpListener;
use tokio::time::Instant;

use super::control::Control;
pub use crate::util::budget::{capped, collect_metered, BodyError};
use crate::util::serve::{serve_conn, ConnLimits, Life, Permits};
pub use caller::Peer;
use conns::Conns;
pub use net::{ControlPlane, Net, Nodes};
pub use wrote::{NotKnown, NotStored, Wrote};

#[derive(Debug, thiserror::Error)]
pub enum ClusterError {
    /// No connection to the peer (refused, no route, no proof of who it is): the request was never sent.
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
/// `NoAnswer`, and any other answer (401 and 403 for a caller that the peer does not let in, a 404 from
/// a release that lacks the route, anything below 400) judged nothing about the payload.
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

/// What `POST /rpc/piece/get` answers when the peer's copy of the piece failed its check: the
/// status and the body the node's handler sends ([`crate::s3d::piece_get_answer`]) and the reader
/// takes for a damaged piece to repair ([`crate::s3d::datapath::piece_fetch_error`]). One constant
/// for both halves: each side used to write the literal (REVIEW28 X-AR6-cbb52257-1).
pub const PIECE_CORRUPT: (StatusCode, &str) = (StatusCode::UNPROCESSABLE_ENTITY, "corrupt");

/// The largest RPC body either way, so a peer cannot make a node run out of memory. It fits an
/// append of at most 64 entries of at most 2048 chunk refs each, a 3 MiB snapshot chunk, and one
/// piece.
pub const RPC_BODY_MAX: usize = 96 * 1024 * 1024;
/// The longest answer to `/rpc/papers`: the lists up to their limit with the one that goes over it, and a map. Their texts stand
/// in the JSON as strings, which can double them.
const PAPERS_MAX: usize = 2 * (super::papers::ANSWER_MAX + MAX_LIST + MAX_BODY);
/// Cluster connections at once: peers hold a few each; a flood of handshakes is bounded.
pub const MAX_CONNECTIONS: usize = 256;
/// How long a peer's handshake with both proofs and a request's head may take: the S3 front's, one
/// value for both listeners.
const HEADER_READ_SECS: u64 = super::HEADER_READ_SECS.get();

/// What a cluster connection is held to ([`serve_conn`]): a head within [`HEADER_READ_SECS`], a
/// peer that takes nothing for the S3 front's send deadline loses its connection, HTTP/2 only, within
/// the S3 front's limits.
const CONN: ConnLimits = ConnLimits::http1(
    Duration::from_secs(HEADER_READ_SECS),
    super::datapath::GET_SEND_DEADLINE,
)
.with_only_h2(super::H2)
.with_life(CONNECTION_LIFE);

/// The same for a connection without proofs, as only tests have it: HTTP/1.1 too, which is easy to write
/// by hand.
const PLAIN: ConnLimits = CONN.with_h2(super::H2);

/// How long a cluster connection takes requests: as long as a link of the mesh. After it the peer connects
/// again and proves who it is again, so no session key and no proof is older than this. The requests that
/// run are answered first: ten minutes are four times what the largest body may take ([`RPC_BODY`]). A peer
/// that was taken out of the cluster does not get that long: its link looks itself ([`link::Watched`]).
const CONNECTION_LIFE: Life = Life {
    takes: azlin_mesh::me::LIFE,
    ends: Duration::from_secs(600),
};

/// The slowest a peer may send an RPC body once it is under way: 1 MiB/s, 8 Mbit/s. The peers of a
/// block sit on one vSwitch or on public links of 100 Mbit/s and more, and a peer below this cannot
/// keep up with a block's replication anyway; what is below it is a peer that is sick or an
/// attacker holding a connection (REVIEW28 X-AR4-15).
const RPC_BODY_FLOOR: Throughput = Throughput::kib_per_sec(1024);

/// What a cluster RPC body may do (ARCH28 RF30 4a): each number from the quantity it bounds.
/// - `max`: [`RPC_BODY_MAX`], the largest body (an append of at most 64 entries of at most 2048
///   chunk refs, a 3 MiB snapshot chunk, one piece).
/// - `floor`: [`RPC_BODY_FLOOR`], judged over [`azlin_proto::budget::RATE_WINDOW`] windows after
///   the grace, so a body that is small or quick never meets it.
/// - `idle`: [`HEADER_READ_SECS`], as long as a head may take: a peer silent for that long between
///   two frames is gone.
/// - `grace`: twice that, so that a body that goes silent is reported by the idle limit and the
///   floor judges only bodies that keep sending (a shorter grace makes a silent body "too slow"
///   at the first window, and the idle limit never fires); a connection still ramping up gets a
///   minute.
/// - `total`: [`deadline_for`] the largest body at the floor, plus 30 s for the round trips: no
///   body that is above the floor all along is ever cut by it, and none lasts longer than this.
pub const RPC_BODY: Budget = Budget {
    idle: Secs::new(HEADER_READ_SECS),
    total: Some(deadline_for(
        ByteSize::new(RPC_BODY_MAX as u64),
        RPC_BODY_FLOOR,
        Secs::new(30),
    )),
    floor: Some(RPC_BODY_FLOOR),
    window: azlin_proto::budget::RATE_WINDOW,
    grace: Secs::new(2 * HEADER_READ_SECS),
    max: ByteSize::new(RPC_BODY_MAX as u64),
};

impl BodyError {
    /// The status a peer is answered with: 413 for a body too big, 408 for one too slow, silent or
    /// long; 400 for one that broke.
    pub fn status(&self) -> StatusCode {
        match self {
            BodyError::Over(Over::TooBig) => StatusCode::PAYLOAD_TOO_LARGE,
            BodyError::Over(Over::Idle | Over::Total | Over::TooSlow) => {
                StatusCode::REQUEST_TIMEOUT
            }
            BodyError::Broken(_) => StatusCode::BAD_REQUEST,
        }
    }
}

/// Reads a body up to `cap` bytes; past it, an error. The size alone: no time of its own (the
/// caller bounds it, as the admin port does), read by the one reader of the node's bodies
/// ([`collect_metered`]) under [`capped`], with both its branches - a body that declares more is
/// refused before a byte is read, one that does not say is cut at the frame that passes the cap.
pub async fn collect_capped<B>(body: B, cap: usize) -> Result<Bytes, String>
where
    B: http_body::Body<Data = Bytes> + Unpin,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    match collect_metered(body, capped(ByteSize::of_len(cap))).await {
        Ok(all) => Ok(all),
        Err(BodyError::Over(Over::TooBig)) => Err(format!("more than {cap} bytes")),
        Err(other) => Err(other.to_string()),
    }
}

fn reply(status: StatusCode, body: Bytes) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(body));
    *r.status_mut() = status;
    r.headers_mut().insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/octet-stream"),
    );
    r
}

/// Serves RPCs on `listener`: to the servers of `net`, each of which proves who it is; without one, as
/// only tests do, to anybody. At most [`MAX_CONNECTIONS`] at once, a handshake within
/// [`azlin_mesh::door::PROOF_TIME`], bodies within [`RPC_BODY`] (up to [`RPC_BODY_MAX`], and neither silent, slow
/// nor long).
pub async fn serve(listener: TcpListener, net: Option<Net>, handler: Arc<dyn RpcHandler>) {
    serve_within(listener, net, handler, RPC_BODY).await;
}

/// [`serve`] with the body budget `body` (a test's own, short one).
pub async fn serve_within(
    listener: TcpListener,
    net: Option<Net>,
    handler: Arc<dyn RpcHandler>,
    body: Budget,
) {
    let permits = Permits::new(MAX_CONNECTIONS);
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                log::warn!(target: "azlin::cluster", "cluster accept: {e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let permit = match permits.admit() {
            Ok(permit) => permit,
            Err(refused) => {
                if refused.tell {
                    log::warn!(target: "azlin::cluster", "cluster port: {MAX_CONNECTIONS} connections open, refusing {peer} (and others for a minute)");
                }
                drop(stream);
                continue;
            }
        };
        let handler = handler.clone();
        let net = net.clone();
        // a connection, and each RPC on it, that panics ends with a 500, not the node (M05)
        tokio::spawn(crate::util::panics::guard(async move {
            let _permit = permit;
            let service = |who: Peer, net: Option<Net>| RpcService {
                handler: handler.clone(),
                who,
                net,
                body,
            };
            let result = match net {
                Some(net) => {
                    if let Err(e) = stream.set_nodelay(true) {
                        log::debug!("cluster link from {peer}: {e}");
                        return;
                    }
                    let Some(door) = net.door() else {
                        log::debug!("cluster link from {peer}: this server has not asked yet who is in the cluster");
                        return;
                    };
                    let place = match door.enter(peer) {
                        Ok(place) => place,
                        Err(full) => {
                            log::debug!("cluster link from {peer}: {full}");
                            return;
                        }
                    };
                    let open = match link::answer(net.me(), place, stream).await {
                        Ok(open) => open,
                        Err(e) => {
                            log::debug!("cluster link from {peer}: {e}");
                            return;
                        }
                    };
                    let id = *open.peer();
                    let service = service(Peer::Server(id), Some(net.clone()));
                    let ended = serve_conn(open.into_stream(), service, rpc_panicked, CONN).await;
                    match net.member(&id) {
                        Member::Yes | Member::NotKnown => {}
                        Member::No => {
                            log::warn!(target: "azlin::cluster", "cluster port: closed the connection of {peer}: it is no server of this cluster any more");
                        }
                    }
                    ended
                }
                None => serve_conn(stream, service(Peer::Plain, None), rpc_panicked, PLAIN).await,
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
    /// The servers of the cluster now; none on a connection without proofs. The link was opened to one
    /// of them and looks again whenever something comes or goes; every request looks as well, for what
    /// the connection had read before the server was taken out.
    net: Option<Net>,
    /// What a request's body may do ([`RPC_BODY`]).
    body: Budget,
}

impl RpcService {
    /// The refusal of a peer that is no server of the cluster now, or none.
    fn refusal(&self) -> Option<Response<Full<Bytes>>> {
        let why: &'static str = match (self.who, &self.net) {
            (Peer::Server(id), Some(net)) => match net.member(&id) {
                Member::Yes => return None,
                Member::No => "the caller is no server of this cluster",
                // the caller may well be one: it is refused and not taken out, its connection stays
                Member::NotKnown => {
                    log::warn!(target: "azlin::cluster", "cluster port: a request of {id} is refused, the list of servers was not read yet");
                    return Some(reply(
                        StatusCode::FORBIDDEN,
                        Bytes::from_static(b"this server has not read its list of servers yet"),
                    ));
                }
            },
            // a port without proofs, as tests open it
            (Peer::Plain, None) => return None,
            (Peer::Server(_), None) | (Peer::Plain, Some(_)) => {
                "the caller did not prove which server it is"
            }
        };
        Some(reply(
            StatusCode::FORBIDDEN,
            Bytes::from_static(why.as_bytes()),
        ))
    }
}

impl hyper::service::Service<Request<Incoming>> for RpcService {
    type Response = Response<Full<Bytes>>;
    type Error = std::convert::Infallible;
    type Future = RpcFuture;

    fn call(&self, req: Request<Incoming>) -> RpcFuture {
        let this = self.clone();
        Box::pin(async move {
            // here and not in the handlers: each of them would have to remember it
            if let Some(refusal) = this.refusal() {
                return Ok(refusal);
            }
            let method = req.method().to_string();
            let path = req.uri().path().to_string();
            let headers = req.headers().clone();
            let body = match collect_metered(req.into_body(), this.body).await {
                Ok(b) => b,
                Err(e) => return Ok(reply(e.status(), Bytes::from(e.to_string()))),
            };
            // a body may take minutes, and the peer may have been taken out in them
            if let Some(refusal) = this.refusal() {
                return Ok(refusal);
            }
            let handled = this.handler.handle(this.who, method, path, headers, body);
            let (status, body) = handled.await;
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

/// The client side: the requests of this node to the others.
pub struct Client {
    /// The connections, one for each server.
    conns: Conns,
    /// Where the peers' addresses come from (the control snapshot).
    control: Arc<Control>,
    /// Test override: node id -> address.
    pub addr_override: std::sync::RwLock<std::collections::HashMap<u64, String>>,
    /// Test fault: fail every outgoing RPC (the node looks partitioned from its peers).
    pub blackhole: std::sync::atomic::AtomicBool,
    /// RPCs the blackhole failed: the fault's proof that it fired (`fault_state`).
    pub blackholed: std::sync::atomic::AtomicU64,
}

impl Client {
    /// The requests go to the servers of `net` and to nobody else; without one, as only tests do, on plain
    /// connections.
    pub fn new(control: Arc<Control>, net: Option<Net>) -> Client {
        Client {
            conns: Conns::new(net),
            control,
            addr_override: Default::default(),
            blackhole: std::sync::atomic::AtomicBool::new(false),
            blackholed: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Whether `node` answers.
    pub fn standing(&self, node: u64) -> PeerLink {
        self.conns.standing(node)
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

    /// Sends one request and reads its answer within `timeout`. An answer that is no 200 is an error with
    /// its status.
    async fn send(
        &self,
        node: u64,
        method: Method,
        path: &str,
        headers: &[(&'static str, String)],
        body: Bytes,
        timeout: Duration,
    ) -> Result<Bytes, ClusterError> {
        // the name in the address is for a reader of a log: who is there was proved on the link
        let mut request = Request::builder()
            .method(method)
            .uri(format!("http://n{node}{path}"));
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        let request = request
            .body(Full::new(body))
            .map_err(|e| ClusterError::Unsent(e.to_string()))?;
        let most = ByteSize::of_len(RPC_BODY_MAX);
        self.sent(node, request, timeout, most).await
    }

    /// Sends a request that is written already, and reads at most `most` bytes of its answer.
    async fn sent(
        &self,
        node: u64,
        request: Request<Full<Bytes>>,
        timeout: Duration,
        most: ByteSize,
    ) -> Result<Bytes, ClusterError> {
        let by = Instant::now() + timeout;
        let addr = self.addr_of(node).ok_or(ClusterError::UnknownNode(node))?;
        if self.blackhole.load(std::sync::atomic::Ordering::Relaxed) {
            self.blackholed
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return Err(ClusterError::Unreachable("blackhole".into()));
        }
        let (status, body) = self.conns.ask(node, &addr, request, by, most).await?;
        if status != StatusCode::OK {
            return Err(ClusterError::Remote(
                status.as_u16(),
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
        let body = Bytes::from(rpc::encode(req));
        let answer = self
            .send(node, Method::POST, path, &[], body, timeout)
            .await?;
        rpc::decode(&answer).map_err(ClusterError::Decode)
    }

    /// `/rpc/ping`: the peer's readiness, role and release (the upgrade gate reads them).
    pub async fn ping(&self, node: u64) -> Result<rpc::Ping, ClusterError> {
        let wait = Duration::from_secs(3);
        let body = self
            .send(node, Method::GET, "/rpc/ping", &[], Bytes::new(), wait)
            .await?;
        // any release's answer: one from before the protocol field speaks the base protocol
        rpc::Ping::decode(&body).map_err(ClusterError::Decode)
    }

    /// `/rpc/at-home`: whether all pieces are at home, as the peer sees it for its groups and its disks.
    pub async fn at_home(
        &self,
        node: u64,
    ) -> Result<crate::s3d::upgrade::at_home::AtHome, ClusterError> {
        let wait = Duration::from_secs(3);
        let body = self
            .send(node, Method::GET, "/rpc/at-home", &[], Bytes::new(), wait)
            .await?;
        rpc::decode(&body).map_err(ClusterError::Decode)
    }

    /// `/rpc/object/holds`: which pieces of an object the peer has, with its receipt.
    pub async fn holds(
        &self,
        node: u64,
        ask: &crate::s3d::stored::HoldsAsk,
        wait: Duration,
    ) -> Result<crate::s3d::stored::Holds, ClusterError> {
        self.post(node, "/rpc/object/holds", ask, wait).await
    }

    /// `/rpc/box-key`: the public half of the key to which a secret for the peer is sealed. The caller believes it only when the signed map
    /// names it.
    pub async fn box_key(&self, node: u64) -> Result<String, ClusterError> {
        let wait = Duration::from_secs(3);
        let body = self
            .send(node, Method::GET, "/rpc/box-key", &[], Bytes::new(), wait)
            .await?;
        rpc::decode(&body).map_err(ClusterError::Decode)
    }

    /// `/rpc/papers`: the operator's signed papers that the peer has and this server, with `have`, lacks. They come as the JSON that
    /// AzCtl sends too, and are checked by [`crate::s3d::papers::Papers::take`].
    pub async fn papers(
        &self,
        node: u64,
        have: &super::papers::Have,
    ) -> Result<super::papers::Bundle, ClusterError> {
        let body = serde_json::to_vec(have).map_err(|e| ClusterError::Unsent(e.to_string()))?;
        let request = Request::builder()
            .method(Method::POST)
            .uri(format!("http://n{node}/rpc/papers"))
            .body(Full::new(Bytes::from(body)))
            .map_err(|e| ClusterError::Unsent(e.to_string()))?;
        let most = ByteSize::of_len(PAPERS_MAX);
        let answer = self
            .sent(node, request, Duration::from_secs(10), most)
            .await?;
        serde_json::from_slice(&answer).map_err(|e| ClusterError::Decode(e.to_string()))
    }

    /// `/rpc/gc`: the leader time before which the peer's last clean sweep of the delete queues
    /// had seen every row (none: no clean sweep yet). An old release answers 404.
    pub async fn gc_swept(&self, node: u64) -> Result<Option<i64>, ClusterError> {
        let wait = Duration::from_secs(3);
        let body = self
            .send(node, Method::GET, "/rpc/gc", &[], Bytes::new(), wait)
            .await?;
        rpc::decode(&body).map_err(ClusterError::Decode)
    }

    /// Puts a piece on `node`'s disks: its place there when it is stored.
    pub async fn put_piece(
        &self,
        node: u64,
        chunk_id: [u8; 16],
        data: Bytes,
        cold: bool,
    ) -> Wrote<Locator> {
        let headers = [
            ("x-chunk", azlin_proto::hex(&chunk_id)),
            ("x-cold", if cold { "1" } else { "0" }.to_string()),
        ];
        let wait = Duration::from_secs(5);
        let answer = self
            .send(node, Method::PUT, "/rpc/piece", &headers, data, wait)
            .await;
        match answer.and_then(|body| rpc::decode(&body).map_err(ClusterError::Decode)) {
            Ok(place) => Wrote::Stored(place),
            Err(error) => Wrote::failed(error),
        }
    }

    pub async fn get_piece(&self, node: u64, loc: &Locator) -> Result<Bytes, ClusterError> {
        let (body, wait) = (Bytes::from(rpc::encode(loc)), Duration::from_secs(10));
        self.send(node, Method::POST, "/rpc/piece/get", &[], body, wait)
            .await
    }
}

/// Binds the cluster listener.
pub async fn bind(addr: SocketAddr) -> std::io::Result<TcpListener> {
    TcpListener::bind(addr).await
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod links_tests;
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_rpc_body_is_read_up_to_its_cap_and_refused_past_it() {
        let small = Full::new(Bytes::from(vec![7u8; 100]));
        assert_eq!(collect_capped(small, 100).await.unwrap().len(), 100);
        let big = Full::new(Bytes::from(vec![7u8; 101]));
        assert!(collect_capped(big, 100).await.is_err(), "one byte too many");
        // REVIEW28 X-AR4-20: a body that does not say its length is cut by the running total, with
        // the same words as one that declares too much (both are `collect_metered`'s branches)
        let frames = |n: usize| {
            let parts: Vec<Result<http_body::Frame<Bytes>, std::convert::Infallible>> = (0..n)
                .map(|_| Ok(http_body::Frame::data(Bytes::from(vec![7u8; 40]))))
                .collect();
            http_body_util::StreamBody::new(futures::stream::iter(parts))
        };
        assert_eq!(collect_capped(frames(2), 100).await.unwrap().len(), 80);
        let cut = collect_capped(frames(3), 100).await.unwrap_err();
        let declared = collect_capped(Full::new(Bytes::from(vec![7u8; 101])), 100)
            .await
            .unwrap_err();
        assert_eq!(cut, "more than 100 bytes", "the streamed branch");
        assert_eq!(declared, cut, "the declared branch says the same");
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
            // the caller (one that the peer does not let in), a route the release lacks, an answer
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

    /// A body of the frames `frames` (each after its pause), then nothing: it stalls for good.
    fn scripted(
        frames: Vec<(Duration, Vec<u8>)>,
        then_silent: bool,
    ) -> impl http_body::Body<Data = Bytes, Error = std::convert::Infallible> + Unpin {
        use futures::StreamExt;
        let sent = futures::stream::unfold(frames.into_iter(), |mut left| async move {
            let (pause, bytes) = left.next()?;
            tokio::time::sleep(pause).await;
            let frame = http_body::Frame::data(Bytes::from(bytes));
            Some((Ok::<_, std::convert::Infallible>(frame), left))
        });
        let ended: futures::stream::BoxStream<
            'static,
            Result<http_body::Frame<Bytes>, std::convert::Infallible>,
        > = if then_silent {
            futures::stream::pending().boxed()
        } else {
            futures::stream::empty().boxed()
        };
        http_body_util::StreamBody::new(Box::pin(sent.chain(ended)))
    }

    /// REVIEW28 X-AR4-15: the cluster port read a body of up to 96 MiB with no deadline and no rate
    /// floor, so a peer that sent three bytes and went quiet held a connection (of 256) and its
    /// buffer for as long as it liked. A body that sends nothing is cut at the idle limit.
    /// (RED not run: `collect_metered` and `RPC_BODY` do not exist on the old code, which waited.)
    #[tokio::test(start_paused = true)]
    async fn x_ar4_15_a_body_that_goes_silent_is_cut_at_its_idle_limit() {
        let started = tokio::time::Instant::now();
        let body = scripted(vec![(Duration::ZERO, b"abc".to_vec())], true);
        let r = collect_metered(body, RPC_BODY).await;
        assert_eq!(r, Err(BodyError::Over(Over::Idle)));
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_secs(HEADER_READ_SECS)
                && waited <= Duration::from_secs(HEADER_READ_SECS + 3),
            "cut after {waited:?}, not at the idle limit"
        );
    }

    /// X-AR4-15: a peer that never goes silent but sends 1 KiB every 2 s is below the floor; it is
    /// cut at the end of the first full window after the grace (a minute), not held for the 96 MiB
    /// it announced.
    #[tokio::test(start_paused = true)]
    async fn x_ar4_15_a_body_that_trickles_is_cut_below_the_floor() {
        let started = tokio::time::Instant::now();
        let trickle = (0..1000)
            .map(|_| (Duration::from_secs(2), vec![0u8; 1024]))
            .collect();
        let r = collect_metered(scripted(trickle, false), RPC_BODY).await;
        assert_eq!(r, Err(BodyError::Over(Over::TooSlow)));
        let waited = started.elapsed();
        let grace = RPC_BODY.grace.to_duration();
        assert!(
            waited >= grace && waited < grace + Duration::from_secs(10),
            "cut after {waited:?}: the grace is {grace:?} and the window 5 s"
        );
    }

    /// X-AR4-15: a body above the floor all along is never cut: 8 KiB every 50 ms is 160 KiB/s,
    /// above a floor of 100 KiB/s; it runs 20 s, past the grace (2 s) and many windows, and
    /// arrives whole. The same body below that floor is cut.
    #[tokio::test(start_paused = true)]
    async fn x_ar4_15_a_body_above_the_floor_arrives_whole() {
        let budget = Budget {
            floor: Some(Throughput::kib_per_sec(100)),
            grace: Secs::new(2),
            ..RPC_BODY
        };
        let flow = || {
            (0..400)
                .map(|_| (Duration::from_millis(50), vec![7u8; 8 * 1024]))
                .collect::<Vec<_>>()
        };
        let got = collect_metered(scripted(flow(), false), budget)
            .await
            .expect("above the floor");
        assert_eq!(got.len(), 400 * 8 * 1024);
        let stricter = Budget {
            floor: Some(Throughput::kib_per_sec(200)),
            ..budget
        };
        let r = collect_metered(scripted(flow(), false), stricter).await;
        assert_eq!(r, Err(BodyError::Over(Over::TooSlow)));
    }

    /// X-AR4-15: the size and the total time are the budget's too: a body one byte past `max`, and
    /// one that keeps above the floor but lasts past its `total`, are cut. The numbers of
    /// [`RPC_BODY`] come from the quantities they bound.
    #[tokio::test(start_paused = true)]
    async fn x_ar4_15_the_size_and_the_total_time_are_bounded() {
        let small = Budget {
            max: ByteSize::new(100),
            ..RPC_BODY
        };
        let whole =
            collect_metered(scripted(vec![(Duration::ZERO, vec![1; 100])], false), small).await;
        assert_eq!(whole.map(|b| b.len()), Ok(100));
        let over =
            collect_metered(scripted(vec![(Duration::ZERO, vec![1; 101])], false), small).await;
        assert_eq!(over, Err(BodyError::Over(Over::TooBig)));
        // a frame every 5 s is never idle; with no floor only the total stops it
        let short = Budget {
            total: Some(Secs::new(20)),
            floor: None,
            ..RPC_BODY
        };
        let slow = (0..100)
            .map(|_| (Duration::from_secs(5), vec![0u8; 16]))
            .collect();
        let r = collect_metered(scripted(slow, false), short).await;
        assert_eq!(r, Err(BodyError::Over(Over::Total)));
        // the derivation: the largest body at the floor, plus 30 s
        assert_eq!(
            RPC_BODY.total,
            Some(Secs::new(
                (RPC_BODY_MAX as u64).div_ceil(RPC_BODY_FLOOR.get()) + 30
            ))
        );
        assert_eq!(RPC_BODY.max.get(), RPC_BODY_MAX as u64);
        assert_eq!(RPC_BODY.idle, Secs::new(HEADER_READ_SECS));
        assert_eq!(RPC_BODY.grace, Secs::new(2 * HEADER_READ_SECS));
    }

    /// X-AR4-15: the answer to each way a body can fail: 413 too big, 408 silent, slow or long,
    /// 400 broken (the old code answered 413 for all of them).
    #[test]
    fn x_ar4_15_each_failure_of_a_body_has_its_status() {
        let status = |e: BodyError| e.status();
        assert_eq!(
            status(BodyError::Over(Over::TooBig)),
            StatusCode::PAYLOAD_TOO_LARGE
        );
        for over in [Over::Idle, Over::Total, Over::TooSlow] {
            assert_eq!(status(BodyError::Over(over)), StatusCode::REQUEST_TIMEOUT);
        }
        assert_eq!(
            status(BodyError::Broken("reset".into())),
            StatusCode::BAD_REQUEST
        );
        assert!(BodyError::Over(Over::Idle).to_string().contains("idle"));
    }

    /// X-AR4-15, through the port: a peer that promises a body, sends three bytes and goes quiet
    /// is answered 408 within the (here short) idle limit and its request never reaches the
    /// handler. The real `serve` loop, a real socket.
    #[tokio::test]
    async fn x_ar4_15_the_cluster_port_cuts_a_request_whose_body_stalls() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Recorder::default());
        let handler: Arc<dyn RpcHandler> = seen.clone();
        let short = Budget {
            idle: Secs::new(1),
            total: Some(Secs::new(5)),
            floor: None,
            window: azlin_proto::budget::RATE_WINDOW,
            grace: Secs::new(1),
            max: ByteSize::new(1 << 20),
        };
        tokio::spawn(serve_within(listener, None, handler, short));
        let mut conn = tokio::net::TcpStream::connect(addr).await.unwrap();
        conn.write_all(b"POST /rpc/propose HTTP/1.1\r\nHost: x\r\nContent-Length: 1000\r\n\r\nabc")
            .await
            .unwrap();
        let mut buf = vec![0u8; 512];
        let n = tokio::time::timeout(Duration::from_secs(10), conn.read(&mut buf))
            .await
            .expect("the port held the connection past its idle limit")
            .unwrap();
        let head = String::from_utf8_lossy(buf.get(..n).unwrap_or_default()).to_string();
        assert!(head.starts_with("HTTP/1.1 408"), "{head}");
        assert!(
            seen.0.lock().unwrap().is_empty(),
            "the handler saw a request whose body never came"
        );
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
