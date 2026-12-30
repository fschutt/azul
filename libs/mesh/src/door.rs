//! The door: how many strangers may stand at it at the same time, and for how long. Until somebody has proved which server he is, he costs a connection, a handshake
//! and a signature, and all that is known of him is the address that he comes from.
//!
//! A [`Place`] is what [`crate::link::answer`] and `open::answer` ask for before anything else, so no program can answer without a limit. And a door is opened
//! with [`Begun`], which there is only after the other servers were asked for a newer list.

use std::{
    collections::BTreeMap,
    fmt,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::{
    kept::Kept,
    me::{Member, Members},
    peer::lock,
    Id,
};

/// The links before their proof, in all.
pub const MOST: usize = 64;
/// The ones of them from strangers. The rest is left for the servers, and a server that has no place yet gets one also when all are taken.
pub const MOST_STRANGERS: usize = 24;
/// The ones from one address of a stranger, and the ones of one server from all its addresses.
pub const MOST_FROM_STRANGER: usize = 4;
/// For one server, at all its addresses. One of its addresses from which nobody stands there always gets a place, and it has at most 8: 4 in the list and 4 remembered.
pub const MOST_FROM_SERVER: usize = 16;
/// Over relays, all together, apart from the strangers: whoever fills the places of one kind does not take the ones of the other.
pub const MOST_NOT_KNOWN: usize = 12;
/// The addresses that are remembered for a server after it has proved itself from there, and for how long: one behind a router is a stranger only once.
const MOST_REMEMBERED: usize = 4;
const REMEMBERED: Duration = Duration::from_secs(12 * 3600);
/// How long somebody has to prove which server he is; ten times as long in the tests of the crate, whose arithmetic is not optimized.
pub const PROOF_TIME: Duration = Duration::from_millis(if cfg!(test) { 30_000 } else { 3_000 });
/// How long a server that starts waits for the others before it answers anybody.
pub const BEGIN_TIME: Duration = Duration::from_secs(5);

/// The servers of one network were asked for a newer list. A server that was not running may have missed that somebody was taken out, so this comes before the
/// first answer to anybody. `Net::start` and `open::begin` do it. [`Begun::by_itself`] is for a program that keeps its servers in something else than a [`Kept`].
#[derive(Clone)]
pub struct Begun {
    network: String,
    members: Members,
    server_at: ServerAt,
    /// How many servers were asked, and how many said which list they have in time. When none did, the program goes on with its own list, and
    /// [`Kept::agreement`] says that nobody confirmed it.
    pub asked: usize,
    pub answered: usize,
}

/// The server of the network that has this address now.
pub type ServerAt = Arc<dyn Fn(IpAddr) -> Option<Id> + Send + Sync>;

impl Begun {
    pub(crate) fn with(kept: &Arc<Kept>, asked: usize, answered: usize) -> Begun {
        let looks = Arc::clone(kept);
        let server_at = move |address| looks.held().known()?.list().server_at(address).map(|server| server.id);
        Begun { network: kept.network().to_string(), members: kept.members(), server_at: Arc::new(server_at), asked, answered }
    }

    /// For a program that knows its servers from somewhere else, as the storage servers do, which read rows that the owner signed: it says with this that it has
    /// looked for the newest ones, or that nobody could be reached.
    #[must_use]
    pub fn by_itself(network: &str, members: Members, server_at: ServerAt, asked: usize, answered: usize) -> Begun {
        Begun { network: network.to_string(), members, server_at, asked, answered }
    }
}

impl fmt::Debug for Begun {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Begun").field("network", &self.network).field("asked", &self.asked).field("answered", &self.answered).finish_non_exhaustive()
    }
}

/// Where somebody comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// The address is certain: the one of a TCP connection, or one of QUIC after its owner has answered there. Before that anybody can write the address of another
    /// one into a packet, and take the places of a server.
    At(IpAddr),
    /// Over a relay, which does not say it, or an address that is not certain. All of them have [`MOST_NOT_KNOWN`] places together.
    NotKnown,
}

impl From<SocketAddr> for Caller {
    fn from(address: SocketAddr) -> Caller {
        Caller::At(address.ip())
    }
}

/// Why somebody finds no place at the door. The program closes the connection.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Full {
    /// Too many come from this address, or from this server.
    ThisAddress,
    /// Too many come from addresses that no list names.
    Strangers,
    All,
}

impl fmt::Display for Full {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Full::ThisAddress => "too many links from this address have not said yet who they are",
            Full::Strangers => "too many links from unknown addresses have not said yet who they are",
            Full::All => "too many links have not said yet who they are",
        })
    }
}

impl std::error::Error for Full {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Server(Id),
    /// Of an address of IPv6 the first half: whoever has one has all with that half.
    Stranger(IpAddr),
    NotKnown,
}

#[derive(Debug, Default)]
struct Inside {
    networks: Mutex<Vec<Begun>>,
    /// By who it is, and for a server also from where.
    places: Mutex<BTreeMap<(Source, Option<IpAddr>), usize>>,
    /// The strange addresses from which a server has proved itself: of which network, which one, and when.
    proved: Mutex<BTreeMap<IpAddr, (String, Id, Instant)>>,
}

