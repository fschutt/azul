//! The credential that counts now, and the questions for the next one.

use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azlin_creds::{AccountNotice, RefreshAnswerWire, RefreshFrom, RefreshRequest};
use azlin_keys::{Entropy, Span, UnixTime};
use azlin_regbase::{AsksFrom, ClientVersion, CredentialNonce, Exporter, KeyProof, Place};

use crate::{
    answer::{Answered, NotTaken, Refused, Said, Saved},
    issuers::Issuers,
    keep::{Keep, KeepFault, NotAlone, Stored},
    record::Grant,
    who::{Me, NotSigned, Signs, Who},
};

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
    /// The number of the last question that named this credential, or that said that there is none. The
    /// servers do the same count.
    attempt: u32,
    /// The last question of this session.
    newest: Newest,
}

impl Held {
    /// From now on the device has this credential, and no question has named it yet.
    fn has_now(&mut self, grant: Grant) {
        self.has = Has::Grant(grant);
        self.attempt = 0;
    }

    /// The credential that this device got last.
    fn last(&self) -> Option<CredentialNonce> {
        match &self.has {
            Has::Grant(grant) => Some(grant.nonce),
            Has::Nothing => None,
        }
    }
}

/// Which question of this session is the last one. An answer to an earlier one comes too late.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuestionNumber(u64);

/// A question for a new credential, ready to be sent.
#[derive(Debug)]
#[must_use]
pub struct Question {
    /// What goes to the server.
    pub request: RefreshRequest,
    /// Give it back with the answer: [`Turn::answered`].
    pub number: QuestionNumber,
}

/// Whether the last question waits for its answer.
enum Newest {
    Waits(QuestionNumber),
    /// Its answer is here, or there was none yet. The next question comes after this number.
    Over(QuestionNumber),
}

impl Newest {
    fn number(&self) -> QuestionNumber {
        match self {
            Newest::Waits(number) | Newest::Over(number) => *number,
        }
    }
}

#[derive(Clone)]
enum Has {
    Nothing,
    Grant(Grant),
}

/// Whether a part of this program asks now.
enum Asks {
    Nobody,
    One,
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

/// No question goes out now, and none is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotNow {
    /// Another program of this device got a new credential meanwhile. Look at [`Session::show`] again.
    #[error("another program of this device has renewed the sign-in")]
    Renewed,
    /// Another program of this device, or another part of this one, asks now. Its answer is for
    /// everybody.
    #[error("a question for a new sign-in is on its way")]
    OnItsWay,
}

impl<K: Keep> Session<K> {
    /// The session as the last program of this device left it. When there is no record, or none that can be
    /// read, the device has no credential yet and asks for one.
    ///
    /// A device that has just been let in begins here too.
    pub fn open(me: Me, keep: K) -> Session<K> {
        let has = find(&me, &keep);
        let held = Mutex::new(Held {
            has,
            asks: Asks::Nobody,
            attempt: 0,
            newest: Newest::Over(QuestionNumber(0)),
        });
        Session(Arc::new(Inner { me, keep, held }))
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
        match &self.0.held().has {
            Has::Grant(grant) => Said::This(grant.place),
            Has::Nothing => Said::Nothing,
        }
    }

    /// What the people of the account have to hear about it, for example that its paid time ends on 14 January.
    /// The program has the texts, and shows the line as long as this is there.
    ///
    /// The servers say it with each credential. It is kept beside it, so the line is there at the next start of
    /// the program too, and in every program of this device.
    ///
    /// After a payment the next credential comes without it, and that can be hours away. So a program that has heard of
    /// a payment calls [`Session::begin`] at once. Otherwise "Pay" stands there, and somebody pays twice.
    #[must_use]
    pub fn notice(&self) -> Option<AccountNotice> {
        match &self.0.held().has {
            Has::Grant(grant) => grant.notice,
            Has::Nothing => None,
        }
    }

