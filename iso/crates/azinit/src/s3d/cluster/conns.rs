//! The connections that this server opens to the others: one for each, HTTP/2 on a link that both ends proved ([`azlin_mesh::open`]), and
//! every request to that server is a stream of it. The other direction has a connection of its own, which the other server opens.
//!
//! - A connection is opened by a task of its own, within [`CONNECT`]. A request that has less time than that ends without it, and the next
//!   one finds it open.
//! - It is used while the server is a member with the same id at the same address, and until shortly before the other end takes no more
//!   requests on it. Then a new one is opened, and the requests on the old one end there.
//! - What a request came to says whether it left ([`ClusterError`]): only one that never left is sent a second time.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use azlin_mesh::{me::LIFE, open as link, standing::Standing, Id, Me};
use azlin_proto::admin_doc::PeerLink;
use bytes::Bytes;
use futures::future::{BoxFuture, FutureExt, Shared};
use http::{Request, StatusCode};
use http_body_util::Full;
use hyper::client::conn::http2::{self, SendRequest};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::{timeout_at, Instant};

use super::net::{Net, NETWORK};
use super::{collect_capped, ClusterError, RPC_BODY_MAX};
use crate::util::panics::{guard, GuardedExecutor, Panicked};

/// How long a connection may take until it is open: TCP, the handshake, both proofs.
pub const CONNECT: Duration = Duration::from_secs(5);

/// How long new requests go on a connection. The other end takes none after [`LIFE`]; a request that crosses its goodbye on the way
/// would come back as one that may have been carried out.
const TAKES: Duration = LIFE.saturating_sub(Duration::from_secs(60));

/// How long a connection stays open that no request uses.
const IDLE: Duration = Duration::from_secs(90);

/// Why there is no connection to a server. Nothing of the request left this one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoLine {
    #[error("n{0} is no server of this cluster now, or its row names no id of its own")]
    NotAMember(u64),
    #[error("no connection to {0} within {n} s", n = CONNECT.as_secs())]
    TooLate(String),
    #[error("no connection to {0}: {1}")]
    Refused(String, String),
    #[error("{0} did not prove that it is the server of the list: {1}")]
    NotProved(String, String),
    #[error("{0} does not speak HTTP/2 on its link: {1}")]
    NoHttp(String, String),
    #[error("opening the connection failed inside this server: {0}")]
    Broke(String),
}

/// What came of a try to reach a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    /// It answered, whatever it said.
    Answer,
    /// No connection, or no answer in time.
    Nothing,
}

/// Whether the servers answer, from what the requests to them came to. It is told to the operator and closes a connection on which
/// nothing comes back; where data goes is decided elsewhere.
#[derive(Debug)]
struct Standings {
    of: Mutex<BTreeMap<u64, Standing>>,
    since: Instant,
}

impl Standings {
    fn note(&self, node: u64, heard: Heard) {
        let now = self.since.elapsed().as_secs();
        let changed = {
            let mut of = self.of.lock().unwrap_or_else(PoisonError::into_inner);
            of.entry(node)
                .or_default()
                .note(heard == Heard::Answer, now)
        };
        match changed {
            Some(true) => log::info!(target: "azlin::cluster", "n{node} answers"),
            Some(false) => {
                log::warn!(target: "azlin::cluster", "n{node} does not answer: {} requests in a row", azlin_mesh::standing::DOWN_AFTER);
            }
            None => {}
        }
    }

    fn of(&self, node: u64) -> PeerLink {
        let of = self.of.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(standing) = of.get(&node).filter(|standing| standing.is_known()) else {
            return PeerLink::NotKnown;
        };
        match (standing.is_up(), standing.is_doubtful()) {
            (true, false) => PeerLink::Answers,
            (true, true) => PeerLink::Doubtful,
            (false, _) => PeerLink::Silent,
        }
    }

    fn forget(&self, node: u64) {
        let mut of = self.of.lock().unwrap_or_else(PoisonError::into_inner);
        of.remove(&node);
    }
}

type Sender = SendRequest<Full<Bytes>>;
/// A connection that is being opened or is open. Everybody who needs it waits for the same one.
type Opening = Shared<BoxFuture<'static, Result<Sender, NoLine>>>;

/// The connection to one server.
#[derive(Clone)]
struct Line {
    addr: String,
    /// Who proved to be there; none on the connections of tests, which prove nothing.
    id: Option<Id>,
    opened: Instant,
    used: Instant,
    sender: Opening,
}

/// Whether the next request goes on a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// Yes, when it is open: it may still be on its way.
    Good,
    /// The server has another address or another id now.
    Elsewhere,
    /// It is near the end of its life.
    Old,
    Closed,
    /// It never opened.
    Failed,
}

