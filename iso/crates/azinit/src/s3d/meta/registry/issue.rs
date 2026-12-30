//! What the leader of the metadata group gives out: a new credential for a device.
//!
//! ```text
//!  device ──► any server ──► the leader ──► the rows of today ──► an entry of the log ──► signed ──► device
//!                                                 │                      │
//!                                                 └── no ──► refused ◄───┘
//! ```
//!
//! The rows decide twice. First the leader asks his own copy: whoever is refused there is refused, and no entry is
//! written. So a stranger who sends ten thousand made-up questions costs ten thousand reads and no write on the disks
//! of all voters. Then the order goes into the log and is decided again, by the same function, in the step in which it
//! applies. Example: a laptop is taken out between the two. Its entry comes after the one that took it out, and it gets
//! nothing.
//!
//! Only after that a credential is signed, from the facts that the applied entry gave, never from what the question said.
//!
//! When the answer gets lost, the device asks once more with the next number and gets another credential. The question
//! before it, which may still be on its way, then changes nothing any more (`azlin_registry::session::last`).

use std::future::Future;

use azlin_creds::{
    AssertionClaims, GrantClaims, Holder, RefreshAnswerWire, RefreshRequest as Shown, Scope,
    Scopes, ScopesError, SsoClaim,
};
use azlin_keys::OsEntropy;
use azlin_regbase::{Exporter, LeaderTime, LogIndex, MetaGroupId, SignerId, SmallText};
use azlin_registry::account::notices;
use azlin_registry::dispatch::team_log::TeamStates;
use azlin_registry::dispatch::{Answer, Checks, Command, Refresh, Stopped};
use azlin_registry::error::{ApplyError, Invariant};
use azlin_registry::restore::newest_of_storage;
use azlin_registry::session::{
    apply_refresh, prepare_refresh, Grant, GrantFacts, Reaches, RefreshCmd, RefreshOutcome,
    RefreshRefusal, RefreshRequest,
};
use azlin_registry::{ApplyCtx, Refusal, RegistryRead, StoreError, Sure};
use azlin_seams::RestoreEpoch;
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

use super::look::look_with;
use super::order;
use crate::s3d::keyholder::clock::AnotherTime;
use crate::s3d::{Node, NodeError};

/// Signs what the leader gives out.
///
/// The key lies with the keyholder ([`crate::s3d::keyholder`]). It gets the facts of a paper as typed values and writes
/// the paper itself. A call "sign these bytes" does not exist, and it checks the time in the facts with its own clock.
///
/// It runs in the process that asks. So whoever takes that process over can read the key in its memory. The callers use
/// this trait alone, and they stay as they are when the keyholder becomes a program of its own.
pub trait Signs: Send + Sync {
    /// Opens the credential key that is active in this server's rows now, if it is not open yet, and says which one it
    /// is.
    fn open(&self) -> BoxFuture<'_, Result<SignerId, NotSigned>>;

    /// A credential with these facts, signed by `key`, in the bytes that a device shows.
    fn credential(
        &self,
        key: SignerId,
        facts: GrantClaims,
    ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>>;

    /// A paper for another service that says who somebody is, signed by `key`.
    fn assertion(
        &self,
        key: SignerId,
        facts: AssertionClaims,
    ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>>;
}

/// Why nothing was signed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotSigned {
    /// This server has no key to sign with: it is no voter, or the group has no active key yet.
    #[error("this server has no credential key")]
    NoKey,
    /// Another key was opened since the question began.
    #[error("another credential key is open")]
    AnotherKey,
    /// The facts have the time of another day.
    #[error("{0}")]
    AnotherTime(#[from] AnotherTime),
    /// One account had more papers written than it may in this time.
    #[error("too many papers for one account")]
    TooMany,
    /// The facts break a rule of the paper, or the program does not answer.
    #[error("{0}")]
    Fault(String),
}

/// A server without the program that holds the key. It signs nothing.
pub struct NoSigner;

impl Signs for NoSigner {
    fn open(&self) -> BoxFuture<'_, Result<SignerId, NotSigned>> {
        Box::pin(async { Err(NotSigned::NoKey) })
    }

    fn credential(
        &self,
        _key: SignerId,
        _facts: GrantClaims,
    ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>> {
        Box::pin(async { Err(NotSigned::NoKey) })
    }

    fn assertion(
        &self,
        _key: SignerId,
        _facts: AssertionClaims,
    ) -> BoxFuture<'_, Result<Vec<u8>, NotSigned>> {
        Box::pin(async { Err(NotSigned::NoKey) })
    }
}

/// A question for a new credential, on its way from the server that the device talks to, to the leader.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedRefresh {
    /// The body of the question as it came, an `azlin_creds::RefreshRequest`.
    pub shown: Vec<u8>,
    /// The exporter of the connection on which it came. The proof in the body is over it.
    pub exporter: Vec<u8>,
}

