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

use azlin_mesh::fault::{Fault, Odd};
use azlin_mesh::peer::Failed;
use azlin_mesh::standing::{Change, Standing, Watch, DOWN_AFTER};
use azlin_mesh::{me::LIFE, open as link, Id, Me, Member};
use azlin_proto::admin_doc::PeerLink;
use azlin_proto::budget::Over;
use azlin_proto::units::ByteSize;
use bytes::Bytes;
use futures::future::{BoxFuture, FutureExt, Shared};
use http::{Request, StatusCode};
use http_body_util::Full;
use hyper::client::conn::http2::{self, SendRequest};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::{timeout_at, Instant};

use super::net::{Named, Net, NETWORK};
use super::{capped, collect_metered, BodyError, ClusterError};
use crate::util::panics::{guard, GuardedExecutor, Panicked};

/// How long a connection may take until it is open: TCP, the handshake, both proofs.
pub const CONNECT: Duration = Duration::from_secs(5);

/// How long new requests go on a connection. The other end takes none after [`LIFE`]; a request that crosses its goodbye on the way
/// would come back as one that may have been carried out.
const TAKES: Duration = LIFE.saturating_sub(Duration::from_secs(60));

/// How long a connection stays open that no request uses.
const IDLE: Duration = Duration::from_secs(90);

/// Why there is no connection to a server. Nothing of the request left this one.
#[derive(Debug, Clone, thiserror::Error)]
pub enum NoLine {
    #[error("n{0} is no server of this cluster now, or its row names no id for the links")]
    NotListed(u64),
    #[error("n{0} shares its id for the links with another node, or has two: nobody can tell who would answer")]
    Unclear(u64),
    #[error("n{0} is this server itself, by its id")]
    Itself(u64),
    #[error("the list of servers was not read yet, so n{0} is not called")]
    ListNotRead(u64),
    /// How the server stands after it, with the cause.
    #[error("no connection to {0}: {1}")]
    NotOpened(String, Standing),
    #[error("opening the connection failed inside this server: {0}")]
    Broke(String),
}

/// Whether the servers answer, from what the requests to them came to. It is told to the operator and closes a connection on which
/// nothing comes back; where data goes is decided elsewhere.
#[derive(Debug)]
struct Standings {
    of: Mutex<BTreeMap<u64, Watch>>,
    since: Instant,
}

impl Standings {
    /// Notes what came of a try to reach `node`: an answer, whatever it said, or why there was none. Gives how it stands now.
    fn note(&self, node: u64, came: Result<(), Failed>) -> Standing {
        let now = self.since.elapsed().as_secs();
        let (change, standing) = {
            let mut of = self.of.lock().unwrap_or_else(PoisonError::into_inner);
            let watch = of.entry(node).or_default();
            (watch.note(came, now), watch.standing().clone())
        };
        match change {
            Change::Up => log::info!(target: "azlin::cluster", "n{node} answers"),
            Change::Down => log::warn!(target: "azlin::cluster", "n{node}: {standing}"),
            // one that never answered does not go down: it is said once as well
            Change::Same => {
                if matches!(standing, Standing::NoWord { tries, .. } if tries == DOWN_AFTER) {
                    log::warn!(target: "azlin::cluster", "n{node}: {standing}");
                }
            }
        }
        standing
    }

    fn of(&self, node: u64) -> PeerLink {
        let of = self.of.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(watch) = of.get(&node) else {
            return PeerLink::NotAsked;
        };
        match watch.standing() {
            Standing::NotAsked => PeerLink::NotAsked,
            Standing::NoWord { .. } => PeerLink::NeverAnswered,
            Standing::Up { .. } => PeerLink::Answers,
            Standing::Doubtful { .. } => PeerLink::Doubtful,
            Standing::Down { .. } => PeerLink::Silent,
            Standing::Returning { .. } => PeerLink::Returning,
            Standing::Removed => PeerLink::NotListed,
        }
    }

    fn forget(&self, node: u64) {
        let mut of = self.of.lock().unwrap_or_else(PoisonError::into_inner);
        of.remove(&node);
    }
}

