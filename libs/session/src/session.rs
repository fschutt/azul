//! The credential that counts now, and the questions for the next one.

use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azlin_creds::{RefreshAnswerWire, RefreshFrom, RefreshRequest};
use azlin_keys::{Entropy, Span, UnixTime};
use azlin_regbase::{Beside, ClientVersion, Exporter, Place, ProofPurpose};

use crate::{
    answer::{Answered, NotTaken, Refused, Said, Saved},
    keep::{Keep, KeepFault, NotAlone, Stored},
    record::{copy_of, Asked, Grant, Next, Record},
    who::{Me, NotSigned, Proves, Signs, Who},
};

/// How long after a question with a token was lost no server can still be working on it. A server gives
/// a question 20 seconds, and the clocks of two machines do not run alike, so this is three times that.
pub const GONE: Span = Span::secs(60);

/// A moment by the clock of this device. That clock may be wrong by hours, so it is never compared
/// with a time that a server wrote: only two moments of this device are compared with each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalTime(UnixTime);

impl LocalTime {
    /// The seconds since 1970, as this device counts them.
    #[must_use]
    pub const fn from_secs(secs: u64) -> LocalTime {
        LocalTime(UnixTime::from_secs(secs))
    }

    /// The same seconds.
    #[must_use]
    pub const fn as_secs(&self) -> u64 {
        self.0.as_secs()
    }

    fn since(self, earlier: LocalTime) -> Passed {
        self.0
            .elapsed_since(earlier.0)
            .map_or(Passed::ClockWentBack, Passed::Time)
    }

    fn and(self, more: Span) -> LocalTime {
        LocalTime::from_secs(self.as_secs().saturating_add(more.as_secs()))
    }
}

/// The time between two moments of a clock that somebody can set.
enum Passed {
    Time(Span),
    ClockWentBack,
}

/// The session of one device. A clone of it is the same session.
///
/// It waits for nobody: a call that cannot go on says so.
pub struct Session<K: Keep>(Arc<Inner<K>>);

impl<K: Keep> Clone for Session<K> {
    fn clone(&self) -> Session<K> {
        Session(Arc::clone(&self.0))
    }
}

struct Inner<K: Keep> {
    me: Me,
    keep: K,
    /// Never held while the place for the record works, because a disk can take long.
    held: Mutex<Held>,
}

struct Held {
    has: Has,
    asks: Asks,
}

enum Has {
    Nothing,
    Grant(Grant),
}

/// Whether a part of this program asks now.
enum Asks {
    Nobody,
    One,
}

enum Found {
    Nothing,
    Record(Record),
}

/// Whether the place for the record belongs to this program now.
enum Room<A> {
    Alone(A),
    /// It does not work. Only somebody with a key goes on then, and what he gets is not written down.
    Broken(KeepFault),
}

/// What a device shows on a new connection.
#[derive(Clone, PartialEq, Eq)]
#[must_use]
pub enum Show {
    /// This credential.
    This(Arc<[u8]>),
    /// This credential, and it is time to ask for the next one. There is no hurry: half of its life is
    /// left, so a device survives some hours in which no server gives a new one.
    ThisAndRenew(Arc<[u8]>),
    /// None: ask for one first.
    RenewFirst,
}

impl fmt::Debug for Show {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Show::This(_) => "This(..)",
            Show::ThisAndRenew(_) => "ThisAndRenew(..)",
            Show::RenewFirst => "RenewFirst",
        })
    }
}

/// No question goes out now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotNow {
    /// It is not needed any more: another program of this device got a new credential meanwhile. Look
    /// at [`Session::show`] again.
    #[error("another program of this device has renewed the sign-in")]
    Renewed,
    /// Another part of this program, or another program of this device, asks now.
    #[error("a question for a new sign-in is on its way")]
    OnItsWay,
    /// The answer to the last question was lost, and a server may still be working on it. Ask at this
    /// moment.
    #[error("the last question may still be on its way")]
    Until(LocalTime),
    /// There is no token, so only a person helps, by signing in.
    #[error("this device is not signed in")]
    SignInFirst,
    /// The place for the record does not work. Only somebody with a token hears this.
    #[error(transparent)]
    Keep(#[from] KeepFault),
}

/// When the same question may go out once more after its answer was lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum AskAgain {
    /// At once. A device with a key signs it for the new connection.
    Now,
    /// At this moment.
    At(LocalTime),
}

