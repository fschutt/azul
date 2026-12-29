//! The connections of a client: one for each node, made when a question needs it.
//!
//! - Many questions run on one connection at the same time, each in a stream of its own. When two
//!   need a node that has no connection yet, one of them dials and the other waits for it.
//! - A node that could not be reached a moment ago is not dialled again for each of the questions
//!   that waited: they all hear the same reason.
//! - A connection goes when nobody has used it for a while, when it is an hour old, or when the
//!   network of the device changes.

use std::{
    collections::BTreeMap,
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use azlin_regbase::{ClientVersion, Exporter, Features};
use azlin_wire::{
    head::Header,
    verbs::{Caller, HasMap, Hello, Platform},
};
use bytes::Bytes;
use noq::{ConnectError, Connecting, VarInt};

use crate::{
    account::{Account, Speaker},
    fault::NoLink,
    link::{close_when_unused, Link, Proven, Sending, Unproven},
    node::{NodeAt, NodeId},
    settings::{ClientSettings, Limits},
    tasks::{Owned, Tasks},
    tls::{self, NoTls},
    turns::held,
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

/// The place for the connection to one node.
#[derive(Default)]
struct Place {
    link: Option<Arc<Link>>,
    failed: Option<(Instant, SocketAddr, NoLink)>,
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
    places: Mutex<BTreeMap<NodeId, Arc<tokio::sync::Mutex<Place>>>>,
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
            places: Mutex::new(BTreeMap::new()),
        })
    }

    /// For whom the client speaks from now on. Questions that are on their way keep their
    /// connection, the next one says `hello` anew.
    pub(crate) fn speak_for(&self, account: Option<Arc<dyn Account>>) {
        self.speaker.set(account);
        self.forget_links();
    }

    pub(crate) fn account(&self) -> Option<Arc<dyn Account>> {
        self.speaker.now()
    }

    /// The next question makes a new connection. Those that run go on where they are, and a
    /// connection goes with the last one on it.
    pub(crate) fn forget_links(&self) {
        held(&self.places).clear();
    }

    pub(crate) fn is_stranger(&self) -> bool {
        self.speaker.now().is_none()
    }

    /// The connection to a node: the one that is there, or a new one. The node has proved itself on
    /// it, and has let us in.
    pub(crate) async fn link(&self, at: &NodeAt, map: HasMap) -> Result<Arc<Link>, NoLink> {
        let place = Arc::clone(held(&self.places).entry(at.id).or_default());
        // Held while one of us dials, so that the others wait for that connection.
        let mut place = place.lock().await;
        if let Some(link) = place
            .link
            .as_ref()
            .filter(|link| link.is_good(self.limits.life))
        {
            return Ok(Arc::clone(link));
        }
        place.link = None;
        match &place.failed {
            Some((when, address, why)) if *address == at.address && when.elapsed() < FRESH => {
                return Err(why.clone());
            }
            _ => place.failed = None,
        }
        match Box::pin(self.dial(at, map, self.speaker.now())).await {
            Ok(link) => {
                let link = Arc::new(link);
                self.tasks
                    .spawn(close_when_unused(Arc::downgrade(&link), self.limits.idle));
                place.link = Some(Arc::clone(&link));
                Ok(link)
            }
            Err(why) => {
                place.failed = Some((Instant::now(), at.address, why.clone()));
                Err(why)
            }
        }
    }

    /// Makes a connection of its own: the handshake, the proof of the node, and only then who we
    /// are.
    pub(crate) async fn dial(
        &self,
        at: &NodeAt,
        map: HasMap,
        account: Option<Arc<dyn Account>>,
    ) -> Result<Link, NoLink> {
        let proving = async { self.open(at).await?.prove(&at.id, &self.tasks).await };
        let proven = match tokio::time::timeout(self.limits.connect, proving).await {
            Ok(proven) => proven?,
            Err(_) => return Err(NoLink::Silent),
        };
        let hello = self.hello(&proven, map, account).await?;
        proven.greet(&hello, self.limits.answer).await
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
                let body = said.into_body().and_then(|body| body.encode().ok());
                (Caller::Known, body.ok_or(NoLink::NoCredential)?)
            }
        };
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

    /// Closes every connection now. The questions on them end without an answer, and the next one
    /// makes a new connection: after the network of the device has changed.
    pub(crate) fn close_links(&self) {
        for place in std::mem::take(&mut *held(&self.places)).into_values() {
            // Whoever dials at this moment holds the place, and his connection is already a new one.
            if let Ok(mut place) = place.try_lock() {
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
        // A node that does not hear it notices by itself after a minute.
        let _ = tokio::time::timeout(self.limits.farewell, goodbye).await;
        self.forget_links();
    }
}
