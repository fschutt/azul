//! A device: how a new one gets its first credential, how each one gets the next, and how it is reached.

use azlin_creds::refresh::{RefreshAnswerWire, RefreshRequest};
use azlin_regbase::{Exporter, LeaderTime};
use azlin_wire::{
    claimed::Claimed,
    limits::DOCUMENT_MOST,
    refuse::{Forbidden, Refusal, WhyForbidden},
    verbs::{
        DeviceEnrollBegin, DeviceEnrollFinish, Enrolled, Enrollment, EnrollmentProof, Finished,
        MemberAssert, PushRegister, SessionRefresh,
    },
};
use bytes::Bytes;
use std::sync::Arc;

use super::{odd_after_a_write, written};
use crate::{
    account::NoCredential,
    client::{unwritable, Client, Unanswered},
    fault::{Lost, NotDone},
    link::Sending,
    nodes::Whom,
};

/// One renewal of the credential of a device, as `azlin-session` runs it.
///
/// Both functions run on a thread that may wait for a keychain or for the disk.
pub trait Renewal: Send + Sync + 'static {
    type Answered: Send + 'static;

    /// The question, signed for the connection with this exporter. It is made anew for each server that is asked, and after a lost
    /// answer: a signature is worth nothing on another connection.
    ///
    /// # Errors
    ///
    /// The key cannot be used now.
    fn question(&self, exporter: &Exporter) -> Result<RefreshRequest, NoCredential>;

    /// Takes the answer to the last question, a refusal too, and writes the new credential down before it returns.
    fn answered(self, answer: RefreshAnswerWire) -> Self::Answered;
}

/// How far a new device has come.
#[derive(Debug)]
pub enum Finish {
    /// It is one of the devices of its owner now, and this is its first credential.
    Now(RefreshAnswerWire),
    Waits,
    /// It is approved, and it waits until this time.
    Held {
        until: LeaderTime,
    },
    /// Somebody stopped it. It makes new keys and begins again.
    Stopped,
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
    /// a server lets nobody in with it. When one server does not answer, that connection is closed, and the next one is asked.
    ///
    /// From the end of [`Renewal::answered`] on, each new question goes over a connection with the new credential, so the program has to
    /// have it ready for [`Account::hello`](crate::Account::hello) by then.
    ///
    /// # Errors
    ///
    /// No server could be asked, or the program could not make the question. The same can be tried again at any time. That the storage
    /// refuses a new credential is an answer, and [`Renewal::answered`] gets it.
    pub async fn refresh<R: Renewal>(&self, renewal: R) -> Result<R::Answered, NotDone> {
        let renewal = Arc::new(renewal);
        self.until_stopped(Box::pin(async {
            let asked = Arc::clone(&renewal);
            let write = move |exporter: &Exporter| {
                let request = asked.question(exporter)?.encode();
                let body = Bytes::copy_from_slice(&request.map_err(|_| NoCredential)?);
                Sending::new(SessionRefresh {}, body).ok_or(NoCredential)
            };
            let body = match self.ask_as_stranger(write, 0, Whom::Leader).await {
                Ok(answer) => answer.body,
                Err(Unanswered::Refused { why, body, .. }) if is_answer(why.to_ask_next()) => body,
                Err(why) => return Err(why.into_not_done()),
            };
            let answer = RefreshAnswerWire::decode(&body).map_err(odd_after_a_write)?;
            // The questions are over, so this is the only one that holds it.
            let renewal = Arc::into_inner(renewal).ok_or(NotDone::Unknown(Lost::Ended))?;
            let taken = self.tasks.blocking(move || renewal.answered(answer)).await;
            self.pool.forget_links();
            taken.map_err(|_| NotDone::Stopped)
        }))
        .await
    }

    /// Says to the storage who a new device is. Somebody then approves it with an entry of the team log.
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

    /// Asks whether a new device is one now, and for its first credential. `prove` signs with the keys of the device for the connection
    /// with this exporter (`azlin_regbase::ProofPurpose::EnrollFinish`). It can be asked again and again.
    ///
    /// # Errors
    ///
    /// No server could be asked, or it refused.
    pub async fn enroll_finish(
        &self,
        ask: DeviceEnrollFinish,
        prove: impl Fn(&Exporter) -> Result<EnrollmentProof, NoCredential> + Send + Sync + 'static,
    ) -> Result<Claimed<Finish>, NotDone> {
        let write = move |exporter: &Exporter| {
            let proof = written(&prove(exporter)?).map_err(|_| NoCredential)?;
            Sending::new(ask.clone(), proof).ok_or(NoCredential)
        };
        self.until_stopped(Box::pin(async {
            let answer = self.ask_as_stranger(write, 0, Whom::Leader).await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            Ok(Claimed::of(match answer.said.to_ask_next().state {
                Finished::Now => {
                    Finish::Now(RefreshAnswerWire::decode(&answer.body).map_err(odd_after_a_write)?)
                }
                Finished::Waits => Finish::Waits,
                Finished::Held { until } => Finish::Held { until },
                Finished::Stopped => Finish::Stopped,
            }))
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

/// Whether a refusal is the answer to a refresh. Its body says why.
fn is_answer(why: &Refusal) -> bool {
    let is_one = |why: &Forbidden| matches!(why.why, WhyForbidden::Refresh);
    matches!(why, Refusal::Forbidden(why) if is_one(why))
}
