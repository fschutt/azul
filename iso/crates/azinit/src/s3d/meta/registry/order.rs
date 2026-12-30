//! One order of the registry in one entry of the log, and with it, if there is one, the change of the objects.
//!
//! Example: Bob signs a change of a file, and in the same second Anna takes him out. Both come to the leader, one
//! after the other. The registry is asked in the same transaction in which the file changes. So Bob's file is there
//! and he is gone afterwards, or he is gone and his file never was there. There is no third case, whichever of the
//! two came first.
//!
//! What an order does stands in the dispatcher of the registry. This file only sees to it that both halves are
//! written or none.

use azlin_contract::native::Right;
use azlin_proto::raft::{OrderFrom, RaftRequest, RaftResponse, Sure};
use azlin_regbase::{AccountId, LeaderTime, LogIndex, MetaGroupId};
use azlin_registry::canon::{from_slice, to_vec};
use azlin_registry::check::{About, Asker, Whether};
use azlin_registry::dispatch::{
    apply_batch, Answer, Answered, By, Command, Entry, Kind, Sender, Stopped,
};
use azlin_registry::ApplyCtx;
use rusqlite::Transaction;

use super::super::db::{MetaDb, MetaError};
use super::checks::Checker;
use super::right;
use super::SqlRegistry;
use crate::s3d::feed;
use crate::s3d::native::answer::Refused;
use crate::s3d::NodeError;

/// Who may have an order of this kind logged.
fn from(kind: Kind) -> OrderFrom {
    match kind.sender() {
        Sender::People(..) | Sender::Service(_) => OrderFrom::Somebody,
        Sender::Cluster(_) => OrderFrom::Leader,
    }
}

/// The order as an entry of the log. The leader writes the time into it, and whether the servers agree on it.
#[must_use]
pub fn request(order: &Command) -> RaftRequest {
    RaftRequest::Registry {
        from: from(order.kind()),
        at: 0,
        sure: Sure::NotAgreed,
        order: to_vec(order),
        objects: None,
    }
}

/// The order and the change of objects that belongs to it, as one entry: both are done or neither.
#[must_use]
pub fn request_with(order: &Command, objects: RaftRequest) -> RaftRequest {
    RaftRequest::Registry {
        from: from(order.kind()),
        at: 0,
        sure: Sure::NotAgreed,
        order: to_vec(order),
        objects: Some(Box::new(objects)),
    }
}

/// An order that the leader himself brings: one of the cluster, or a question that everybody may ask and that proves itself, as a refresh
/// does. The second kind says so in the entry, because the registry takes no order of a person without the right by which he asked.
#[must_use]
pub fn request_of_the_leader(order: &Command) -> RaftRequest {
    match order.kind().sender() {
        Sender::People(Right::Anybody, _) => right::asked(&ANYBODY, request(order)),
        Sender::People(..) | Sender::Service(_) | Sender::Cluster(_) => request(order),
    }
}

/// The question for a right that everybody has.
pub(super) static ANYBODY: Whether = Whether {
    asker: Asker::Stranger,
    right: Right::Anybody,
    about: About::Account,
};

/// The account that the order in these bytes is about. `None`: it is about none, or the bytes do not read.
#[must_use]
pub fn account_of(order: &[u8]) -> Option<AccountId> {
    let order: Command = from_slice(order).ok()?;
    order.account()
}

/// The registry has not answered an order. Whether it was carried out is known all the same: it was not.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotAnswered {
    /// The metadata group refused the entry as a whole.
    #[error("the metadata group refused the order: {0}")]
    Refused(String),
    /// That is the answer to another question.
    #[error("the metadata group gave another answer than one of the registry: {0}")]
    Other(String),
    /// The order did not get as far as its own rules, for example because the account is not paid for.
    #[error("the registry stopped the order: {0:?}")]
    Stopped(Stopped),
}

/// What the registry said to the order of a person or a service.
///
/// # Errors
/// The group gave no answer of the registry, or the registry stopped the order before its own rules. A message then says
/// "the account is read only" without a line of its own.
pub fn answer(said: RaftResponse) -> Result<Answer, NotAnswered> {
    match every_answer(said)? {
        Answer::Stopped(why) => Err(NotAnswered::Stopped(why)),
        answer => Ok(answer),
    }
}

/// What the registry said, also when it stopped the order. This is for the leader's own work: when another key is active
/// by now, it signs with that one.
///
/// # Errors
/// The group gave no answer of the registry.
pub fn every_answer(said: RaftResponse) -> Result<Answer, NotAnswered> {
    match said {
        RaftResponse::Registry { answer, objects: _ } => {
            from_slice(&answer).map_err(|why| NotAnswered::Other(why.to_string()))
        }
        RaftResponse::Error(why) => Err(NotAnswered::Refused(why)),
        other => Err(NotAnswered::Other(format!("{other:?}"))),
    }
}

/// The registry answered something else than this order has as an answer. That is a fault of the program.
#[must_use]
pub fn another(answer: &Answer) -> Refused {
    log::error!(target: "azlin::registry", "the registry gave the answer to another order: {answer:?}");
    Refused::NotReadable
}

impl From<NotAnswered> for NodeError {
    fn from(why: NotAnswered) -> NodeError {
        NodeError::Internal(why.to_string())
    }
}

impl From<NotAnswered> for Refused {
    fn from(why: NotAnswered) -> Refused {
        match why {
            NotAnswered::Stopped(why) => why.into(),
            NotAnswered::Refused(_) | NotAnswered::Other(_) => {
                log::error!(target: "azlin::registry", "{why}");
                Refused::NotReadable
            }
        }
    }
}

