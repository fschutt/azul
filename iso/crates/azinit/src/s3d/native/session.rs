//! Who is on a connection: `hello`, `ping` and `map_get`. What he may do is in [`super::allowed`].

use std::sync::{Arc, Mutex, MutexGuard};

use azlin_creds::{Holder, VerifiedCredential};
use azlin_known::Read;
use azlin_orders::server::{kernel, Moment};
use azlin_regbase::{ClientVersion, Exporter, Features, Place};
use azlin_wire::ids::MapMark;
use azlin_wire::limits::HELLO_BODY_MOST;
use azlin_wire::values::{Setting, Told};
use azlin_wire::verbs::{
    Caller, HasMap, Hello, HelloAnswer, HelloBody, MapBody, MapGet, MapGetAnswer,
};
use azlin_wire::verbs::{NodeLimits, NodeSays, Ping, PingAnswer};

use super::allowed::{hangs_on, Asker, HangsOn, Known, Right, Who};
use super::answer::Refused;
use super::between::{Body, ComesFrom, Link};
use super::counts::Counted;
use super::limit::in_time;
use super::reply::{read, Reply};
use super::store::Store;
use super::verbs::Inner;
use crate::s3d::map::Signed;

/// A connection that has shown a credential. A device keeps its uploads when it renews its credential, because it stays
/// the same [`Who`].
pub struct Session {
    pub known: Known,
    place: Among,
}

/// The place of a connection among those that are counted together. A renewed credential takes it over.
enum Among {
    /// The connections of one device or app.
    ItsDevice(Arc<Counted<Who>>),
    /// The connections with which people of one network have opened links. A link has no key and no device.
    ItsNetwork(Arc<Counted<ComesFrom>>),
}

/// What somebody holds beside his credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// The key of a device or of an app.
    AKey,
    /// Nothing: as many people have the credential of a link as have the link.
    Nothing,
}

impl Holds {
    fn of(credential: &VerifiedCredential) -> Holds {
        match credential.holder() {
            Holder::Key(_) => Holds::AKey,
            Holder::WhoeverHasIt => Holds::Nothing,
        }
    }
}

/// What the node remembers of one connection.
pub struct Guest {
    link: Link,
    /// Whoever holds it says `hello`.
    says_hello: tokio::sync::Mutex<()>,
    /// When the connection began. A yes of the operator to a new firewall counts only over one that began after the change.
    began: Read<Moment>,
    /// The version of the program at the other end, as it said it in `hello`.
    client: Mutex<Option<ClientVersion>>,
    session: Mutex<Option<Arc<Session>>>,
}

impl Guest {
    #[must_use]
    pub fn new(link: Link) -> Guest {
        Guest {
            link,
            says_hello: tokio::sync::Mutex::new(()),
            began: kernel::now(),
            client: Mutex::new(None),
            session: Mutex::new(None),
        }
    }

    /// The version of the program at the other end. `None`: it has not said `hello`.
    #[must_use]
    pub fn client(&self) -> Option<ClientVersion> {
        *held(&self.client)
    }

    /// What only the two ends of this connection know. A proof that is made for it holds nowhere else.
    #[must_use]
    pub const fn exporter(&self) -> Exporter {
        Exporter::from_bytes(self.link.exporter)
    }

    #[must_use]
    pub const fn began(&self) -> Read<Moment> {
        self.began
    }

    /// The network that the connection comes from.
    #[must_use]
    pub const fn comes_from(&self) -> ComesFrom {
        self.link.from
    }

    /// `None`: nobody has shown a credential yet.
    #[must_use]
    pub fn session(&self) -> Option<Arc<Session>> {
        held(&self.session).clone()
    }
}

/// The value is replaced as a whole, so it still holds when somebody panicked beside it.
fn held<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|broken| broken.into_inner())
}

impl<S: Store> Inner<S> {
    pub(super) async fn hello(
        &self,
        guest: &Guest,
        ask: Hello,
        body: &mut impl Body,
    ) -> Result<Reply<S>, Refused> {
        // To check a credential takes a processor a few milliseconds, and everybody waits in one line for that. So a connection has one place in it:
        // a client that said `hello` a hundred times at once would keep the others out.
        let one = guest.says_hello.try_lock();
        let _one = one.map_err(|_| Refused::SecondCaller)?;
        let smallest = self.rules.smallest;
        if ask.client < smallest {
            return Err(Refused::TooOld { smallest });
        }
        let map = mark(self.free.map())?;
        let stand = match ask.caller {
            Caller::Known => {
                let shown: HelloBody = read(body, HELLO_BODY_MOST).await?;
                // the look into the control database is several questions, and each may take 20 seconds by itself
                let judged = self.judge.check(&self.free, &guest.link, shown);
                let credential = in_time(self.rules.answer, Refused::TooFew, judged).await?;
                self.known_from_now(guest, &credential)?;
                self.stand(&credential).await?
            }
            // whoever has shown a credential does not become a stranger again
            Caller::Stranger if guest.session().is_some() => return Err(Refused::SecondCaller),
            Caller::Stranger => Setting::Unset,
        };
        *held(&guest.client) = Some(ask.client);
        Reply::header(HelloAnswer {
            // this node has none beyond the protocol itself
            features: Features::empty(),
            limits: NodeLimits::of_the_contract(),
            map,
            load: self.free.load(),
            smallest,
            stand,
        })
    }