impl Line {
    fn fit(&self, addr: &str, id: Option<Id>, now: Instant) -> Fit {
        if self.addr != addr || self.id != id {
            return Fit::Elsewhere;
        }
        if now.saturating_duration_since(self.opened) >= TAKES {
            return Fit::Old;
        }
        match self.sender.clone().now_or_never() {
            None => Fit::Good,
            Some(Ok(sender)) if sender.is_closed() => Fit::Closed,
            Some(Ok(_)) => Fit::Good,
            Some(Err(_)) => Fit::Failed,
        }
    }
}

/// The connections to the other servers.
pub struct Conns {
    /// Who this server is and who the others are. None only in tests: then the connections are plain. With one, no connection is ever
    /// opened without the proofs.
    net: Option<Net>,
    lines: Mutex<BTreeMap<u64, Line>>,
    standings: Arc<Standings>,
}

impl Conns {
    pub fn new(net: Option<Net>) -> Conns {
        Conns {
            net,
            lines: Mutex::default(),
            standings: Arc::new(Standings {
                of: Mutex::default(),
                since: Instant::now(),
            }),
        }
    }

    /// Whether `node` answers this server's requests.
    pub fn standing(&self, node: u64) -> PeerLink {
        self.standings.of(node)
    }

    fn lines(&self) -> MutexGuard<'_, BTreeMap<u64, Line>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The connection to `node` at `addr`: the one there is, or a new one.
    fn line(&self, node: u64, addr: &str) -> Result<Line, NoLine> {
        let now = Instant::now();
        let proof = match &self.net {
            None => None,
            Some(net) => {
                let Some(id) = net.nodes().id_of(node).filter(|id| net.has(id)) else {
                    self.lines().remove(&node);
                    self.standings.forget(node);
                    return Err(NoLine::NotAMember(node));
                };
                Some((Arc::clone(net.me()), id))
            }
        };
        let id = proof.as_ref().map(|(_, id)| *id);
        let mut lines = self.lines();
        lines.retain(|of, line| *of == node || self.stays(line, now));
        if let Some(line) = lines.get_mut(&node) {
            if line.fit(addr, id, now) == Fit::Good {
                line.used = now;
                return Ok(line.clone());
            }
        }
        let line = Line {
            addr: addr.to_string(),
            id,
            opened: now,
            used: now,
            sender: self.open(node, addr.to_string(), proof),
        };
        lines.insert(node, line.clone());
        Ok(line)
    }

    /// Whether the server of a connection is still one of the cluster.
    fn is_in(&self, line: &Line) -> bool {
        match (&self.net, &line.id) {
            (Some(net), Some(id)) => net.has(id),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        }
    }

    /// Whether a connection that is not asked for now stays open: it was used a moment ago.
    fn stays(&self, line: &Line, now: Instant) -> bool {
        self.is_in(line) && now.saturating_duration_since(line.used) < IDLE
    }

    /// Opens a connection in a task of its own, which notes a failure once, however many requests wait for it.
    fn open(&self, node: u64, addr: String, proof: Option<(Arc<Me>, Id)>) -> Opening {
        let standings = Arc::clone(&self.standings);
        let task = tokio::spawn(guard(async move {
            let opened = open_by(Instant::now() + CONNECT, addr, proof).await;
            if opened.is_err() {
                standings.note(node, Heard::Nothing);
            }
            opened
        }));
        async move {
            match task.await {
                Ok(Ok(opened)) => opened,
                Ok(Err(Panicked(why))) => Err(NoLine::Broke(why)),
                Err(ended) => Err(NoLine::Broke(ended.to_string())),
            }
        }
        .boxed()
        .shared()
    }

    /// Takes a connection out that is of no use, unless there is a newer one already.
    fn drop_line(&self, node: u64, opened: Instant) {
        let mut lines = self.lines();
        if lines.get(&node).is_some_and(|line| line.opened == opened) {
            lines.remove(&node);
        }
    }

    /// A request that went out had no answer. When the server counts as silent, the connection goes: one whose other end vanished
    /// without a word looks open for a quarter of an hour. One that has just been opened stays, the failure is from before it.
    fn silent(&self, node: u64, line: &Line) {
        self.standings.note(node, Heard::Nothing);
        match self.standings.of(node) {
            PeerLink::Silent if line.opened.elapsed() >= CONNECT => {
                self.drop_line(node, line.opened);
            }
            PeerLink::Silent
            | PeerLink::Answers
            | PeerLink::Doubtful
            | PeerLink::NotKnown
            | PeerLink::ThisNode => {}
        }
    }

