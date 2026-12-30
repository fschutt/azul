//! The network that this server is in now: the links to the others with the list that says who they are, the door through which they come in, and what they are
//! given. A server that gets into another network, or out of its own, has another one of these, and with the old one all its links end.

use std::{
    collections::BTreeMap,
    io,
    net::{Shutdown, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::Failure;
use azlin_mesh::{
    door::Door,
    files::{Finished, NotFetched},
    kept::Agreement,
    net::Net,
    Digest, Id, Member,
};
use zeroize::Zeroizing;

use super::{
    peer::{lock, Peer},
    shares::{self, Shares},
    takes::{NotGiven, Partner},
};
use crate::{clock::Clock, serverlist, store::Store};

/// The network of this server.
pub struct Joined {
    pub net: Net,
    pub(super) shares: Arc<Shares>,
    /// Where the others come in: closed until they were asked for a newer list ([`Joined::begin`]).
    door: OnceLock<Door>,
    /// The links that the others have opened, by number: who it is, and the socket, to end it when he is taken out or this server is.
    coming: Mutex<BTreeMap<u64, (Id, TcpStream)>>,
    count: AtomicU64,
    /// This server is not in this network any more, or it stops.
    over: AtomicBool,
}

/// A link that another server has opened, among the ones that end with the network. It is not when this is dropped.
pub(super) struct Coming<'a> {
    joined: &'a Joined,
    number: u64,
}

impl Drop for Coming<'_> {
    fn drop(&mut self) {
        lock(&self.joined.coming).remove(&self.number);
    }
}

impl Joined {
    /// The network `network`, of which this server holds a list. Nobody is asked and nobody is let in yet.
    ///
    /// # Errors
    ///
    /// The failure of the link key or of the key of the owner.
    pub(super) fn of(store: &Store, network: &str, clock: &Clock) -> Result<Joined, Failure> {
        let kept = Arc::new(serverlist::kept(store, network)?);
        let shares = Arc::new(Shares::new(store, clock));
        let (asks, list) = (Arc::clone(&shares), Arc::clone(&kept));
        // A link has no certificate, so the authorities that a person has blocked have no part in it: the signed list of the owner says who may be at the other end.
        let provider = Arc::new(azlin_tls::strict_provider());
        let net = Net::new(store.link_key()?, provider, kept, Box::new(move |_, from, file| asks.may(&list, from, file))).map_err(|why| Failure::config("link-key", why.to_string()))?;
        Ok(Joined { net, shares, door: OnceLock::new(), coming: Mutex::default(), count: AtomicU64::new(0), over: AtomicBool::new(false) })
    }

    /// Asks the others for a newer list, and lets them in after that. It takes a few seconds at most ([`azlin_mesh::door::BEGIN_TIME`]), whoever answers: one that was off
    /// may not know that a server was taken out, and would let it in.
    pub fn begin(&self) {
        if self.door.get().is_none() {
            // Only the thread that takes from the others begins.
            self.door.get_or_init(|| Door::new(vec![self.net.begin()]));
        }
    }

    /// Where the others come in; `None` before [`Joined::begin`] has ended, and when this network is over.
    #[must_use]
    pub fn door(&self) -> Option<&Door> {
        self.door.get().filter(|_| !self.over.load(Ordering::SeqCst))
    }

    /// Whether another server has said since the start which list it has. Until then this one hands out nothing that a server must not have that was taken out meanwhile.
    #[must_use]
    pub fn is_confirmed(&self) -> bool {
        match self.net.kept().agreement(self.net.me().id()) {
            Agreement::NotConfirmed => false,
            Agreement::Agree | Agreement::Differ | Agreement::Alone => true,
        }
    }

    /// Notes a link that the server `from` has opened.
    pub(super) fn came(&self, from: &Id, stream: &TcpStream) -> io::Result<Coming<'_>> {
        let number = self.count.fetch_add(1, Ordering::Relaxed);
        lock(&self.coming).insert(number, (*from, stream.try_clone()?));
        let coming = Coming { joined: self, number };
        // [`Joined::end`] may have looked before this one was there.
        if self.over.load(Ordering::SeqCst) { Err(io::ErrorKind::ConnectionAborted.into()) } else { Ok(coming) }
    }

    /// Ends the links that servers have opened which the list names no more.
    pub(super) fn cut_who_left(&self) {
        let held = self.net.kept().held();
        for (from, socket) in lock(&self.coming).values() {
            match held.member(from) {
                // drop: it fails when the other side has closed it already
                Member::No => drop(socket.shutdown(Shutdown::Both)),
                Member::Yes | Member::NotKnown => {}
            }
        }
    }

    /// Ends all links, also under a question to a server that says nothing, and lets nobody in any more.
    pub fn end(&self) {
        self.over.store(true, Ordering::SeqCst);
        self.net.peers().iter().for_each(|peer| peer.dismiss());
        // drop: it fails when the other side has closed it already
        lock(&self.coming).values().for_each(|(_, socket)| drop(socket.shutdown(Shutdown::Both)));
    }

    /// The links that others have opened to this server and that are open now.
    #[must_use]
    pub fn coming(&self) -> usize {
        lock(&self.coming).len()
    }
}

impl Drop for Joined {
    fn drop(&mut self) {
        self.end();
    }
}

/// Another server whose list was compared a moment ago, for [`super::takes`].
pub(super) struct Linked {
    pub(super) joined: Arc<Joined>,
    pub(super) peer: Arc<Peer>,
}

impl Partner for Linked {
    fn name(&self) -> &str {
        &self.peer.name
    }

    fn id(&self) -> &str {
        &self.peer.id
    }

    fn ask(&self, words: &str, most: u64, wait: Duration) -> Result<Zeroizing<Vec<u8>>, NotGiven> {
        let (first, body) = self.peer.ask(&format!("{} {words}", shares::WORD), usize::try_from(most).unwrap_or(usize::MAX), wait).map_err(|why| NotGiven::NoAnswer(why.to_string()))?;
        let body = Zeroizing::new(body);
        match first {
            first if first == shares::OK => Ok(body),
            first if first == shares::NONE => Err(NotGiven::NotThere),
            first if first == shares::WAIT => Err(NotGiven::Later),
            first => Err(NotGiven::NoAnswer(format!("it answered {}", azlin_sdt::text::plain_words(&first, 80)))),
        }
    }

    fn fetch(&self, id: &Digest, to: &std::path::Path, most: u64, deadline: Instant) -> Result<(), NotFetched> {
        let net = &self.joined.net;
        let fetched = net.fetch(id, to, most, &[Arc::clone(self.peer.links())], deadline);
        // It lies where files come in, and goes on from there: this server gives the one of its version.
        net.shelf.take_off(net.network(), id);
        match fetched? {
            Finished::Safe | Finished::NotSafe(..) => Ok(()),
        }
    }
}