impl<K: Keep> Session<K> {
    /// The session as the last program of this device left it.
    ///
    /// # Errors
    ///
    /// Only for a device with a token. [`KeepFault::NotRead`]: the place does not answer.
    /// [`KeepFault::Damaged`]: its record cannot be read. A device with a key has no credential then,
    /// and asks for one.
    pub fn open(me: Me, keep: K) -> Result<Session<K>, KeepFault> {
        let has = match find(&me, &keep)? {
            Found::Nothing => Has::Nothing,
            Found::Record(record) => Has::Grant(record.grant),
        };
        Ok(Session(Arc::new(Inner::new(me, keep, has))))
    }

    /// The session of a device that has just been let in, and what the first answer of the server means.
    ///
    /// # Errors
    ///
    /// As [`Sent::answered`].
    pub fn first(
        me: Me,
        keep: K,
        answer: RefreshAnswerWire,
        now: LocalTime,
    ) -> Result<(Session<K>, Answered), NotTaken> {
        let inner = Inner::new(me, keep, Has::Nothing);
        let room = match inner.keep.alone() {
            Ok(alone) => Room::Alone(alone),
            Err(NotAlone::Taken) => Room::Broken(KeepFault::NotWritten),
            Err(NotAlone::Fault(fault)) => Room::Broken(fault),
        };
        let answered = inner.take(&room, answer, now)?;
        drop(room);
        Ok((Session(Arc::new(inner)), answered))
    }

    /// Who asks.
    #[must_use]
    pub fn me(&self) -> &Me {
        &self.0.me
    }

    /// What the device shows on a new connection.
    ///
    /// How old a credential is counts from the moment at which it came, by the clock of this device. So
    /// a clock that is wrong by a day changes nothing. One that was set back since then says nothing
    /// about the age, and the device asks for a new one.
    pub fn show(&self, now: LocalTime) -> Show {
        let held = self.0.held();
        let Has::Grant(grant) = &held.has else {
            return Show::RenewFirst;
        };
        let credential = Arc::clone(&grant.credential);
        match now.since(grant.came) {
            Passed::Time(age) if age >= grant.life => Show::RenewFirst,
            Passed::Time(age) if age.as_secs() < grant.life.as_secs() / 2 => Show::This(credential),
            Passed::Time(_) | Passed::ClockWentBack => Show::ThisAndRenew(credential),
        }
    }

    /// The last entry of the team log that the servers had when they gave out this credential. A server
    /// that has not read as far is not good for this device: see [`reach`](crate::reach()).
    #[must_use]
    pub fn place(&self) -> Said<Place> {
        self.0.place()
    }

    /// Begins to ask for a new credential. Call it when [`Session::show`] says so, or when a server does
    /// not take the credential any more. As long as the [`Turn`] is there, or the [`Sent`] that comes out of
    /// it, nobody else on this device asks.
    ///
    /// # Errors
    ///
    /// [`NotNow`]: nothing may be sent.
    pub fn begin(&self, now: LocalTime) -> Result<Turn<K>, NotNow> {
        let inner = &self.0;
        let asking = Asking::of(inner)?;
        let proves = inner.me.who.proves();
        let room = match (inner.keep.alone(), proves) {
            (Ok(alone), _) => Room::Alone(alone),
            (Err(NotAlone::Taken), _) => return Err(NotNow::OnItsWay),
            (Err(NotAlone::Fault(fault)), Proves::WithKey) => Room::Broken(fault),
            (Err(NotAlone::Fault(fault)), Proves::WithToken) => return Err(fault.into()),
        };
        // Another program may have asked since this one looked.
        let asked = inner.catch_up(find(&inner.me, &inner.keep)?)?;
        match proves {
            Proves::WithKey => {}
            Proves::WithToken => inner.may_show_token(&room, asked, now)?,
        }
        Ok(Turn { room, asking })
    }
}

