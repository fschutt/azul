//! A device: how a new one says who it is, how each one gets its next credential, and how it is reached.

use azlin_cluster_map::open::Refused as NoMap;
use azlin_creds::refresh::{RefreshAnswerWire, RefreshRequest};
use azlin_regbase::{Exporter, HelloProof, LeaderTime};
use azlin_session::Issuers;
use azlin_wire::{
    claimed::Claimed,
    limits::DOCUMENT_MOST,
    refuse::{Forbidden, Refusal, WhyForbidden},
    values::CredentialBytes,
    verbs::{DeviceEnrollBegin, Enrolled, Enrollment, MemberAssert, PushRegister, SessionRefresh},
};
use bytes::Bytes;
use std::sync::Arc;

use super::{odd, odd_after_a_write, written};
use crate::{
    account::{Holder, Introduction, NoCredential, Says},
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NoLink, NotDone},
    group::GroupKeys,
    link::Sending,
    node::NodeId,
    nodes::Whom,
};

/// How many servers may answer one renewal with something that does not count.
const ROUNDS: usize = 3;

/// One renewal of the credential of a device, as `azlin-session` runs it.
///
/// Its functions run on a thread that may wait for a keychain or for the disk, and never two of them at the same time.
pub trait Renewal: Send + Sync + 'static {
    type Answered: Send + 'static;

    /// The question, signed for the connection with this exporter. It is made anew for each server that is asked, and after a lost
    /// answer: a signature is worth nothing on another connection.
    ///
    /// # Errors
    ///
    /// The key cannot be used now.
    fn question(&self, exporter: &Exporter) -> Result<RefreshRequest, NoCredential>;

    /// The proof that this device has its key, for a `hello` on the connection with this exporter: the same as in
    /// [`Account::hello`](crate::Account::hello), also when the device has no credential yet.
    ///
    /// The client asks for it when the servers have a newer map than this device. That map says which keys may sign a credential, and only
    /// somebody with a credential gets it. So the client fetches it with the new one, before [`Renewal::answered`].
    ///
    /// # Errors
    ///
    /// The key cannot be used now.
    fn proves(&self, exporter: &Exporter) -> Result<HelloProof, NoCredential>;

    /// Takes the answer to the last question, a refusal too, and writes the new credential down before it returns.
    ///
    /// `issuers` says whether the storage has given out a credential, by the newest map that this device has. A server that somebody has
    /// taken over could send one that it made up, with a time that makes each true one look old.
    fn answered(&self, answer: RefreshAnswerWire, issuers: &dyn Issuers)
        -> Renewed<Self::Answered>;
}

/// What an answer was worth to a [`Renewal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Renewed<T> {
    /// The renewal is over, with a new credential or with a refusal.
    Over(T),
    /// This answer does not count, and another server may give one that does. Example: the program was started again while its last
    /// question was still on the way. It counts its questions from 1 again, and the server says that it has heard number 2 already.
    AskAnother,
}

/// A paper that says who the owner of this device is, for a service that does not read the storage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assertion {
    pub paper: Vec<u8>,
    pub until: LeaderTime,
}

impl Client {
    /// Gets a new credential for the account of [`Client::sign_in`].
    ///
    /// The question goes over a connection of its own, on which this device is a stranger: the old credential may have run out, and then
    /// a server lets nobody in with it. When one server does not answer, that connection is closed, and the next one is asked. The same
    /// after [`Renewed::AskAnother`], three times at most.
    ///
    /// From the end of [`Renewal::answered`] on, each new question goes over a connection with the new credential, so the program has to
    /// have it ready for [`Account::hello`](crate::Account::hello) by then.
    ///
    /// # Errors
    ///
    /// No server could be asked, none gave an answer that counts, or the program could not make the question. The same can be tried again
    /// at any time. That the storage refuses a new credential is an answer, and [`Renewal::answered`] gets it.
    pub async fn refresh<R: Renewal>(&self, renewal: R) -> Result<R::Answered, NotDone> {
        let renewal = Arc::new(renewal);
        self.until_stopped(Box::pin(async {
            // Those whose answer did not count.
            let mut had = Vec::new();
            while had.len() < ROUNDS {
                let asked = Arc::clone(&renewal);
                let write = move |exporter: &Exporter| {
                    let request = asked.question(exporter)?.encode();
                    let body = request.map_err(|_| NoCredential)?;
                    Sending::new(SessionRefresh {}, Bytes::from(body)).ok_or(NoCredential)
                };
                let whom = Whom::LastThese(had.clone());
                let (from, body) = match self.ask_as_stranger(write, 0, whom).await {
                    Ok(answer) => (answer.from, answer.body),
                    Err(Unanswered::Refused { why, body, from })
                        if is_answer(why.to_ask_next()) =>
                    {
                        (from, body)
                    }
                    Err(why) => return Err(why.into_not_done()),
                };
                let answer = RefreshAnswerWire::decode(&body).map_err(odd_after_a_write)?;
                match self.bring_map_for(&renewal, &answer, from).await {
                    Ok(()) => {}
                    Err(why) if is_about_us(&why) => return Err(why),
                    // The others do not take this credential, or none of them has a map for it.
                    Err(_) => {
                        had.push(from);
                        continue;
                    }
                }
                let keys = self.chart.groups().unwrap_or_else(GroupKeys::nobody);
                let takes = Arc::clone(&renewal);
                let taken = self.tasks.blocking(move || takes.answered(answer, &keys));
                let taken = taken.await;
                match taken.map_err(|_| NotDone::Stopped)? {
                    Renewed::Over(answered) => {
                        self.pool.forget_links();
                        return Ok(answered);
                    }
                    Renewed::AskAnother => had.push(from),
                }
            }
            Err(NotDone::Unknown(Lost::Odd))
        }))
        .await
    }

