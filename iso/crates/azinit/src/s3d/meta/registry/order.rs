//! One entry of the log that changes the registry, and with it, if it says so, the objects.
//!
//! Example: Bob signs a change of a file, and in the same second Anna takes him out. Both come to the leader, one
//! after the other. The registry is asked in the same transaction in which the file changes. So Bob's file is there
//! and he is gone afterwards, or he is gone and his file never was there. There is no third case, whichever of the
//! two came first.

use azlin_proto::raft::RaftResponse;
use azlin_registry::{
    Applied, ApplyError, DerivedEvent, Effect, Invariant, RegistryStore, StoreError,
};
use rusqlite::Transaction;

use super::super::db::MetaError;
use super::SqlRegistry;

/// Whether the objects of an entry are changed, by the answer of the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Objects {
    /// The registry said yes.
    Change,
    /// It said no. What it wrote down about the refusal stays: a token that was used twice ends its session, also
    /// when nothing else happens.
    Leave,
}

/// What an entry came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome<R> {
    /// The registry has answered and its changes are written.
    Done {
        reply: R,
        /// What the devices are told.
        events: Vec<DerivedEvent>,
        /// What other parts of the node have to do now.
        effects: Vec<Effect>,
        /// The answer about the objects; `None` when the registry left them alone.
        objects: Option<RaftResponse>,
    },
    /// The objects could not be changed, for example because there is no space left. The registry is as it was.
    ObjectsRefused(RaftResponse),
    /// The entry breaks a rule of the registry that no order may break. The registry and the objects are as they
    /// were. Each server comes to the same result, so the entry is answered and the group goes on.
    Broken(Invariant),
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
    }
}

/// What the registry has decided, before the objects are touched.
enum Decided<R> {
    Written(Applied<R>, Objects),
    Broken(Invariant),
}

/// Applies an order that changes the registry only.
///
/// # Errors
/// The database did not answer, or is damaged. The entry is not applied, and the state machine stops at it.
pub fn alone<R>(
    tx: &Transaction<'_>,
    order: impl FnOnce(&SqlRegistry<'_>) -> Result<Applied<R>, ApplyError>,
) -> Result<Outcome<R>, MetaError> {
    let leave = |registry: &SqlRegistry<'_>| order(registry).map(|done| (done, Objects::Leave));
    both(tx, leave, |_| {
        // `both` asks for this only after `Objects::Change`
        Ok(RaftResponse::Error(
            "an order without objects asked for some".into(),
        ))
    })
}

/// Applies an order of the registry and the change of objects that belongs to it: both or neither.
///
/// `order` reads the registry and says what is to be written; it writes nothing itself. `objects` runs after it in
/// the same transaction, and only when the answer was [`Objects::Change`].
///
/// # Errors
/// The database did not answer, or is damaged. The entry is not applied, and the state machine stops at it.
pub fn both<R>(
    tx: &Transaction<'_>,
    order: impl FnOnce(&SqlRegistry<'_>) -> Result<(Applied<R>, Objects), ApplyError>,
    objects: impl FnOnce(&Transaction<'_>) -> Result<RaftResponse, MetaError>,
) -> Result<Outcome<R>, MetaError> {
    tx.execute_batch("savepoint reg_order")?;
    let (applied, then) = match decide(tx, order)? {
        Decided::Written(applied, then) => (applied, then),
        Decided::Broken(rule) => {
            undo(tx)?;
            return Ok(Outcome::Broken(rule));
        }
    };
    let answer = match then {
        Objects::Leave => None,
        Objects::Change => Some(objects(tx)?),
    };
    match answer {
        Some(refused) if !changed(&refused) => {
            undo(tx)?;
            Ok(Outcome::ObjectsRefused(refused))
        }
        objects => {
            tx.execute_batch("release reg_order")?;
            Ok(Outcome::Done {
                reply: applied.reply,
                events: applied.events,
                effects: applied.effects,
                objects,
            })
        }
    }
}

/// Asks the registry and writes its changes.
fn decide<R>(
    tx: &Transaction<'_>,
    order: impl FnOnce(&SqlRegistry<'_>) -> Result<(Applied<R>, Objects), ApplyError>,
) -> Result<Decided<R>, MetaError> {
    let mut registry = SqlRegistry::new(tx);
    let stopped = |registry: &SqlRegistry<'_>, error: StoreError| Err(registry.why(error));
    match order(&registry) {
        Ok((applied, then)) => match registry.commit(&applied.changes) {
            Ok(()) => Ok(Decided::Written(applied, then)),
            Err(error) => stopped(&registry, error),
        },
        Err(ApplyError::Invariant(rule)) => Ok(Decided::Broken(rule)),
        Err(ApplyError::Store(error)) => stopped(&registry, error),
    }
}

/// Takes back everything since the beginning of the order.
fn undo(tx: &Transaction<'_>) -> Result<(), MetaError> {
    Ok(tx.execute_batch("rollback to reg_order; release reg_order")?)
}