    /// How far this server has read the team log of the caller. Whoever opens a link does not hear it: he is nobody of
    /// the account.
    async fn stand(&self, credential: &VerifiedCredential) -> Result<Setting<Place>, Refused> {
        if Holds::of(credential) == Holds::Nothing {
            return Ok(Setting::Unset);
        }
        let known = Known::of(credential);
        let read = self.free.stand(&known);
        let read = in_time(self.rules.answer, Refused::TooFew, async { Ok(read.await) }).await?;
        match read {
            Read::Known(place) => Ok(Setting::Is(place)),
            // the log begins with the entry that this very connection may be about to bring
            Read::NotThere => Ok(Setting::Unset),
            // "I have read nothing" would send the device to another server without a reason
            Read::NotKnown(_) => Err(Refused::NotReadable),
        }
    }

    /// The connection belongs to this credential. A device that renews its credential says `hello` again; what
    /// is under way goes on.
    fn known_from_now(
        &self,
        guest: &Guest,
        credential: &VerifiedCredential,
    ) -> Result<(), Refused> {
        let known = Known::of(credential);
        let holds = Holds::of(credential);
        let mut session = held(&guest.session);
        let place = match session.as_ref() {
            Some(before) if before.known.who == known.who => match (&before.place, holds) {
                (Among::ItsDevice(place), Holds::AKey) => Among::ItsDevice(Arc::clone(place)),
                (Among::ItsNetwork(place), Holds::Nothing) => Among::ItsNetwork(Arc::clone(place)),
                // It came with a link and goes on as an app, or the other way round. An app would then have a
                // connection that nobody counts as its own.
                (Among::ItsNetwork(_), Holds::AKey) | (Among::ItsDevice(_), Holds::Nothing) => {
                    return Err(Refused::SecondCaller);
                }
            },
            Some(_) => return Err(Refused::SecondCaller),
            None => match holds {
                Holds::AKey => {
                    let place = self.devices.one_more(&known.who).ok_or(Refused::Busy)?;
                    Among::ItsDevice(Arc::new(place))
                }
                Holds::Nothing => {
                    let place = self.visitors.one_more(&guest.link.from);
                    Among::ItsNetwork(Arc::new(place.ok_or(Refused::Busy)?))
                }
            },
        };
        *session = Some(Arc::new(Session { known, place }));
        Ok(())
    }

    /// Says that the node is there, and the time as the metadata group signs it. A stranger gets no time: a signature for
    /// each of his questions would cost the group more than the question costs him.
    pub(super) async fn ping(&self, guest: &Guest, ask: Ping) -> Result<Reply<S>, Refused> {
        let time = match self.caller(guest) {
            Ok(_) => Told::from(self.free.time(ask.nonce).await),
            Err(_) => Told::NotThere,
        };
        Reply::header(PingAnswer {
            load: self.free.load(),
            says: NodeSays::Alive,
            time,
        })
    }

    /// The signed map, with all servers in it. A stranger and somebody with a link get the short list of the servers that
    /// they can ask, and nobody finds out from a link how a company has set up its storage.
    ///
    /// Whoever was taken out gets the map until his credential ends, an hour later at most. He has had it before, and it says nothing about a
    /// customer.
    pub(super) fn map_get(&self, guest: &Guest, ask: MapGet) -> Result<Reply<S>, Refused> {
        let (signed, body) = match guest.session() {
            Some(session) => {
                self.not_expired(&session)?;
                match session.place {
                    Among::ItsDevice(_) => (self.free.map(), MapBody::Map),
                    Among::ItsNetwork(_) => (self.free.seeds(), MapBody::Seeds),
                }
            }
            None => (self.free.seeds(), MapBody::Seeds),
        };
        let signed = there(signed)?;
        let map = signed.mark;
        if ask.has == (HasMap::Map { map }) {
            let body = MapBody::Same;
            return Reply::header(MapGetAnswer { map, body });
        }
        Reply::bytes(MapGetAnswer { map, body }, signed.bytes.clone())
    }

    /// The one whose credential this connection has shown.
    fn caller(&self, guest: &Guest) -> Result<Arc<Session>, Refused> {
        let session = guest.session().ok_or(Refused::Stranger)?;
        self.not_expired(&session)?;
        Ok(session)
    }

    /// Who asks a question that needs this right. For a right that hangs on something else than a credential, somebody
    /// whose credential ran out is a stranger: he comes with the address of a file request, or for a new credential.
    pub(super) fn asker(&self, guest: &Guest, right: Right) -> Result<Asker, Refused> {
        let session = match (hangs_on(right), self.caller(guest)) {
            (_, Ok(session)) => session,
            (HangsOn::TheCredential, Err(refused)) => return Err(refused),
            (HangsOn::SomethingElse, Err(_)) => return Ok(Asker::Stranger),
        };
        Ok(Asker::Known(Box::new(session.known.clone())))
    }

    fn not_expired(&self, session: &Session) -> Result<(), Refused> {
        if self.free.now() < session.known.until {
            Ok(())
        } else {
            Err(Refused::Expired)
        }
    }
}

/// The map that somebody asked for. Without one there is no storage to speak of yet.
fn there(signed: Read<Arc<Signed>>) -> Result<Arc<Signed>, Refused> {
    match signed {
        Read::Known(signed) => Ok(signed),
        Read::NotThere | Read::NotKnown(_) => Err(Refused::NoMap),
    }
}

/// Which map this node goes by.
///
/// # Errors
/// It has none.
pub fn mark(signed: Read<Arc<Signed>>) -> Result<MapMark, Refused> {
    Ok(there(signed)?.mark)
}

#[cfg(test)]
#[path = "session_test.rs"]
mod tests;