/// Whether a connection is of no use, because its server gave no answer often enough.
const fn is_silent(standing: &Standing) -> bool {
    match standing {
        Standing::Down { .. } | Standing::Removed => true,
        Standing::NoWord { tries, .. } => *tries >= DOWN_AFTER,
        Standing::NotAsked
        | Standing::Up { .. }
        | Standing::Doubtful { .. }
        | Standing::Returning { .. } => false,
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
        match self.net.as_ref().map(|net| net.nodes().id_of(node)) {
            Some(Named::NotListed | Named::Unclear) => PeerLink::NotListed,
            Some(Named::NotRead) => PeerLink::NotKnown,
            Some(Named::Is(_)) | None => self.standings.of(node),
        }
    }

    /// The id that `node` has to prove, by the list that holds now.
    fn named(net: &Net, node: u64) -> Result<Id, NoLine> {
        let id = match net.nodes().id_of(node) {
            Named::Is(id) => id,
            Named::NotListed => return Err(NoLine::NotListed(node)),
            Named::Unclear => return Err(NoLine::Unclear(node)),
            Named::NotRead => return Err(NoLine::ListNotRead(node)),
        };
        if id == *net.me().id() {
            return Err(NoLine::Itself(node));
        }
        Ok(id)
    }

    fn lines(&self) -> MutexGuard<'_, BTreeMap<u64, Line>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The connection to `node` at `addr`: the one there is, or a new one.
    fn line(&self, node: u64, addr: &str) -> Result<Line, NoLine> {
        let now = Instant::now();
        let proof = match &self.net {
            None => None,
            Some(net) => match Conns::named(net, node) {
                Ok(id) => Some((Arc::clone(net.me()), id)),
                // with no list nobody was taken out: what is known of the server stays
                Err(why @ NoLine::ListNotRead(_)) => return Err(why),
                Err(why) => {
                    self.lines().remove(&node);
                    self.standings.forget(node);
                    return Err(why);
                }
            },
        };
        let id = proof.as_ref().map(|(_, id)| *id);
        let mut lines = self.lines();
        lines.retain(|of, line| *of == node || self.stays(*of, line, now));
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

    /// Whether the server at the other end of the connection to `node` is still that node of the cluster: an id that names another node
    /// by now does not answer for this one.
    fn member(&self, node: u64, line: &Line) -> Member {
        match (&self.net, &line.id) {
            (Some(net), Some(id)) => match net.nodes().id_of(node) {
                Named::Is(now) if now == *id => Member::Yes,
                Named::Is(_) | Named::NotListed | Named::Unclear => Member::No,
                Named::NotRead => Member::NotKnown,
            },
            (None, None) => Member::Yes,
            (Some(_), None) | (None, Some(_)) => Member::No,
        }
    }

    /// Whether a connection that is not asked for now stays open: it was used a moment ago.
    fn stays(&self, node: u64, line: &Line, now: Instant) -> bool {
        match self.member(node, line) {
            Member::Yes | Member::NotKnown => now.saturating_duration_since(line.used) < IDLE,
            Member::No => false,
        }
    }

    /// Opens a connection in a task of its own, which notes a failure once, however many requests wait for it.
    fn open(&self, node: u64, addr: String, proof: Option<(Arc<Me>, Id)>) -> Opening {
        let standings = Arc::clone(&self.standings);
        let task = tokio::spawn(guard(async move {
            let opened = open_by(Instant::now() + CONNECT, &addr, proof).await;
            opened.map_err(|why| NoLine::NotOpened(addr, standings.note(node, Err(why))))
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
    fn silent(&self, node: u64, line: &Line, why: Fault) {
        let standing = self.standings.note(node, Err(Failed::NoAnswer(why)));
        if is_silent(&standing) && line.opened.elapsed() >= CONNECT {
            self.drop_line(node, line.opened);
        }
    }

    /// Sends `request` to `node` at `addr` and reads the answer, until `by` and no more than `most` bytes.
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
        most: ByteSize,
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
                    let error = failed.into_error();
                    let why = error.to_string();
                    let Some(back) = back else {
                        self.silent(node, &line, fault_of(error));
                        return Err(ClusterError::Unreachable(why));
                    };
                    self.drop_line(node, line.opened);
                    (request, last) = (back, why);
                    continue;
                }
                Err(_) => {
                    self.silent(node, &line, Fault::Late);
                    return Err(ClusterError::Timeout(format!("n{node} did not answer")));
                }
            };
            let status = answer.status();
            let body = collect_metered(answer.into_body(), capped(most));
            let body = match timeout_at(by, body).await {
                Ok(Ok(body)) => body,
                Ok(Err(why)) => {
                    self.silent(node, &line, fault_of_body(&why));
                    let why = match why {
                        BodyError::Over(Over::TooBig) => {
                            format!("more than {} bytes", most.get())
                        }
                        BodyError::Over(over) => over.name().to_string(),
                        BodyError::Broken(why) => why,
                    };
                    return Err(ClusterError::Unreachable(format!(
                        "the answer of n{node}: {why}"
                    )));
                }
                Err(_) => {
                    self.silent(node, &line, Fault::Late);
                    return Err(ClusterError::Timeout(format!(
                        "n{node} did not finish its answer"
                    )));
                }
            };
            // a server that was taken out while it answered says nothing any more that counts
            match self.member(node, &line) {
                Member::Yes => {}
                Member::No => {
                    self.drop_line(node, line.opened);
                    let why =
                        format!("n{node} was taken out of the cluster before its answer came");
                    return Err(ClusterError::Unreachable(why));
                }
                Member::NotKnown => {
                    let why = format!("whether n{node} is in the cluster cannot be read, so its answer does not count");
                    return Err(ClusterError::Unreachable(why));
                }
            }
            // drop: how it stands is for the status; the answer is what was asked for
            let _ = self.standings.note(node, Ok(()));
            return Ok((status, body));
        }
        let standing = self
            .standings
            .note(node, Err(Failed::NoLink(Fault::Closed)));
        Err(ClusterError::Unsent(format!("{last} ({standing})")))
    }
}

/// What a failure of the HTTP/2 connection is to the standing of the server.
fn fault_of(error: hyper::Error) -> Fault {
    if error.is_timeout() {
        Fault::Late
    } else if error.is_closed() || error.is_canceled() || error.is_incomplete_message() {
        Fault::Closed
    } else {
        Fault::Io(std::io::Error::other(error))
    }
}

/// The same for the body of an answer.
fn fault_of_body(error: &BodyError) -> Fault {
    match error {
        BodyError::Over(Over::TooBig) => Fault::Odd(Odd::LongAnswer),
        BodyError::Over(Over::Idle | Over::Total | Over::TooSlow) => Fault::Late,
        BodyError::Broken(_) => Fault::Closed,
    }
}

/// Opens a connection to `addr` until `by`: with a `proof`, a link to the server with that id and to no other.
async fn open_by(by: Instant, addr: &str, proof: Option<(Arc<Me>, Id)>) -> Result<Sender, Failed> {
    let socket = match timeout_at(by, TcpStream::connect(addr)).await {
        Ok(connected) => connected.map_err(Failed::Unreachable)?,
        Err(_) => return Err(Failed::Unreachable(std::io::ErrorKind::TimedOut.into())),
    };
    socket.set_nodelay(true).map_err(Failed::NoSocket)?;
    let speaking = async {
        match proof {
            None => speak(socket, addr).await,
            Some((me, id)) => {
                let open = link::call(&me, socket, NETWORK, &id, by.into_std()).await?;
                speak(open.into_stream(), addr).await
            }
        }
    };
    match timeout_at(by, speaking).await {
        Ok(opened) => opened.map_err(Failed::NoLink),
        Err(_) => Err(Failed::NoLink(Fault::Late)),
    }
}

/// Starts HTTP/2 on a stream. The connection runs in a task of its own until nobody holds a sender of it and its requests have ended.
async fn speak<S>(stream: S, addr: &str) -> Result<Sender, Fault>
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
        .map_err(fault_of)?;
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
