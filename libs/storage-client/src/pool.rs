//! The connections of a client: one for each address of a node, made when a question needs it.
//!
//! - Many questions run on one connection at the same time, each in a stream of its own. When two
//!   need a node that has no connection yet, one of them dials and the other waits for it.
//! - A node that could not be reached a moment ago is not dialled again for each of the questions
//!   that waited: they all hear the same reason.
//! - A node that does not answer soon is not waited for alone: the next one is dialled as well, and the
//!   first that proves who it is wins ([`Pool::race`]). That is about connections only. The `hello` and
//!   the question go to the one that has won, so no question is sent twice because of it.
//! - A connection goes when nobody has used it for a while, when it is an hour old, or when the
//!   network of the device changes.

use std::{
    collections::BTreeMap,
    future::Future,
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    task::Poll,
    time::{Duration, Instant},
};

use azlin_regbase::{ClientVersion, Exporter, Features};
use azlin_wire::{
    head::Header,
    values::CredentialBytes,
    verbs::{Caller, HasMap, Hello, Platform},
};
use bytes::Bytes;
use noq::{ConnectError, Connecting, VarInt};
use tokio::sync::OwnedMutexGuard;

use crate::{
    account::{Account, Holder, Introduction, Says, Speaker},
    ends::ShownEnds,
    fault::NoLink,
    link::{close_when_unused, Link, Proven, Sending, Unproven},
    node::{NodeAt, NodeId},
    nodes::Nodes,
    settings::{ClientSettings, Limits},
    tasks::{Owned, Tasks},
    tls::{self, NoTls},
    turns::held,
    visit::VisitsAs,
};

/// How long a failed connection counts for the questions that come right after it.
const FRESH: Duration = Duration::from_secs(1);

/// The sockets of this device, one for each kind of address, made when they are needed. A socket for
/// both kinds is not the same on every system.
#[derive(Default)]
struct Sockets {
    v4: Option<noq::Endpoint>,
    v6: Option<noq::Endpoint>,
}

/// The place for the connection to one node at one address.
#[derive(Default)]
struct Place {
    link: Option<Arc<Link>>,
    failed: Option<(Instant, Failed)>,
}

/// What failed at a node. The reason alone does not say it: a node can turn us away before its proof
/// and after it.
#[derive(Clone)]
enum Failed {
    /// It has not proved who it is. Another node is as good.
    Proof(NoLink),
    /// It has proved who it is, and then something about us failed: the person did not open the
    /// keychain, or the device was taken out. No other node is tried because of it. The person would be
    /// asked again at each one.
    Greeting(NoLink),
}

/// A place, and what others may see of it while one question holds it.
#[derive(Default)]
struct Seat {
    place: Arc<tokio::sync::Mutex<Place>>,
    /// The node has proved itself, and we say who we are. A person may be asked to open the keychain
    /// for that, so nobody begins the same with another node meanwhile.
    is_greeting: AtomicBool,
}

/// Holds [`Seat::is_greeting`] until the greeting ends, also when it is given up.
struct Greeting(Arc<Seat>);

impl Greeting {
    fn begin(seat: Arc<Seat>) -> Greeting {
        seat.is_greeting.store(true, Ordering::Release);
        Greeting(seat)
    }
}

impl Drop for Greeting {
    fn drop(&mut self) {
        self.0.is_greeting.store(false, Ordering::Release);
    }
}

/// What ends a race: the connection that was there, or a new one on which the node has proved itself.
enum Reached {
    Link(Arc<Link>),
    /// The node had proved itself for another question just now, and the greeting failed.
    NotGreeted(NoLink),
    Proven {
        greeting: Greeting,
        place: OwnedMutexGuard<Place>,
        node: Proven,
    },
}

/// The try to reach one node.
struct Try<'a, T> {
    at: NodeAt,
    work: Pin<Box<dyn Future<Output = Result<T, NoLink>> + Send + 'a>>,
}

