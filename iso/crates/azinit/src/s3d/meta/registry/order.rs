//! One order of the registry in one entry of the log, and with it, if there is one, the change of the objects.
//!
//! Example: Bob signs a change of a file, and in the same second Anna takes him out. Both come to the leader, one
//! after the other. The registry is asked in the same transaction in which the file changes. So Bob's file is there
//! and he is gone afterwards, or he is gone and his file never was there. There is no third case, whichever of the
//! two came first.
//!
//! What an order does stands in the dispatcher of the registry. This file only sees to it that both halves are
//! written or none.

use azlin_proto::raft::RaftResponse;
use azlin_registry::dispatch::{apply_batch, Answered, Command, Entry};
use rusqlite::Transaction;

use super::super::db::MetaError;
use super::SqlRegistry;

/// What came of an order that has a change of objects with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The registry has answered, and what it wrote stays.
    Answered {
        answered: Answered,
        /// The answer about the objects. `None` when the registry refused the order: then nobody touched them. What
        /// the registry wrote down about the refusal stays, for example that a token was used twice and its session
        /// has ended.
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
    command: &Command,
) -> Result<Answered, MetaError> {
    let mut registry = SqlRegistry::new(tx);
    let answers = apply_batch(&mut registry, entry, std::slice::from_ref(command));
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
    command: &Command,
    objects: impl FnOnce(&Transaction<'_>) -> Result<RaftResponse, MetaError>,
) -> Result<Outcome, MetaError> {
    tx.execute_batch("savepoint reg_order")?;
    let answered = alone(tx, entry, command)?;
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