    /// Brings the newest map before the credential in this answer is judged.
    async fn bring_map_for<R: Renewal>(
        &self,
        renewal: &Arc<R>,
        answer: &RefreshAnswerWire,
        from: NodeId,
    ) -> Result<(), NotDone> {
        let credential = match answer {
            RefreshAnswerWire::Granted { credential, .. } => credential,
            RefreshAnswerWire::Refused { .. } | RefreshAnswerWire::NotTheNewest { .. } => {
                return Ok(());
            }
        };
        let credential = CredentialBytes::new(credential.clone()).ok_or_else(|| odd(()))?;
        let renewal = Arc::clone(renewal);
        let says: Says = Arc::new(move |exporter: &Exporter| {
            Ok(Introduction {
                credential: credential.clone(),
                holder: Holder::Key(renewal.proves(exporter)?),
            })
        });
        self.bring_map_with(says, from).await
    }

    /// Says to the storage who a new device is. Somebody then approves it with an entry of the team log. The device asks this again until it
    /// hears [`Enrolled::Approved`], and gets its first credential with [`Client::refresh`], as it gets every other one.
    ///
    /// # Errors
    ///
    /// No server could be asked, or it refused.
    pub async fn enroll_begin(
        &self,
        ask: DeviceEnrollBegin,
        enrollment: &Enrollment,
    ) -> Result<Claimed<Enrolled>, NotDone> {
        let body = written(enrollment)?;
        let bytes = body.len() as u64;
        let sending = Sending::new(ask, body).ok_or_else(unwritable)?;
        let write = move |_: &Exporter| Ok(sending.clone());
        self.until_stopped(Box::pin(async {
            let answer = self.ask_as_stranger(write, bytes, Whom::Leader).await;
            let said = answer.map_err(Unanswered::into_not_done)?.said;
            Ok(Claimed::of(said.to_ask_next().state))
        }))
        .await
    }

    /// Asks for a paper that says who the owner of this device is, for a meeting or for the service that sends mail.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused.
    pub async fn assertion(&self) -> Result<Claimed<Assertion>, NotDone> {
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(MemberAssert {});
            let answer = self
                .ask(make, Bytes::new(), DOCUMENT_MOST as u64, Whom::Anybody)
                .await
                .map_err(Unanswered::into_not_done)?;
            Ok(Claimed::of(Assertion {
                until: answer.said.to_ask_next().until,
                paper: answer.body,
            }))
        }))
        .await
    }

    /// Says how this device is reached while it does not watch. `token` belongs to [`Reach::Push`](azlin_wire::verbs::Reach::Push) and is
    /// empty for the others.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused.
    pub async fn reached_by(&self, ask: PushRegister, token: &[u8]) -> Result<(), NotDone> {
        let body = Bytes::copy_from_slice(token);
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(ask.clone());
            let answer = self.ask(make, body, 0, Whom::Leader).await;
            answer.map(|_| ()).map_err(Unanswered::into_not_done)
        }))
        .await
    }
}

/// Whether something is wrong on this device, so that another server does not help.
fn is_about_us(why: &NotDone) -> bool {
    match why {
        NotDone::Stopped
        | NotDone::Disk(_)
        | NotDone::Map(NoMap::NewerThanThisProgram { .. })
        | NotDone::NoNode(NoLink::NoCredential) => true,
        NotDone::NoNode(_)
        | NotDone::Refused(_)
        | NotDone::NoRightAnyMore
        | NotDone::Later { .. }
        | NotDone::NoAnswer(_)
        | NotDone::Unknown(_)
        | NotDone::Map(_)
        | NotDone::NoMapYet
        | NotDone::NoWord(_) => false,
    }
}

/// Whether a refusal is the answer to a refresh. Its body says why.
fn is_answer(why: &Refusal) -> bool {
    let is_one = |why: &Forbidden| matches!(why.why, WhyForbidden::Refresh);
    matches!(why, Refusal::Forbidden(why) if is_one(why))
}