/// Waits for the first of them that ends, and takes it out.
async fn first_end<T>(running: &mut Vec<Try<'_, T>>) -> (NodeAt, Result<T, NoLink>) {
    std::future::poll_fn(|context| {
        for place in 0..running.len() {
            if let Poll::Ready(end) = running[place].work.as_mut().poll(context) {
                return Poll::Ready((running.swap_remove(place).at, end));
            }
        }
        Poll::Pending
    })
    .await
}

pub(crate) struct Pool {
    config: noq::ClientConfig,
    limits: Limits,
    version: ClientVersion,
    platform: Platform,
    speaker: Speaker,
    tasks: Arc<Tasks>,
    /// None after the end, so that nobody makes a new one then.
    sockets: Mutex<Option<Sockets>>,
    /// By the address too: a node whose first address is dead is tried at the second one meanwhile.
    seats: Mutex<BTreeMap<(NodeId, SocketAddr), Arc<Seat>>>,
    ends: ShownEnds,
}

/// What somebody says about himself, as the body of a `hello`.
fn written(said: Introduction) -> Result<Vec<u8>, NoLink> {
    let body = said.into_body().and_then(|body| body.encode().ok());
    body.ok_or(NoLink::NoCredential)
}

impl Pool {
    pub(crate) fn new(settings: &ClientSettings, tasks: Arc<Tasks>) -> Result<Pool, NoTls> {
        Ok(Pool {
            config: tls::connection(&settings.provider)?,
            limits: settings.limits,
            version: settings.version,
            platform: settings.platform,
            speaker: Speaker::nobody(),
            tasks,
            sockets: Mutex::new(Some(Sockets::default())),
            seats: Mutex::new(BTreeMap::new()),
            ends: ShownEnds::default(),
        })
    }

    /// What servers have shown of the end of a right.
    pub(crate) const fn ends(&self) -> &ShownEnds {
        &self.ends
    }

    /// For whom the client speaks from now on. Questions that are on their way keep their
    /// connection, the next one says `hello` anew.
    pub(crate) fn speak_for(&self, account: Option<Arc<dyn Account>>) {
        self.speaker.set(account);
        self.ends.forget();
        self.forget_links();
    }

    pub(crate) fn account(&self) -> Option<Arc<dyn Account>> {
        self.speaker.now()
    }

    /// The credential of the last `hello` for this account.
    pub(crate) fn credential(&self) -> Option<CredentialBytes> {
        self.speaker.credential()
    }

    /// The next question makes a new connection. Those that run go on where they are, and a
    /// connection goes with the last one on it.
    pub(crate) fn forget_links(&self) {
        held(&self.seats).clear();
    }

    pub(crate) fn is_stranger(&self) -> bool {
        self.speaker.now().is_none()
    }

    /// The connection to the first of these nodes that answers: the one that is there, or a new one. The
    /// node has proved itself on it, and has let us in. An error has the node that it is about.
    pub(crate) async fn link(
        &self,
        to: Vec<NodeAt>,
        wait: Duration,
        nodes: &Nodes,
        map: HasMap,
    ) -> Result<(NodeAt, Arc<Link>), (Option<NodeAt>, NoLink)> {
        let (at, reached) = self
            .race(to, wait, |at| self.reach(at, nodes), nodes)
            .await?;
        let (_greeting, mut place, node) = match reached {
            Reached::Link(link) => return Ok((at, link)),
            Reached::NotGreeted(why) => return Err((Some(at), why)),
            Reached::Proven {
                greeting,
                place,
                node,
            } => (greeting, place, node),
        };
        match Box::pin(self.greet(node, map, self.speaker.now())).await {
            Ok(link) => {
                let link = Arc::new(link);
                self.tasks
                    .spawn(close_when_unused(Arc::downgrade(&link), self.limits.idle));
                place.link = Some(Arc::clone(&link));
                Ok((at, link))
            }
            Err(why) => {
                place.failed = Some((Instant::now(), Failed::Greeting(why.clone())));
                Err((Some(at), why))
            }
        }
    }

