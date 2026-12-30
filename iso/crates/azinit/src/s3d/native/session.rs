//! Who is on a connection, and what he may do: `hello`, and the questions that come before every verb about a
//! space.

use std::sync::{Arc, Mutex, MutexGuard};

use azlin_creds::{AppPerms, Holder, ScopedOp, VerifiedCredential};
use azlin_known::Read;
use azlin_regbase::{AccountId, Challenge, DeviceId, Features, MemberId, SpaceId};
use azlin_wire::ids::MapEpoch;
use azlin_wire::values::NodeTime;
use azlin_wire::verbs::{
    Caller, HasMap, Hello, HelloAnswer, HelloBody, MapBody, MapGet, MapGetAnswer,
};
use azlin_wire::verbs::{NodeLimits, NodeSays, PingAnswer};
use azlin_wire::{head::Header, limits::HELLO_BODY_MOST};

use super::account::Account;
use super::answer::Refused;
use super::between::{Body, Link};
use super::counts::Counted;
use super::limit::in_time;
use super::names::Bucket;
use super::reply::{whole, Reply};
use super::store::{Moves, Standing, Store, TooFast};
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

/// What a verb needs of a space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Read,
    Write,
}

/// A question about a space whose caller may ask it.
pub struct Entered<S: Store> {
    pub who: Who,
    pub bucket: Bucket,
    pub account: Account,
    /// The question counts until its answer is sent.
    pub seat: S::Seat,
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
        let map = epoch(self.store.map())?;
        match ask.caller {
            Caller::Known => {
                let body = whole(body, HELLO_BODY_MOST).await?;
                let shown = HelloBody::decode(&body)?;
                // the look into the control database is several questions, and each may take 20 seconds by itself
                let judged = self.judge.check(&self.store, &guest.link, shown);
                let credential = in_time(self.rules.answer, Refused::TooFew, judged).await?;
                self.known_from_now(guest, credential)?;
            }
            // whoever has shown a credential does not become a stranger again
            Caller::Stranger if guest.session().is_some() => return Err(Refused::SecondCaller),
            Caller::Stranger => {}
        }
        let now = self.store.now().as_secs();
        Reply::header(HelloAnswer {
            // this node has none beyond the protocol itself
            features: Features::empty(),
            limits: NodeLimits::of_the_contract(),
            map,
            time: NodeTime::new(now).ok_or(Refused::NotReadable)?,
            load: self.store.load(),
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
            load: self.store.load(),
            says: NodeSays::Alive,
        })
    }

    pub(super) fn map_get(&self, guest: &Guest, ask: MapGet) -> Result<Reply<S>, Refused> {
        let (signed, body) = match guest.session() {
            Some(session) => {
                self.not_expired(&session)?;
                (self.store.map(), MapBody::Map)
            }
            None => (self.store.seeds(), MapBody::Seeds),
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

    /// The caller of a question that is about no space.
    pub(super) fn caller(&self, guest: &Guest) -> Result<Arc<Session>, Refused> {
        let session = guest.session().ok_or(Refused::Stranger)?;
        self.not_expired(&session)?;
        Ok(session)
    }

    /// Whether the caller may do this in this space, now. Every verb that names a space begins here.
    ///
    /// The bucket is made of the account in the credential. So the id of another account's space leads to a
    /// place in the caller's own bucket, where nothing is, even if a credential named it.
    pub(super) fn enter(
        &self,
        guest: &Guest,
        space: &SpaceId,
        need: Need,
        moves: Moves,
    ) -> Result<Entered<S>, Refused> {
        let session = self.caller(guest)?;
        let need_perms = match need {
            Need::Read => AppPerms::READ,
            Need::Write => AppPerms::WRITE,
        };
        let op = ScopedOp::App {
            space: *space,
            need: need_perms,
        };
        // Only an app has a scope on a space. A device's credential has no scopes: who it is stands in it, and what
        // it may do in the registry. The scope of a link or a file request names the link or the request, and not
        // what is behind it. This node has neither the registry nor the links yet, so it refuses them all.
        let scopes = session.credential.scopes();
        if !scopes.is_some_and(|scopes| scopes.allows(&op)) {
            return Err(Refused::OutOfScope);
        }
        match (self.store.standing(), need) {
            (Standing::Works, _) | (Standing::Draining | Standing::RowsTooOld, Need::Read) => {}
            (Standing::Left, _) | (Standing::Draining, Need::Write) => return Err(Refused::Busy),
            (Standing::RowsTooOld, Need::Write) => return Err(Refused::NotNow),
        }
        let bucket = Bucket::of(&session.who.account);
        let account = match self.store.account(&bucket) {
            Read::Known(account) => account,
            // this node has no row for it, for example because the account is on another cluster now. That it was closed
            // is said only by its row
            Read::NotThere => return Err(Refused::Busy),
            Read::NotKnown(_) => return Err(Refused::NotReadable),
        };
        let seat = self.store.enter(&bucket, moves);
        let seat = seat.map_err(|TooFast { seconds }| Refused::TooFast { seconds })?;
        Ok(Entered {
            who: session.who,
            bucket,
            account,
            seat,
        })
    }

    fn not_expired(&self, session: &Session) -> Result<(), Refused> {
        if self.store.now() < session.credential.expires_at() {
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