/// Which account asks is nobody's business in a log.
impl std::fmt::Debug for AskedRefresh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AskedRefresh({} bytes)", self.shown.len())
    }
}

/// What came of it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refreshed {
    /// An `azlin_creds::RefreshAnswerWire` with the credential, and for a device with the list of its person's devices.
    Granted(Vec<u8>),
    /// The same form, and its `reason` says why there is no credential.
    Refused(Vec<u8>),
    /// The same form, and it says which number the newest question of this device had. A question that was on its way for
    /// long hears this when the device has asked another server since, and it changed nothing.
    NotTheNewest(Vec<u8>),
    /// Nothing was given out now. Asking again soon helps.
    NotNow,
}

/// A credential does not belong into a log.
impl std::fmt::Debug for Refreshed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refreshed::Granted(_) => "Granted(..)",
            Refreshed::Refused(_) => "Refused(..)",
            Refreshed::NotTheNewest(_) => "NotTheNewest(..)",
            Refreshed::NotNow => "NotNow",
        })
    }
}

/// What the leader has for this work. The node is one; the tests have a smaller one.
pub trait Leads: Sync {
    fn signs(&self) -> &dyn Signs;

    /// The time for what is signed or looked up now. Whether something is over says the time in the entry, and never this one.
    ///
    /// # Errors
    /// The clock of this server is wrong, or it does not know whether it is right. Then it signs nothing, and whoever asked tries again.
    /// *Example:* its clock is a year ahead. A credential that is good for an hour would be good for a year and an hour.
    fn now(&self) -> Result<LeaderTime, NodeError>;

    /// Reads rows from one state of the leader's copy.
    fn look<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError> + Send + 'static,
    ) -> impl Future<Output = Result<T, NodeError>> + Send {
        self.look_with(move |view, _| rows(view))
    }

    /// The same, with the teams that the leader has in its memory.
    fn look_with<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> impl Future<Output = Result<T, NodeError>> + Send;

    /// Writes an order into the log and waits until it is applied.
    fn log(&self, order: &Command) -> impl Future<Output = Result<Answer, NodeError>> + Send;
}

impl Leads for Node {
    fn signs(&self) -> &dyn Signs {
        &*self.signs
    }

    fn now(&self) -> Result<LeaderTime, NodeError> {
        let time = self.raft.time_to_sign();
        time.map_err(|why| NodeError::Unavailable(why.to_string()))
    }

    async fn look_with<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, NodeError> {
        let read = look_with(&self.sm, rows).await;
        read.map_err(|why| NodeError::Internal(why.to_string()))
    }

    async fn log(&self, order: &Command) -> Result<Answer, NodeError> {
        let said = self.propose(order::request_of_the_leader(order)).await?;
        Ok(order::every_answer(said)?)
    }
}

/// What the leader's own rows say before anything is written.
enum Before {
    /// Nothing speaks against it. The words are for the person: his paid time ends soon.
    Yes(Vec<SmallText>),
    Refused(RefreshRefusal),
    /// The device has asked once more since.
    NotTheNewest {
        attempt: u32,
    },
    /// Two rows contradict each other.
    Contradiction(Invariant),
    /// He may, and there is no credential for him.
    NoPaper(ScopesError),
}