impl<K: Keep> Inner<K> {
    fn new(me: Me, keep: K, has: Has) -> Inner<K> {
        let held = Mutex::new(Held {
            has,
            asks: Asks::Nobody,
        });
        Inner { me, keep, held }
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn place(&self) -> Said<Place> {
        match &self.held().has {
            Has::Grant(grant) => Said::This(grant.place),
            Has::Nothing => Said::Nothing,
        }
    }

    /// Whether the token can go out now without being taken for one that a thief shows.
    fn may_show_token(
        &self,
        room: &Room<K::Alone>,
        asked: Asked,
        now: LocalTime,
    ) -> Result<(), NotNow> {
        match &self.held().has {
            Has::Grant(_) => {}
            Has::Nothing => return Err(NotNow::SignInFirst),
        }
        let at = match asked {
            Asked::No => return Ok(()),
            Asked::At(at) => at,
        };
        match now.since(at) {
            Passed::Time(age) if age >= GONE => Ok(()),
            Passed::Time(_) => Err(NotNow::Until(at.and(GONE))),
            // Nobody knows how long ago it was, so the wait begins anew.
            Passed::ClockWentBack => {
                self.write(room, Asked::At(now))?;
                Err(NotNow::Until(now.and(GONE)))
            }
        }
    }

    /// Takes over what another program of this device has written, when it is newer than what this one
    /// has. Otherwise it returns whether a question is on its way.
    ///
    /// An older one stays where it is. It can come from a backup, and its token is spent.
    fn catch_up(&self, found: Found) -> Result<Asked, NotNow> {
        let Found::Record(record) = found else {
            return Ok(Asked::No);
        };
        let mut held = self.held();
        let is_same = match &held.has {
            Has::Nothing => false,
            Has::Grant(mine) if record.grant.issued < mine.issued => return Ok(Asked::No),
            Has::Grant(mine) => record.grant.credential == mine.credential,
        };
        if is_same {
            return Ok(record.asked);
        }
        held.has = Has::Grant(record.grant);
        Err(NotNow::Renewed)
    }

    /// Writes down what this program has, and whether a question is on its way.
    fn write(&self, room: &Room<K::Alone>, asked: Asked) -> Result<(), KeepFault> {
        let record = match &self.held().has {
            Has::Grant(grant) => grant.to_bytes(asked)?,
            Has::Nothing => return Ok(()),
        };
        self.put(room, &record)
    }

    fn put(&self, room: &Room<K::Alone>, record: &[u8]) -> Result<(), KeepFault> {
        match room {
            Room::Alone(alone) => self.keep.write(alone, record),
            Room::Broken(fault) => Err(*fault),
        }
    }

    /// Takes the answer of a server. A new credential is written down before anybody can use it.
    fn take(
        &self,
        room: &Room<K::Alone>,
        answer: RefreshAnswerWire,
        now: LocalTime,
    ) -> Result<Answered, NotTaken> {
        if let Some(word) = answer.reason {
            let refused = Refused::of(word, answer.hold_until, answer.min_client);
            return Ok(Answered::Refused(refused));
        }
        let (grant, notices) = Grant::of(answer, now, &self.me)?;
        if let Said::This(known) = self.place() {
            match grant.place.beside(&known) {
                Beside::OtherHash => return Err(NotTaken::OtherHistory),
                Beside::Same
                | Beside::After
                | Beside::LaterRestore
                | Beside::Before
                | Beside::EarlierRestore => {}
            }
        }
        let written = grant
            .to_bytes(Asked::No)
            .and_then(|record| self.put(room, &record));
        let saved = match (written, &grant.next) {
            (Ok(()), _) => Saved::Yes,
            (Err(fault), Next::Key) => Saved::No(fault),
            (Err(fault), Next::Token { .. }) => return Err(NotTaken::NotKept(fault)),
        };
        self.held().has = Has::Grant(grant);
        Ok(Answered::Renewed { notices, saved })
    }
}

/// The record in the place. Somebody with a key does without it when it cannot be read.
fn find<K: Keep>(me: &Me, keep: &K) -> Result<Found, KeepFault> {
    let read = match keep.read() {
        Ok(Stored::Nothing) => return Ok(Found::Nothing),
        Ok(Stored::Record(bytes)) => Record::read(&bytes, me),
        Err(fault) => Err(fault),
    };
    match (read, me.who.proves()) {
        (Ok(record), _) => Ok(Found::Record(record)),
        (Err(_), Proves::WithKey) => Ok(Found::Nothing),
        (Err(fault), Proves::WithToken) => Err(fault),
    }
}

/// While it is there, no other part of this program asks.
struct Asking<K: Keep>(Arc<Inner<K>>);

impl<K: Keep> Asking<K> {
    fn of(inner: &Arc<Inner<K>>) -> Result<Asking<K>, NotNow> {
        let mut held = inner.held();
        match held.asks {
            Asks::One => Err(NotNow::OnItsWay),
            Asks::Nobody => {
                held.asks = Asks::One;
                Ok(Asking(Arc::clone(inner)))
            }
        }
    }
}

impl<K: Keep> Drop for Asking<K> {
    fn drop(&mut self) {
        self.0.held().asks = Asks::Nobody;
    }
}

/// This program may ask, and no question is on its way. Dropping it is no loss.
#[must_use = "as long as this is there, nobody else on this device can ask"]
pub struct Turn<K: Keep> {
    // The order counts: the place is free for other programs before this program begins a new turn.
    room: Room<K::Alone>,
    asking: Asking<K>,
}

impl<K: Keep> Turn<K> {
    /// The question, for the connection that has this exporter. Take the exporter from the connection
    /// itself, never from something that the server said.
    ///
    /// With a token the record says from here on that a question is on its way. A program that is
    /// started again after a crash reads that and waits, as this one would have.
    ///
    /// # Errors
    ///
    /// [`NoQuestion`]: nothing may be sent.
    pub fn question(
        self,
        exporter: &Exporter,
        client: ClientVersion,
        signs: Signs<'_>,
        random: &mut dyn Entropy,
        now: LocalTime,
    ) -> Result<(RefreshRequest, Sent<K>), NoQuestion> {
        let inner = &self.asking.0;
        let me = &inner.me;
        let from = match me.who {
            Who::Device { device, key } => {
                let to = ProofPurpose::Refresh;
                let proof = me.asks(to, device.as_bytes(), &key, exporter, signs, random)?;
                RefreshFrom::Device { device, proof }
            }
            Who::App { member, key } => {
                let to = ProofPurpose::AppRefresh;
                let proof = me.asks(to, member.as_bytes(), &key, exporter, signs, random)?;
                RefreshFrom::App { member, proof }
            }
            Who::Recovering { member, way, key } => {
                let to = ProofPurpose::Recovery;
                let proof = me.asks(to, member.as_bytes(), &key, exporter, signs, random)?;
                RefreshFrom::Recovering {
                    member,
                    way,
                    signatures: proof.signature,
                }
            }
            Who::WithoutKey { device } => {
                let token = match &inner.held().has {
                    Has::Grant(Grant {
                        next: Next::Token { token, .. },
                        ..
                    }) => copy_of(token),
                    Has::Grant(_) | Has::Nothing => return Err(NoQuestion::NoToken),
                };
                inner.write(&self.room, Asked::At(now))?;
                RefreshFrom::WithoutKey { device, token }
            }
        };
        let request = RefreshRequest {
            account: me.account,
            from,
            client,
        };
        Ok((request, Sent(self)))
    }
}

/// There is no question. Nothing was sent, and the next one can be made at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoQuestion {
    /// There is no signature.
    #[error(transparent)]
    NotSigned(#[from] NotSigned),
    /// There is no token.
    #[error("this device is not signed in")]
    NoToken,
    /// It could not be written down that the token is on its way.
    #[error(transparent)]
    Keep(#[from] KeepFault),
}

/// One question that goes to one server. It ends with one of its three functions, by what came of it. To
/// drop it is the same as [`Sent::lost`] at the moment of the question.
#[must_use = "say what came of the question"]
pub struct Sent<K: Keep>(Turn<K>);

impl<K: Keep> Sent<K> {
    /// The server has answered. A new credential is written down before anybody can use it.
    ///
    /// # Errors
    ///
    /// [`NotTaken`]: the device goes on with what it had. With a token the next question has to wait,
    /// as after a lost answer.
    pub fn answered(self, answer: RefreshAnswerWire, now: LocalTime) -> Result<Answered, NotTaken> {
        let answered = self.0.asking.0.take(&self.0.room, answer, now)?;
        match &answered {
            Answered::Renewed { .. } => {}
            Answered::Refused(_) => drop(self.nothing_done()),
        }
        Ok(answered)
    }

    /// The question did not go out, or the server says that it has done nothing: it is behind, too
    /// busy, or no leader is there. The turn goes on, so the next server can be asked at once.
    pub fn nothing_done(self) -> Turn<K> {
        // drop: a mark that stays costs the next question a minute
        drop(self.mark(Asked::No));
        self.0
    }

    /// The question went out, and nobody knows what became of it. `now` is the moment at which the program
    /// gave up: a laptop that was closed with a question on its way can send it an hour later, when it
    /// is opened again.
    pub fn lost(self, now: LocalTime) -> AskAgain {
        match self.0.asking.0.me.who.proves() {
            Proves::WithKey => AskAgain::Now,
            Proves::WithToken => {
                // drop: the mark from the moment of the question is still there
                drop(self.mark(Asked::At(now)));
                AskAgain::At(now.and(GONE))
            }
        }
    }

    /// Writes down whether the token is on its way. With a key nobody needs to know that.
    fn mark(&self, asked: Asked) -> Result<(), KeepFault> {
        let inner = &self.0.asking.0;
        match inner.me.who.proves() {
            Proves::WithKey => Ok(()),
            Proves::WithToken => inner.write(&self.0.room, asked),
        }
    }
}

#[cfg(test)]
#[path = "session_test.rs"]
mod tests;