/// An order as it stands in the log.
#[derive(Debug, Clone, Copy)]
pub struct Logged<'a> {
    pub from: OrderFrom,
    /// The time that the leader wrote into the entry.
    pub at: i64,
    /// Whether the servers agree on that time.
    pub sure: Sure,
    pub order: &'a [u8],
    pub objects: Option<&'a RaftRequest>,
}

/// Applies an order of the log, and gives the answer for whoever sent it.
///
/// An order that does not read, or that somebody else sent than its kind allows, is an error and not a refusal: the
/// leader tries each entry before he logs it and keeps such a one out. When a server meets one in the log, its program
/// is older than the leader's, and it stops there. If it went on, it would have other rows than the rest of the group.
///
/// `by` says by which right it comes. A right that is not the one for this order is a refusal, and changes nothing.
///
/// # Errors
/// See above, or the database did not answer. The caller gives the whole transaction up.
pub fn apply(
    tx: &Transaction<'_>,
    index: u64,
    logged: &Logged<'_>,
    by: By<'_>,
    checker: &Checker,
) -> Result<RaftResponse, MetaError> {
    let unread = |why: String| MetaError::Encoding(format!("an order of the registry: {why}"));
    let order: Command = from_slice(logged.order).map_err(|why| unread(why.to_string()))?;
    if from(order.kind()) != logged.from {
        return Err(unread("somebody else sent it than its kind allows".into()));
    }
    let now = u64::try_from(logged.at).map_err(|_| unread("it has no time".into()))?;
    let entry = Entry {
        ctx: ApplyCtx::new(
            MetaGroupId::FIRST,
            LogIndex::new(index),
            LeaderTime::from_secs(now),
            logged.sure,
        ),
        checks: &checker.checks(),
    };
    let (answered, objects) = match logged.objects {
        None => (alone(tx, &entry, by, &order)?, None),
        Some(change) => {
            let change = |tx: &Transaction<'_>| MetaDb::apply_objects(tx, index, change);
            match both(tx, &entry, by, &order, change)? {
                Outcome::Answered { answered, objects } => (answered, objects),
                Outcome::ObjectsRefused(refused) => return Ok(refused),
            }
        }
    };
    // in the same step: a server that stopped between the two would have the change and never tell it to a device
    feed::rows::write(tx, &answered.events)?;
    Ok(RaftResponse::Registry {
        answer: to_vec(&answered.answer),
        objects: objects.map(Box::new),
    })
}

/// What came of an order that has a change of objects with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The registry has answered, and what it wrote stays.
    Answered {
        answered: Answered,
        /// The answer about the objects. `None` when the registry refused the order: then nobody touched them. What
        /// the registry wrote down about the refusal stays.
        objects: Option<RaftResponse>,
    },
    /// The objects could not be changed, for example because there is no space left. The registry is as it was.
    ObjectsRefused(RaftResponse),
}

/// Whether the objects were changed as the entry asked. No arm for "everything else": a new answer has to be put on
/// one of the two sides.
fn changed(answer: &RaftResponse) -> bool {
    match answer {
        RaftResponse::Ok
        | RaftResponse::Written { .. }
        | RaftResponse::Deleted { .. }
        | RaftResponse::Restored { .. }
        | RaftResponse::Purged { .. }
        | RaftResponse::PurgedPage { .. }
        | RaftResponse::RestoredPage { .. } => true,
        RaftResponse::PreconditionFailed
        | RaftResponse::QuotaExceeded
        | RaftResponse::NotFound
        | RaftResponse::NoSuchUpload
        | RaftResponse::InvalidPart
        | RaftResponse::EntityTooSmall
        | RaftResponse::NoSuchSession
        | RaftResponse::Error(_) => false,
        // some of its changes may be written and others not, so it is no "yes" for all of them
        RaftResponse::Batch(_) => false,
        // the answer to another order, which never stands beside one
        RaftResponse::Registry { .. } => false,
        RaftResponse::RightGone => false,
    }
}

/// Applies an order that changes the registry only.
///
/// # Errors
/// The database did not answer, or is damaged. The caller gives the whole transaction up: the entry is not applied,
/// and the state machine stops at it.
pub fn alone(
    tx: &Transaction<'_>,
    entry: &Entry<'_>,
    by: By<'_>,
    command: &Command,
) -> Result<Answered, MetaError> {
    let mut registry = SqlRegistry::new(tx);
    let answers = apply_batch(&mut registry, entry, by, std::slice::from_ref(command));
    let mut answers = answers.map_err(|error| registry.why(error))?;
    answers
        .pop()
        .ok_or_else(|| MetaError::Unread("the registry gave no answer to an order".into()))
}

/// Applies an order and the change of objects that belongs to it: both or neither.
///
/// `objects` runs after the order in the same transaction, and only when the order was not refused.
///
/// # Errors
/// The database did not answer, or is damaged. The caller gives the whole transaction up: the entry is not applied,
/// and the state machine stops at it.
pub fn both(
    tx: &Transaction<'_>,
    entry: &Entry<'_>,
    by: By<'_>,
    command: &Command,
    objects: impl FnOnce(&Transaction<'_>) -> Result<RaftResponse, MetaError>,
) -> Result<Outcome, MetaError> {
    tx.execute_batch("savepoint reg_order")?;
    let answered = alone(tx, entry, by, command)?;
    let objects = match answered.answer.refusal() {
        Some(_) => None,
        None => Some(objects(tx)?),
    };
    match objects {
        Some(refused) if !changed(&refused) => {
            tx.execute_batch("rollback to reg_order; release reg_order")?;
            Ok(Outcome::ObjectsRefused(refused))
        }
        objects => {
            tx.execute_batch("release reg_order")?;
            Ok(Outcome::Answered { answered, objects })
        }
    }
}