/// Asks the rows of `view` whether `cmd` would be granted at `now`. It changes nothing.
fn before(
    view: &dyn RegistryRead,
    teams: &dyn TeamStates,
    now: LeaderTime,
    cmd: &RefreshCmd,
) -> Result<Before, StoreError> {
    // the number of the entry is for the events, and there are none of a question that is not logged
    // a credential begins no wait and ends none
    let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(0), now, Sure::NotAgreed);
    let applied = match apply_refresh(&view, teams, &ctx, cmd) {
        Ok(applied) => applied,
        Err(ApplyError::Store(why)) => return Err(why),
        Err(ApplyError::Invariant(why)) => return Ok(Before::Contradiction(why)),
    };
    match &applied.reply {
        RefreshOutcome::Refused(why) => return Ok(Before::Refused(why.clone())),
        RefreshOutcome::NotTheNewest { attempt } => {
            return Ok(Before::NotTheNewest { attempt: *attempt })
        }
        RefreshOutcome::Granted(grant) => {
            if let Err(why) = claims_of(&grant.facts) {
                return Ok(Before::NoPaper(why));
            }
        }
    }
    let account = view.account(&cmd.account)?;
    let words = account.iter().flat_map(|row| notices(row, now));
    let words = words.filter_map(|notice| SmallText::new(notice.kind.as_str()).ok());
    Ok(Before::Yes(words.collect()))
}

/// Gives a device, an app or somebody who comes back with his paper code a new credential, or says why not.
///
/// Only the leader of the metadata group calls it.
///
/// # Errors
/// The database or the log did not answer, or this server does not know what time it is. The question can be asked again.
pub async fn refresh(leader: &impl Leads, asked: &AskedRefresh) -> Result<Refreshed, NodeError> {
    // The second round is for a group that has changed its key in between: the entry says that the first one is no longer
    // active, and changed nothing.
    for _ in 0..2 {
        let key = match leader.signs().open().await {
            Ok(key) => key,
            Err(why) => return Ok(not_now("no credential key", &why)),
        };
        // The credential names the place of the newest entry of the team log, and the newest restore belongs to it.
        let restores = leader.look(|rows| newest_of_storage(rows)).await?;
        let cmd = prepare(asked, restores)?;
        let (now, question) = (leader.now()?, cmd.clone());
        let words = match leader
            .look_with(move |rows, checks| before(rows, checks.teams, now, &question))
            .await?
        {
            Before::Yes(words) => words,
            Before::Refused(why) => return refused(&why),
            Before::NotTheNewest { attempt } => return not_the_newest(attempt),
            Before::Contradiction(why) => return Ok(not_now("the rows contradict", &why)),
            Before::NoPaper(why) => return Ok(not_now("it cannot be written", &why)),
        };
        let order = Command::Refresh(Refresh {
            cmd,
            signs_with: key,
        });
        match leader.log(&order).await? {
            Answer::Refresh(RefreshOutcome::Granted(grant)) => {
                return granted(leader.signs(), key, grant, words).await;
            }
            Answer::Refresh(RefreshOutcome::Refused(why)) => return refused(&why),
            Answer::Refresh(RefreshOutcome::NotTheNewest { attempt }) => {
                return not_the_newest(attempt)
            }
            Answer::Stopped(Stopped::AnotherKeyIsActive) => {}
            other => return Ok(not_now("the entry was not carried out", &other)),
        }
    }
    Ok(Refreshed::NotNow)
}

fn not_now(what: &'static str, why: &dyn std::fmt::Debug) -> Refreshed {
    log::warn!(target: "azlin::registry", "no credential is given out now, {what}: {why:?}");
    Refreshed::NotNow
}