    /// A connection of its own to the first of these nodes that answers, on which this device is a
    /// stranger until somebody says `hello`.
    pub(crate) async fn stranger(
        &self,
        to: Vec<NodeAt>,
        nodes: &Nodes,
    ) -> Result<(NodeAt, Proven), (Option<NodeAt>, NoLink)> {
        self.race(to, self.limits.next, |at| self.prove(at, nodes), nodes)
            .await
    }

    /// Tries the nodes in their order. When one has not answered after `wait`, the next one is tried as
    /// well, and when one fails, the next one at once. The first that proves itself wins. The others are
    /// dropped, and that closes their connections.
    ///
    /// Example: of three servers one is off, and it is the first in the order. The second one is dialled
    /// after 300 ms, and the question is on its way long before the first would have been given up.
    async fn race<'a, T, F>(
        &'a self,
        to: Vec<NodeAt>,
        wait: Duration,
        reach: impl Fn(NodeAt) -> F,
        nodes: &Nodes,
    ) -> Result<(NodeAt, T), (Option<NodeAt>, NoLink)>
    where
        F: Future<Output = Result<T, NoLink>> + Send + 'a,
    {
        let mut waiting = to.into_iter().peekable();
        let mut running: Vec<Try<'a, T>> = Vec::new();
        let mut nobody = (None, NoLink::NoneKnown);
        loop {
            if !self.greets_one_of(&running) {
                if let Some(at) = waiting.next() {
                    let work = Box::pin(reach(at));
                    running.push(Try { at, work });
                } else if running.is_empty() {
                    return Err(nobody);
                }
            }
            let ended = tokio::select! {
                biased;
                ended = first_end(&mut running) => ended,
                () = tokio::time::sleep(wait), if waiting.peek().is_some() => continue,
            };
            match ended {
                (at, Ok(reached)) => {
                    // Noted before they are dropped. Whoever waits for one of them would dial it anew
                    // otherwise, although there is a connection now.
                    for slower in &running {
                        nodes.did_not_answer(slower.at);
                    }
                    return Ok((at, reached));
                }
                (at, Err(why)) => {
                    // A node that says why it takes nobody says more than one that is silent.
                    if !matches!(nobody.1, NoLink::TurnedAway(_)) {
                        nobody = (Some(at), why);
                    }
                }
            }
        }
    }

    /// Whether one of these has proved itself and is hearing who we are, for another question. No
    /// further node is tried then: a person would be asked twice to open the keychain.
    fn greets_one_of<T>(&self, running: &[Try<'_, T>]) -> bool {
        let seats = held(&self.seats);
        running.iter().any(|one| {
            let seat = seats.get(&(one.at.id, one.at.address));
            seat.is_some_and(|seat| seat.is_greeting.load(Ordering::Acquire))
        })
    }

    /// The connection to one node that is there, or the proof of the node on a new one.
    async fn reach(&self, at: NodeAt, nodes: &Nodes) -> Result<Reached, NoLink> {
        let seat = Arc::clone(held(&self.seats).entry((at.id, at.address)).or_default());
        let began = Instant::now();
        // Held while one of us dials, so that the others wait for that connection.
        let mut place = Arc::clone(&seat.place).lock_owned().await;
        if let Some(link) = place
            .link
            .as_ref()
            .filter(|link| link.is_good(self.limits.life))
        {
            return Ok(Reached::Link(Arc::clone(link)));
        }
        place.link = None;
        match &place.failed {
            Some((when, failed)) if when.elapsed() < FRESH => {
                return match failed.clone() {
                    Failed::Proof(why) => Err(why),
                    Failed::Greeting(why) => Ok(Reached::NotGreeted(why)),
                };
            }
            Some(_) | None => place.failed = None,
        }
        // While this question waited here, the one before it got its connection from another node, and
        // that one is there for this question too. A question that comes later dials: the node that has
        // won may have named this one as the leader.
        if nodes.did_not_answer_since(&at, began) {
            return Err(NoLink::Silent);
        }
        match self.prove(at, nodes).await {
            Ok(node) => Ok(Reached::Proven {
                greeting: Greeting::begin(seat),
                place,
                node,
            }),
            Err(why) => {
                place.failed = Some((Instant::now(), Failed::Proof(why.clone())));
                Err(why)
            }
        }
    }

    /// Makes a new connection: the handshake and the proof of the node. It has heard nothing of us yet.
    async fn prove(&self, at: NodeAt, nodes: &Nodes) -> Result<Proven, NoLink> {
        let proving = async { self.open(&at).await?.prove(&at.id, &self.tasks).await };
        let proven = tokio::time::timeout(self.limits.connect, proving).await;
        let proven = proven.unwrap_or(Err(NoLink::Silent));
        if proven.is_err() {
            nodes.did_not_answer(at);
        }
        proven
    }

    /// Says to a node that has proved itself who we are.
    pub(crate) async fn greet(
        &self,
        node: Proven,
        map: HasMap,
        account: Option<Arc<dyn Account>>,
    ) -> Result<Link, NoLink> {
        let hello = self.hello(&node, map, account).await?;
        let greeted = node.greet(&hello, self.limits.answer).await;
        greeted.map_err(|(why, body)| {
            if let NoLink::Refused(why) = &why {
                self.ends.hears(why.to_ask_next(), &body);
            }
            why
        })
    }

    /// Greets a node with a credential that has just come and that nobody here has checked yet. What the node says about it is noted nowhere.
    pub(crate) async fn greet_with(
        &self,
        node: Proven,
        map: HasMap,
        says: Says,
    ) -> Result<Link, NoLink> {
        let exporter = Exporter::from_bytes(*node.exporter());
        let said = self.tasks.blocking(move || says(&exporter)).await;
        let said = said
            .map_err(|_| NoLink::Ended)?
            .map_err(|_| NoLink::NoCredential)?;
        let hello = self.hello_as(Caller::Known, map, written(said)?)?;
        let greeted = node.greet(&hello, self.limits.answer).await;
        greeted.map_err(|(why, _)| why)
    }

    /// Greets a node for a visit to a link. The account of this program is named only for [`VisitsAs::Person`].
    pub(crate) async fn greet_on_a_visit(
        &self,
        node: Proven,
        map: HasMap,
        visits_as: VisitsAs,
    ) -> Result<Link, NoLink> {
        let (caller, body) = match visits_as {
            VisitsAs::Person => {
                let account = self.speaker.now().ok_or(NoLink::NoCredential)?;
                return self.greet(node, map, Some(account)).await;
            }
            VisitsAs::Nobody => (Caller::Stranger, Vec::new()),
            VisitsAs::Link(credential) => {
                let holder = Holder::Link;
                let said = Introduction { credential, holder };
                (Caller::Known, written(said)?)
            }
        };
        let hello = self.hello_as(caller, HasMap::Never, body)?;
        // What a server says about a link says nothing about this device.
        let greeted = node.greet(&hello, self.limits.answer).await;
        greeted.map_err(|(why, _)| why)
    }

    /// Says who we are, for this one connection. There is no time limit: the program may have to ask
    /// a person to open the keychain. A stop ends the question at once, and waits itself until the
    /// program has answered.
    async fn hello(
        &self,
        node: &Proven,
        map: HasMap,
        account: Option<Arc<dyn Account>>,
    ) -> Result<Sending<Hello>, NoLink> {
        let (caller, body) = match account {
            None => (Caller::Stranger, Vec::new()),
            Some(account) => {
                let exporter = Exporter::from_bytes(*node.exporter());
                let said = self.tasks.blocking(move || account.hello(&exporter)).await;
                let said = said
                    .map_err(|_| NoLink::Ended)?
                    .map_err(|_| NoLink::NoCredential)?;
                self.speaker.has_shown(&said.credential);
                (Caller::Known, written(said)?)
            }
        };
        self.hello_as(caller, map, body)
    }

    fn hello_as(
        &self,
        caller: Caller,
        map: HasMap,
        body: Vec<u8>,
    ) -> Result<Sending<Hello>, NoLink> {
        let hello = Hello {
            client: self.version,
            platform: self.platform,
            // None is in use yet. The first one comes with the first verb that needs it.
            features: Features::empty(),
            map,
            caller,
        };
        // A credential that is longer than a `hello` may be is none that a node would read.
        Sending::new(hello, Bytes::from(body)).ok_or(NoLink::NoCredential)
    }

    async fn open(&self, at: &NodeAt) -> Result<Unproven, NoLink> {
        let connecting = match self.begin(at.address).await? {
            // A phone takes the sockets of an app away while it sleeps. The one that is gone is
            // replaced, once.
            Err(ConnectError::EndpointStopping) => {
                self.forget_socket(&at.address);
                self.begin(at.address).await?
            }
            begun => begun,
        }?;
        Unproven::after(connecting).await
    }

    /// Makes the keys of a new connection, and sends the first packet.
    async fn begin(&self, to: SocketAddr) -> Result<Result<Connecting, ConnectError>, NoLink> {
        let (socket, config) = (self.socket(&to)?, self.config.clone());
        let begun = self
            .tasks
            .blocking(move || socket.connect_with(config, to, tls::NAME));
        begun.await.map_err(|_| NoLink::Ended)
    }

    fn socket(&self, to: &SocketAddr) -> Result<noq::Endpoint, NoLink> {
        let network = |error: io::Error| NoLink::Network(error.kind());
        let mut sockets = held(&self.sockets);
        let sockets = sockets.as_mut().ok_or(NoLink::Ended)?;
        let (socket, own): (_, SocketAddr) = match to {
            SocketAddr::V4(_) => (&mut sockets.v4, (Ipv4Addr::UNSPECIFIED, 0).into()),
            SocketAddr::V6(_) => (&mut sockets.v6, (Ipv6Addr::UNSPECIFIED, 0).into()),
        };
        if let Some(socket) = socket {
            return Ok(socket.clone());
        }
        let udp = UdpSocket::bind(own).map_err(network)?;
        let config = tls::endpoint().map_err(|_| NoLink::Network(io::ErrorKind::Other))?;
        let made = noq::Endpoint::new(config, None, udp, Arc::new(Owned(Arc::clone(&self.tasks))))
            .map_err(network)?;
        Ok(socket.insert(made).clone())
    }

    fn forget_socket(&self, to: &SocketAddr) {
        if let Some(sockets) = held(&self.sockets).as_mut() {
            match to {
                SocketAddr::V4(_) => sockets.v4 = None,
                SocketAddr::V6(_) => sockets.v6 = None,
            }
        }
    }

    /// The connection to this node that is there, if nobody is making a new one. It dials nobody and does not say who we are.
    pub(crate) fn standing(&self, at: &NodeAt) -> Option<Arc<Link>> {
        let seat = held(&self.seats).get(&(at.id, at.address)).cloned()?;
        let place = seat.place.try_lock().ok()?;
        let link = place.link.as_ref()?;
        link.is_good(self.limits.life).then(|| Arc::clone(link))
    }

    /// Closes every connection now. The questions on them end without an answer, and the next one
    /// makes a new connection: after the network of the device has changed.
    pub(crate) fn close_links(&self) {
        for seat in std::mem::take(&mut *held(&self.seats)).into_values() {
            // Whoever dials at this moment holds the place, and his connection is already a new one.
            if let Ok(mut place) = seat.place.try_lock() {
                if let Some(link) = place.link.take() {
                    link.close();
                }
            }
        }
    }

    /// Says goodbye to every node, for at most `farewell`. After this the sockets are gone, and no new
    /// one is made.
    pub(crate) async fn end(&self) {
        let sockets = held(&self.sockets).take().unwrap_or_default();
        for socket in [&sockets.v4, &sockets.v6].into_iter().flatten() {
            socket.close(VarInt::from_u32(0), b"");
        }
        let goodbye = async {
            for socket in [&sockets.v4, &sockets.v6].into_iter().flatten() {
                socket.wait_all_draining().await;
            }
        };
        // drop: a node that does not hear it notices by itself after a minute
        let _ = tokio::time::timeout(self.limits.farewell, goodbye).await;
        self.forget_links();
    }
}
