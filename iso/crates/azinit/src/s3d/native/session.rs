//! Who is on a connection: `hello`, `ping` and `map_get`. What he may do is in [`super::allowed`].

use std::sync::{Arc, Mutex, MutexGuard};

use azlin_creds::{Holder, VerifiedCredential};
use azlin_known::Read;
use azlin_regbase::{AccountId, Challenge, DeviceId, Exporter, Features, MemberId};
use azlin_wire::ids::MapEpoch;
use azlin_wire::values::NodeTime;
use azlin_wire::verbs::{
    Caller, HasMap, Hello, HelloAnswer, HelloBody, MapBody, MapGet, MapGetAnswer,
};
use azlin_wire::verbs::{NodeLimits, NodeSays, PingAnswer};
use azlin_wire::{head::Header, limits::HELLO_BODY_MOST};

use super::allowed::{hangs_on, Asker, HangsOn, Known, Reach, Right};
use super::answer::Refused;
use super::between::{Body, Link};
use super::counts::Counted;
use super::limit::in_time;
use super::reply::{whole, Reply};
use super::store::Store;
use super::verbs::Inner;
use crate::s3d::map::Signed;

/// Who shows a credential. A device keeps its uploads when it renews its credential, because it stays the
/// same one here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Who {
    pub account: AccountId,
    pub member: MemberId,
    /// `None` for an app.
    pub device: Option<DeviceId>,
}

impl Who {
    fn of(credential: &VerifiedCredential) -> Who {
        Who {
            account: credential.account(),
            member: credential.member(),
            device: credential.device(),
        }
    }
}

/// A connection that has shown a credential.
pub struct Session {
    pub who: Who,
    credential: VerifiedCredential,
    /// Its place among the connections of the device. A renewed credential takes it over. `None`: a link, which
    /// as many people open at the same time as have it.
    place: Option<Arc<Counted<Who>>>,
}

/// What the node remembers of one connection.
pub struct Guest {
    link: Link,
    /// A device that renews its credential with its key signs this. No other connection has it.
    challenge: Challenge,
    session: Mutex<Option<Arc<Session>>>,
}

impl Guest {
    #[must_use]
    pub fn new(link: Link) -> Guest {
        let mut challenge = [0; 16];
        azlin_proto::random_bytes(&mut challenge);
        Guest {
            link,
            challenge: Challenge::from_bytes(challenge),
            session: Mutex::new(None),
        }
    }

    /// What only the two ends of this connection know. A proof that is made for it holds nowhere else.
    #[must_use]
    pub const fn exporter(&self) -> Exporter {
        Exporter::from_bytes(self.link.exporter)
    }

    /// `None`: nobody has shown a credential yet.
    #[must_use]
    pub fn session(&self) -> Option<Arc<Session>> {
        self.held().clone()
    }

    /// The value is replaced as a whole, so it still holds when somebody panicked beside it.
    fn held(&self) -> MutexGuard<'_, Option<Arc<Session>>> {
        self.session
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }
}

impl<S: Store> Inner<S> {
    pub(super) async fn hello(
        &self,
        guest: &Guest,
        ask: Hello,
        body: &mut impl Body,
    ) -> Result<Reply<S>, Refused> {
        let smallest = self.rules.smallest;
        if ask.client < smallest {
            return Err(Refused::TooOld { smallest });
        }
        let map = epoch(self.free.map())?;
        match ask.caller {
            Caller::Known => {
                let body = whole(body, HELLO_BODY_MOST).await?;
                let shown = HelloBody::decode(&body)?;
                // the look into the control database is several questions, and each may take 20 seconds by itself
                let judged = self.judge.check(&self.free, &guest.link, shown);
                let credential = in_time(self.rules.answer, Refused::TooFew, judged).await?;
                self.known_from_now(guest, credential)?;
            }
            // whoever has shown a credential does not become a stranger again
            Caller::Stranger if guest.session().is_some() => return Err(Refused::SecondCaller),
            Caller::Stranger => {}
        }
        let now = self.free.now().as_secs();
        Reply::header(HelloAnswer {
            // this node has none beyond the protocol itself
            features: Features::empty(),
            limits: NodeLimits::of_the_contract(),
            map,
            time: NodeTime::new(now).ok_or(Refused::NotReadable)?,
            load: self.free.load(),
            smallest,
            challenge: guest.challenge,
        })
    }

    /// The connection belongs to this credential. A device that renews its credential says `hello` again; what
    /// is under way goes on.
    fn known_from_now(&self, guest: &Guest, credential: VerifiedCredential) -> Result<(), Refused> {
        let who = Who::of(&credential);
        let mut session = guest.held();
        let place = match (session.as_ref(), credential.holder()) {
            (Some(before), holder) if before.who == who => match (&before.place, holder) {
                (Some(place), Holder::Key(_)) => Some(Arc::clone(place)),
                (None, Holder::WhoeverHasIt) => None,
                // It came with a link and goes on as an app, or the other way round. An app would then have a
                // connection that nobody counts.
                (None, Holder::Key(_)) | (Some(_), Holder::WhoeverHasIt) => {
                    return Err(Refused::SecondCaller);
                }
            },
            (Some(_), _) => return Err(Refused::SecondCaller),
            (None, Holder::Key(_)) => {
                let place = self.devices.one_more(&who).ok_or(Refused::Busy)?;
                Some(Arc::new(place))
            }
            (None, Holder::WhoeverHasIt) => None,
        };
        *session = Some(Arc::new(Session {
            who,
            credential,
            place,
        }));
        Ok(())
    }

    pub(super) fn ping(&self) -> Result<Reply<S>, Refused> {
        Reply::header(PingAnswer {
            load: self.free.load(),
            says: NodeSays::Alive,
        })
    }

    pub(super) fn map_get(&self, guest: &Guest, ask: MapGet) -> Result<Reply<S>, Refused> {
        let (signed, body) = match guest.session() {
            Some(session) => {
                self.not_expired(&session)?;
                (self.free.map(), MapBody::Map)
            }
            None => (self.free.seeds(), MapBody::Seeds),
        };
        let signed = there(signed)?;
        let epoch = number(&signed)?;
        if ask.has == (HasMap::Epoch { epoch }) {
            return Reply::header(MapGetAnswer {
                epoch,
                body: MapBody::Same,
            });
        }
        Reply::bytes(MapGetAnswer { epoch, body }, signed.bytes.clone())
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
        let credential = &session.credential;
        Ok(Asker::Known(Known {
            who: session.who,
            reach: match credential.scopes() {
                Some(scopes) => Reach::Only(scopes.clone()),
                None => Reach::AllOfThePerson,
            },
            until: credential.expires_at(),
        }))
    }

    fn not_expired(&self, session: &Session) -> Result<(), Refused> {
        if self.free.now() < session.credential.expires_at() {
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

fn number(signed: &Signed) -> Result<MapEpoch, Refused> {
    // maps are numbered from 1
    MapEpoch::new(signed.epoch).ok_or(Refused::NoMap)
}

/// The number of the map that this node goes by.
///
/// # Errors
/// It has none.
pub fn epoch(signed: Read<Arc<Signed>>) -> Result<MapEpoch, Refused> {
    number(&*there(signed)?)
}

#[cfg(test)]
#[path = "session_test.rs"]
mod tests;