/// The door of a program. A clone is the same one.
#[derive(Clone, Debug)]
pub struct Door(Arc<Inside>);

/// One place at the door, until the proof is there or the time is over. Free again when it is dropped.
#[derive(Debug)]
pub struct Place {
    door: Arc<Inside>,
    from: (Source, Option<IpAddr>),
    /// The address, when no list names it.
    unlisted: Option<IpAddr>,
    deadline: Instant,
}

impl Place {
    /// Until when the link has to be proved.
    #[must_use]
    pub const fn deadline(&self) -> Instant {
        self.deadline
    }

    /// The server `id` has proved itself here. Each proof counts anew for the time in which its address is remembered.
    pub(crate) fn proved(self, network: &str, id: &Id) {
        let Some(address) = self.unlisted else { return };
        let mut proved = lock(&self.door.proved);
        proved.retain(|_, (_, _, since)| since.elapsed() < REMEMBERED);
        let mut own: Vec<(Instant, IpAddr)> = proved.iter().filter(|(have, (_, of, _))| of == id && **have != address).map(|(have, (_, _, since))| (*since, *have)).collect();
        own.sort_unstable();
        while own.len() >= MOST_REMEMBERED {
            proved.remove(&own.remove(0).1);
        }
        proved.insert(address, (network.to_string(), *id, Instant::now()));
    }

    /// The same place until another time.
    #[cfg(test)]
    pub fn until(mut self, deadline: Instant) -> Place {
        self.deadline = deadline;
        self
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut places = lock(&self.door.places);
        if let Some(count) = places.get_mut(&self.from) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                places.remove(&self.from);
            }
        }
    }
}

impl Door {
    /// The door for the networks whose servers were asked.
    #[must_use]
    pub fn new(networks: Vec<Begun>) -> Door {
        let door = Door(Arc::default());
        networks.into_iter().for_each(|begun| door.add(begun));
        door
    }

    /// One more network, when the server gets into it.
    pub fn add(&self, begun: Begun) {
        let mut networks = lock(&self.0.networks);
        networks.retain(|have| have.network != begun.network);
        networks.push(begun);
    }

    /// Who it is as far as the address says it, and the address when no list names it.
    fn from(&self, caller: Caller) -> (Source, Option<IpAddr>) {
        let Caller::At(address) = caller else { return (Source::NotKnown, None) };
        let address = address.to_canonical();
        let networks = lock(&self.0.networks).clone();
        if let Some(id) = networks.iter().find_map(|network| (network.server_at)(address)) {
            return (Source::Server(id), None);
        }
        let address = match address {
            IpAddr::V4(_) => address,
            IpAddr::V6(address) => {
                let mut parts = address.segments();
                parts[4..].fill(0);
                IpAddr::from(parts)
            }
        };
        let proved = lock(&self.0.proved).get(&address).filter(|(_, _, since)| since.elapsed() < REMEMBERED).cloned();
        let source = match proved {
            Some((of, id, _)) if networks.iter().any(|network| network.network == of && network.members.member(&of, &id) == Member::Yes) => Source::Server(id),
            Some(_) | None => Source::Stranger(address),
        };
        (source, Some(address))
    }

    /// A place for somebody who has just connected, before anything is read from him.
    ///
    /// # Errors
    ///
    /// [`Full`]: the connection is to be closed.
    pub fn enter(&self, caller: impl Into<Caller>) -> Result<Place, Full> {
        let caller = caller.into();
        let (source, unlisted) = self.from(caller);
        let at = match (source, caller) {
            (Source::Server(_), Caller::At(address)) => Some(unlisted.unwrap_or(address.to_canonical())),
            (Source::Server(_), Caller::NotKnown) | (Source::Stranger(_) | Source::NotKnown, _) => None,
        };
        let from = (source, at);
        let mut places = lock(&self.0.places);
        let count = |wanted: &dyn Fn(&Source) -> bool| places.iter().filter(|((source, _), _)| wanted(source)).map(|(_, count)| count).sum::<usize>();
        let (own, all) = (count(&|other| *other == source), count(&|_| true));
        let full = match source {
            // Somebody behind the same router may hold all places of a server: they are no reason to refuse it at its other addresses.
            Source::Server(_) if !places.contains_key(&from) => None,
            Source::Server(_) if own >= MOST_FROM_SERVER => Some(Full::ThisAddress),
            Source::Stranger(_) if own >= MOST_FROM_STRANGER => Some(Full::ThisAddress),
            Source::Stranger(_) if count(&|other| matches!(other, Source::Stranger(_))) >= MOST_STRANGERS => Some(Full::Strangers),
            Source::NotKnown if own >= MOST_NOT_KNOWN => Some(Full::Strangers),
            _ if all >= MOST => Some(Full::All),
            Source::Server(_) | Source::Stranger(_) | Source::NotKnown => None,
        };
        if let Some(full) = full {
            return Err(full);
        }
        *places.entry(from).or_insert(0) += 1;
        Ok(Place { door: Arc::clone(&self.0), from, unlisted, deadline: Instant::now() + PROOF_TIME })
    }

    /// How many stand at the door now.
    #[must_use]
    pub fn count(&self) -> usize {
        lock(&self.0.places).values().sum()
    }
}

#[cfg(test)]
#[path = "door_test.rs"]
mod tests;