/// Draws the number of the credential, and makes the order.
fn prepare(asked: &AskedRefresh, restores: RestoreEpoch) -> Result<RefreshCmd, NodeError> {
    // the server in between has read the body already, so this is a fault of that server
    let broken = || NodeError::Internal("a question for a credential does not read".into());
    let exporter: [u8; Exporter::LEN] =
        asked.exporter.as_slice().try_into().map_err(|_| broken())?;
    let request = RefreshRequest {
        wire: Shown::decode(&asked.shown).map_err(|_| broken())?,
        exporter: Exporter::from_bytes(exporter),
        restores,
        // no message carries one of these two yet
        sso: None,
        attestation: None,
    };
    let cmd = prepare_refresh(&mut OsEntropy, request);
    cmd.map_err(|why| NodeError::Internal(why.to_string()))
}

/// Has the credential signed and writes the answer. When something fails here, the device asks again.
async fn granted(
    signs: &dyn Signs,
    key: SignerId,
    grant: Grant,
    words: Vec<SmallText>,
) -> Result<Refreshed, NodeError> {
    let facts = match claims_of(&grant.facts) {
        Ok(facts) => facts,
        Err(why) => return Ok(not_now("the facts do not fit a credential", &why)),
    };
    let credential = match signs.credential(key, facts).await {
        Ok(credential) => credential,
        Err(why) => return Ok(not_now("it was not signed", &why)),
    };
    let answer = RefreshAnswerWire::granted(credential, words, grant.own);
    Ok(Refreshed::Granted(written(&answer)?))
}

fn refused(why: &RefreshRefusal) -> Result<Refreshed, NodeError> {
    let (hold_until, min_client) = match why {
        RefreshRefusal::DevicePending { hold_until } => (*hold_until, None),
        RefreshRefusal::ClientTooOld { min } => (None, Some(*min)),
        RefreshRefusal::Unauthorized
        | RefreshRefusal::CredentialsRevoked
        | RefreshRefusal::AccountLocked
        | RefreshRefusal::AccountBanned { .. }
        | RefreshRefusal::SsoRequired
        | RefreshRefusal::SsoStale
        | RefreshRefusal::AppExpired
        | RefreshRefusal::AppNotActive => (None, None),
    };
    let answer = RefreshAnswerWire::refused(why.word(), hold_until, min_client);
    Ok(Refreshed::Refused(written(&answer)?))
}

/// `attempt` is the number of the question that was answered last.
fn not_the_newest(attempt: u32) -> Result<Refreshed, NodeError> {
    let answer = RefreshAnswerWire::NotTheNewest { attempt };
    Ok(Refreshed::NotTheNewest(written(&answer)?))
}

fn written(answer: &RefreshAnswerWire) -> Result<Vec<u8>, NodeError> {
    let bytes = answer.encode();
    let bytes = bytes.map_err(|why| NodeError::Internal(format!("a refresh's answer: {why}")))?;
    Ok(bytes.to_vec())
}

/// The facts of a grant as the ones of a credential. Nothing is added and nothing left out: which key signs is the only
/// thing that the signer knows better.
///
/// # Errors
/// The scopes do not fit into a credential.
pub fn claims_of(facts: &GrantFacts) -> Result<GrantClaims, ScopesError> {
    let GrantFacts {
        account,
        member,
        device,
        policy_epoch,
        issued_at,
        expires_at,
        nonce,
        reaches,
        sso,
        holder,
        hardware,
        place,
    } = facts;
    let scopes = match reaches {
        Reaches::AllOfThePerson => None,
        // It names no space. Every server looks up what the grants of the app say when it asks for something.
        Reaches::Apps(_) => Some(Scopes::new(vec![Scope::AppItself])?),
        Reaches::Recovering => Some(Scopes::new(vec![Scope::Recovering])?),
    };
    Ok(GrantClaims {
        account: *account,
        member: *member,
        device: *device,
        policy_epoch: *policy_epoch,
        scopes,
        issued_at: *issued_at,
        expires_at: *expires_at,
        nonce: *nonce,
        sso: sso.as_ref().map(|sso| SsoClaim {
            provider: sso.provider.clone(),
            auth_time: sso.auth_time,
        }),
        holder: Holder::Key(*holder),
        hardware: *hardware,
        place: *place,
    })
}

#[cfg(test)]
#[path = "../registry_issue_test.rs"]
mod tests;