    /// Begins to ask for a new credential. Call it when [`Session::show`] says so, and also when a server
    /// answers that the credential has expired. The servers may say so before its time, when they think that
    /// it was lost on its way. As long as the [`Turn`] is there, no other program of this device asks, and no
    /// other part of this one.
    ///
    /// When the place for the record does not work, the device asks all the same. It is not alone then for
    /// certain, and the worst that follows is a line about a copied key that nobody has copied.
    ///
    /// # Errors
    ///
    /// [`NotNow`]: look at [`Session::show`] again, now or a little later.
    pub fn begin(&self) -> Result<Turn<K>, NotNow> {
        let inner = &self.0;
        let asking = Asking::of(inner)?;
        let alone = match inner.keep.alone() {
            Ok(alone) => Alone::Yes(alone),
            Err(NotAlone::Taken) => return Err(NotNow::OnItsWay),
            Err(NotAlone::Fault(fault)) => Alone::NotSure(fault),
        };
        // Another program may have asked since this one looked.
        inner.catch_up(find(&inner.me, &inner.keep))?;
        Ok(Turn { alone, asking })
    }
}

impl<K: Keep> Inner<K> {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes over what another program of this device has written, when it is newer than what this one
    /// has. An older one stays where it is, for example when it comes from a backup.
    fn catch_up(&self, found: Has) -> Result<(), NotNow> {
        let Has::Grant(theirs) = found else {
            return Ok(());
        };
        let mut held = self.held();
        if let Has::Grant(mine) = &held.has {
            if theirs.credential == mine.credential || theirs.follows(mine).is_err() {
                return Ok(());
            }
        }
        held.has_now(theirs);
        Err(NotNow::Renewed)
    }

    /// Counts one more question.
    fn next(&self) -> Next {
        let mut held = self.held();
        // At the highest number the servers count each question.
        held.attempt = held.attempt.saturating_add(1);
        let number = QuestionNumber(held.newest.number().0.wrapping_add(1));
        held.newest = Newest::Waits(number);
        Next {
            last: held.last(),
            attempt: held.attempt,
            number,
        }
    }

    /// Takes the answer of a server to the question with this number.
    fn take(
        &self,
        alone: &Alone<K::Alone>,
        number: QuestionNumber,
        answer: RefreshAnswerWire,
        issuers: &dyn Issuers,
        now: LocalTime,
    ) -> Result<Answered, NotTaken> {
        self.answers_the_newest(number)?;
        let (credential, notice, own) = match answer {
            RefreshAnswerWire::Granted {
                credential,
                notice,
                own,
            } => (credential, notice, own),
            RefreshAnswerWire::Refused {
                reason,
                hold_until,
                min_client,
            } => {
                let refused = Refused::of(reason, hold_until, min_client);
                return Ok(Answered::Refused(refused));
            }
            RefreshAnswerWire::NotTheNewest { attempt } => {
                let mut held = self.held();
                held.attempt = held.attempt.max(attempt);
                return Ok(Answered::AskAgain);
            }
        };
        let grant = Grant::sent(credential, notice, now, &self.me, issuers)?;
        let record = grant.to_record();
        // Nobody else changes it as long as this turn is there.
        let before = self.held().has.clone();
        if let Has::Grant(mine) = before {
            if mine.still_counts(issuers) {
                grant.follows(&mine)?;
            }
        }
        self.held().has_now(grant);
        let saved = match alone {
            Alone::Yes(alone) => record
                .and_then(|record| self.keep.write(alone, &record))
                .map_or_else(Saved::No, |()| Saved::Yes),
            Alone::NotSure(fault) => Saved::No(*fault),
        };
        Ok(Answered::Renewed { own, saved })
    }

    /// The question with this number has its answer now, when it is the last one and has none yet.
    fn answers_the_newest(&self, number: QuestionNumber) -> Result<(), NotTaken> {
        let mut held = self.held();
        match held.newest {
            Newest::Waits(newest) if newest == number => {
                held.newest = Newest::Over(number);
                Ok(())
            }
            Newest::Waits(_) | Newest::Over(_) => Err(NotTaken::GivenUp),
        }
    }
}