    /// Sends `request` to `node` at `addr` and reads the answer, until `by`.
    ///
    /// # Errors
    ///
    /// [`ClusterError::Unsent`] when nothing of the request left this server; any other one when it may have been carried out.
    pub async fn ask(
        &self,
        node: u64,
        addr: &str,
        mut request: Request<Full<Bytes>>,
        by: Instant,
    ) -> Result<(StatusCode, Bytes), ClusterError> {
        let unsent = |why: &NoLine| ClusterError::Unsent(why.to_string());
        let mut last = String::new();
        // a connection can end between the look at it and the request; the request comes back whole then
        for _ in 0..2 {
            let line = self.line(node, addr).map_err(|why| unsent(&why))?;
            let mut sender = match timeout_at(by, line.sender.clone()).await {
                Ok(Ok(sender)) => sender,
                Ok(Err(why)) => return Err(unsent(&why)),
                Err(_) => {
                    let why = format!("the connection to {addr} was not open in time");
                    return Err(ClusterError::Unsent(why));
                }
            };
            let answer = match timeout_at(by, sender.try_send_request(request)).await {
                Ok(Ok(answer)) => answer,
                Ok(Err(mut failed)) => {
                    let back = failed.take_message();
                    let why = failed.into_error().to_string();
                    let Some(back) = back else {
                        self.silent(node, &line);
                        return Err(ClusterError::Unreachable(why));
                    };
                    self.drop_line(node, line.opened);
                    (request, last) = (back, why);
                    continue;
                }
                Err(_) => {
                    self.silent(node, &line);
                    return Err(ClusterError::Timeout(format!("n{node} did not answer")));
                }
            };
            let status = answer.status();
            let body = match timeout_at(by, collect_capped(answer.into_body(), RPC_BODY_MAX)).await
            {
                Ok(Ok(body)) => body,
                Ok(Err(why)) => {
                    self.silent(node, &line);
                    return Err(ClusterError::Unreachable(why));
                }
                Err(_) => {
                    self.silent(node, &line);
                    return Err(ClusterError::Timeout(format!(
                        "n{node} did not finish its answer"
                    )));
                }
            };
            // a server that was taken out while it answered says nothing any more that counts
            if !self.is_in(&line) {
                self.drop_line(node, line.opened);
                let why = format!("n{node} was taken out of the cluster before its answer came");
                return Err(ClusterError::Unreachable(why));
            }
            self.standings.note(node, Heard::Answer);
            return Ok((status, body));
        }
        self.standings.note(node, Heard::Nothing);
        Err(ClusterError::Unsent(last))
    }
}

/// Opens a connection to `addr` until `by`: with a `proof`, a link to the server with that id and to no other.
async fn open_by(
    by: Instant,
    addr: String,
    proof: Option<(Arc<Me>, Id)>,
) -> Result<Sender, NoLine> {
    let refused = |error: std::io::Error| NoLine::Refused(addr.clone(), error.to_string());
    let opening = async {
        let socket = TcpStream::connect(&addr).await.map_err(refused)?;
        socket.set_nodelay(true).map_err(refused)?;
        let Some((me, id)) = proof else {
            return speak(socket, &addr).await;
        };
        let opened = link::call(&me, socket, NETWORK, &id, by.into_std()).await;
        match opened {
            Ok(open) => speak(open.into_stream(), &addr).await,
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => {
                Err(NoLine::TooLate(addr.clone()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                Err(NoLine::NotProved(addr.clone(), error.to_string()))
            }
            Err(error) => Err(refused(error)),
        }
    };
    timeout_at(by, opening)
        .await
        .unwrap_or_else(|_| Err(NoLine::TooLate(addr.clone())))
}

/// Starts HTTP/2 on a stream. The connection runs in a task of its own until nobody holds a sender of it and its requests have ended.
async fn speak<S>(stream: S, addr: &str) -> Result<Sender, NoLine>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (sender, connection) = http2::Builder::new(GuardedExecutor)
        .timer(TokioTimer::new())
        .adaptive_window(true)
        .keep_alive_interval(crate::s3d::H2.ping)
        .keep_alive_timeout(crate::s3d::H2.ping_timeout)
        .handshake(TokioIo::new(stream))
        .await
        .map_err(|error| NoLine::NoHttp(addr.to_string(), error.to_string()))?;
    let addr = addr.to_string();
    tokio::spawn(guard(async move {
        if let Err(error) = connection.await {
            log::debug!("the cluster connection to {addr} ended: {error}");
        }
    }));
    Ok(sender)
}

#[cfg(test)]
#[path = "conns_tests.rs"]
mod tests;