/// The credential in the place. A place that does not answer, and a record that cannot be read, count as
/// none: the device has its key and asks for a new one.
fn find<K: Keep>(me: &Me, keep: &K) -> Has {
    match keep.read() {
        Ok(Stored::Record(bytes)) => {
            Grant::from_record(&bytes, me).map_or(Has::Nothing, Has::Grant)
        }
        Ok(Stored::Nothing) | Err(_) => Has::Nothing,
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
                // The questions of the turn before are given up.
                held.newest = Newest::Over(held.newest.number());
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

/// Whether no other program of this device asks now.
enum Alone<G> {
    /// Sure, as long as this is held.
    Yes(G),
    /// The place for the record does not say it.
    NotSure(KeepFault),
}

/// This part of the program asks for a new credential. It may ask as many servers as it likes, and the same
/// one again, until one of them has given a new credential. Drop it then, so that the others can ask again.
/// Dropping it earlier is no loss.
#[must_use = "as long as this is there, nobody else on this device can ask"]
pub struct Turn<K: Keep> {
    alone: Alone<K::Alone>,
    asking: Asking<K>,
}

impl<K: Keep> Turn<K> {
    /// The question, for the connection that has this exporter. Take the exporter from the connection
    /// itself, never from something that the server said.
    ///
    /// Make a new one for each connection. When no answer comes, or the server says that it is behind or
    /// too busy, close that connection and ask the next one at once. The question before this one is given up
    /// then: its answer is never used, also when it comes after all.
    ///
    /// # Errors
    ///
    /// [`NotSigned`]: there is no question, and nothing was sent.
    pub fn question(
        &self,
        exporter: &Exporter,
        client: ClientVersion,
        signs: Signs<'_>,
        random: &mut dyn Entropy,
    ) -> Result<Question, NotSigned> {
        let (me, next) = (self.me(), self.next());
        let proof = me.asks(&next.asks(me), exporter, signs, random)?;
        Ok(next.question(me, client, proof))
    }

    pub(crate) fn me(&self) -> &Me {
        &self.asking.0.me
    }

    /// Counts one more question, and gives up the one before it.
    pub(crate) fn next(&self) -> Next {
        self.asking.0.next()
    }

    /// The server has answered. A new credential counts from now on for every part of this program, and
    /// for the other programs of this device as soon as it is written down.
    ///
    /// `number` is the one of the question that this answer belongs to. Only the answer to the last question
    /// counts. The servers count the credential of an earlier one as lost: no server takes it, and when the
    /// device named it in its next question, the person would hear that somebody has copied the key.
    ///
    /// `issuers` is the newest signed list of the servers that this device has.
    ///
    /// # Errors
    ///
    /// [`NotTaken`]: the device goes on with what it had.
    pub fn answered(
        &self,
        number: QuestionNumber,
        answer: RefreshAnswerWire,
        issuers: &dyn Issuers,
        now: LocalTime,
    ) -> Result<Answered, NotTaken> {
        self.asking
            .0
            .take(&self.alone, number, answer, issuers, now)
    }
}

/// What the next question says beside who asks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Next {
    last: Option<CredentialNonce>,
    attempt: u32,
    number: QuestionNumber,
}

impl Next {
    /// What the signature has to be about.
    pub(crate) fn asks(&self, me: &Me) -> AsksFrom {
        me.who.asks(self.last, self.attempt)
    }

    /// The question of `me` with this proof.
    pub(crate) fn question(self, me: &Me, client: ClientVersion, proof: KeyProof) -> Question {
        let from = match me.who {
            Who::Device { device, .. } => RefreshFrom::Device {
                device,
                proof,
                last: self.last,
                attempt: self.attempt,
            },
            Who::App { member, .. } => RefreshFrom::App { member, proof },
            Who::Recovering { member, way, .. } => RefreshFrom::Recovering {
                member,
                way,
                signatures: proof.signature,
            },
        };
        Question {
            request: RefreshRequest {
                account: me.account,
                from,
                client,
            },
            number: self.number,
        }
    }
}

#[cfg(test)]
#[path = "session_test.rs"]
mod tests;
